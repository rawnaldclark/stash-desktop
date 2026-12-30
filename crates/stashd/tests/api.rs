//! The local API from the outside: a folder is scanned into a library, the core serves it, and a client reads the
//! library and drives the player over HTTP, as the window does; then an add-on is added from its link, searched and
//! played from. The player parts need libmpv; without it the test checks that the API says so.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use stash_core::Library;
use stash_core::audio::Output;
use stash_core::scan::scan_folder;
use stashd::demo_addon::DemoAddon;
use stashd::serve::{Core, Options};

fn engine() -> Option<PathBuf> {
    if let Some(path) = stash_core::audio::find_library() {
        return Some(path);
    }
    let name = if cfg!(windows) {
        "libmpv-2.dll"
    } else if cfg!(target_os = "macos") {
        "libmpv.2.dylib"
    } else {
        "libmpv.so.2"
    };
    let bundled = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../third_party/mpv")
        .join(name);
    bundled.is_file().then_some(bundled)
}

/// Two seconds of stereo silence, 16-bit 44.1 kHz, with no tags: the scan names it after the file.
fn silence(path: &Path) {
    silence_for(path, 2);
}

/// A WAV of `seconds` of silence, 16-bit stereo at 44.1 kHz.
fn silence_for(path: &Path, seconds: u32) {
    let data: u32 = 44_100 * 4 * seconds;
    let mut bytes = Vec::with_capacity(44 + data as usize);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&44_100u32.to_le_bytes());
    bytes.extend_from_slice(&(44_100u32 * 4).to_le_bytes());
    bytes.extend_from_slice(&4u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data.to_le_bytes());
    bytes.resize(44 + data as usize, 0);
    std::fs::write(path, bytes).unwrap();
}

/// A FLAC of `seconds` of silence (up to 11, and a little over), 16-bit stereo at 44.1 kHz, written out by hand: a few
/// hundred bytes. The player reads one once, from its first byte to its last.
fn flac_silence(path: &Path, seconds: u32) {
    const BLOCK: u32 = 4096;
    /// The check value a FLAC gives its frames: `bits` wide, of the polynomial `poly`.
    fn crc(bytes: &[u8], bits: u32, poly: u32) -> u32 {
        let top = 1 << (bits - 1);
        bytes.iter().fold(0, |crc, byte| {
            (0..8).fold(crc ^ (u32::from(*byte) << (bits - 8)), |crc, _| {
                ((crc << 1) ^ if crc & top == 0 { 0 } else { poly }) & (top * 2 - 1)
            })
        })
    }
    let frames = (44_100 * seconds).div_ceil(BLOCK);
    assert!(
        frames < 128,
        "a frame's number takes one byte only up to there"
    );
    // What the file says of itself: the blocks' size, the frames' (not told), then in 64 bits the rate, the channels
    // less one, the bits less one and the samples, and a checksum of the sound (not told).
    let mut bytes = b"fLaC\x80\x00\x00\x22".to_vec();
    bytes.extend_from_slice(&(BLOCK as u16).to_be_bytes());
    bytes.extend_from_slice(&(BLOCK as u16).to_be_bytes());
    bytes.extend_from_slice(&[0; 6]);
    let about = (44_100 << 44) | (1 << 41) | (15 << 36) | u64::from(frames * BLOCK);
    bytes.extend_from_slice(&about.to_be_bytes());
    bytes.extend_from_slice(&[0; 16]);
    for number in 0..frames {
        // 4096 samples at 44.1 kHz, two channels on their own, 16-bit; then each channel: one value throughout, 0.
        let mut frame = vec![0xff, 0xf8, 0xc9, 0x18, number as u8];
        frame.push(crc(&frame, 8, 0x07) as u8);
        frame.extend_from_slice(&[0; 6]);
        let check = crc(&frame, 16, 0x8005) as u16;
        frame.extend_from_slice(&check.to_be_bytes());
        bytes.extend(frame);
    }
    std::fs::write(path, bytes).unwrap();
}

struct Client {
    agent: ureq::Agent,
    base: String,
}

impl Client {
    fn get(&self, path: &str) -> (u16, Value) {
        let mut response = self
            .agent
            .get(&format!("{}{path}", self.base))
            .call()
            .unwrap();
        (
            response.status().as_u16(),
            response.body_mut().read_json().unwrap_or(Value::Null),
        )
    }

    fn post(&self, path: &str, body: Value) -> Value {
        let mut response = self
            .agent
            .post(&format!("{}{path}", self.base))
            .send_json(body)
            .unwrap();
        assert_eq!(response.status().as_u16(), 200, "{path}");
        response.body_mut().read_json().unwrap()
    }

    /// A file sent as a request's body.
    fn upload(&self, path: &str, bytes: &[u8]) -> (u16, Value) {
        let mut response = self
            .agent
            .post(&format!("{}{path}", self.base))
            .header("Content-Type", "application/octet-stream")
            .send(bytes)
            .unwrap();
        (
            response.status().as_u16(),
            response.body_mut().read_json().unwrap_or(Value::Null),
        )
    }

    /// A POST whatever its status.
    fn send(&self, path: &str, body: Value) -> (u16, Value) {
        let mut response = self
            .agent
            .post(&format!("{}{path}", self.base))
            .send_json(body)
            .unwrap();
        (
            response.status().as_u16(),
            response.body_mut().read_json().unwrap_or(Value::Null),
        )
    }

    /// Asks for the player's state until it satisfies `wanted`.
    fn player_until(&self, what: &str, wanted: impl Fn(&Value) -> bool) -> Value {
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            let (_, state) = self.get("/api/player");
            if wanted(&state) {
                return state;
            }
            assert!(
                Instant::now() < deadline,
                "waited 8 s for: {what}; the player says {state}"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

#[test]
fn a_client_reads_the_library_and_drives_the_player_over_http() {
    let dir = std::env::temp_dir().join(format!("stash-api-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let music = dir.join("Music");
    std::fs::create_dir_all(&music).unwrap();
    for name in ["alpha", "bravo", "charlie", "delta", "echo"] {
        silence(&music.join(format!("{name}.wav")));
    }
    let db = dir.join("library.db");
    {
        let mut library = Library::open(&db).unwrap();
        assert_eq!(scan_folder(&mut library, &music, |_| {}).unwrap().added, 5);
    }

    let engine = engine();
    let core = Core::bind(Options {
        db,
        ui: None,
        port: 0,
        bench_out: None,
        audio: Some(Output::Silent),
        mpv: engine.clone(),
        play_counts_between_seconds: None,
    })
    .unwrap();
    let base = format!("http://127.0.0.1:{}", core.port());
    std::thread::spawn(move || core.run());
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into();
    let client = Client { agent, base };

    // The library.
    assert_eq!(
        client.get("/api/counts"),
        (
            200,
            json!({ "tracks": 5, "albums": 0, "artists": 1, "liked": 0, "playlists": 0, "liked_kept": false })
        )
    );
    let (_, page) = client.get("/api/tracks?offset=1&limit=2");
    let titles: Vec<&str> = page["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, ["bravo", "charlie"]);
    // A page from somewhere else may not read it.
    let mut foreign = client
        .agent
        .get(&format!("{}/api/counts", client.base))
        .header("Origin", "https://evil.example")
        .call()
        .unwrap();
    assert_eq!(foreign.status().as_u16(), 403);
    let _ = foreign.body_mut().read_to_string();

    let (_, idle) = client.get("/api/player");
    if engine.is_none() {
        eprintln!("SKIPPED the player: no libmpv found");
        assert_eq!(
            (idle["available"].as_bool(), idle["status"].as_str()),
            (Some(false), Some("idle"))
        );
        assert!(
            idle["reason"]
                .as_str()
                .is_some_and(|r| r.contains("not found"))
        );
        return;
    }
    assert_eq!(
        (idle["available"].as_bool(), idle["status"].as_str()),
        (Some(true), Some("idle"))
    );

    // Starting the row at offset 1 plays "bravo" and queues the rows after it.
    client.post("/api/player/play", json!({ "offset": 1 }));
    let playing = client.player_until("bravo playing", |s| {
        s["status"] == "playing" && s["track"]["title"] == "bravo" && s["duration_ms"] == 2000
    });
    assert_eq!(
        (playing["index"].as_u64(), playing["queue_len"].as_u64()),
        (Some(0), Some(4))
    );
    assert!(
        playing["track"].get("locator").is_none(),
        "the window is not told where files are"
    );
    let signal = client.player_until("the signal path", |s| {
        s["signal"]["output"]["sample_rate"].is_number()
    })["signal"]
        .clone();
    assert_eq!(
        (
            signal["decoded"]["sample_rate"].as_u64(),
            signal["resampled"].as_bool(),
            signal["driver"].as_str()
        ),
        (Some(44_100), Some(false), Some("null"))
    );

    client.post("/api/player/pause", json!({ "paused": true }));
    client.player_until("paused", |s| s["status"] == "paused");
    client.post("/api/player/seek", json!({ "seconds": 1.5 }));
    // The position is what has left the output's buffer, so right after a seek it reads a little short of 1.5 s.
    client.player_until("the seek", |s| {
        s["position_ms"]
            .as_u64()
            .is_some_and(|p| (1250..=1600).contains(&p))
    });
    client.post("/api/player/next", json!({}));
    client.player_until("charlie", |s| {
        s["track"]["title"] == "charlie" && s["index"] == 1
    });
    client.post("/api/player/previous", json!({}));
    client.player_until("bravo again", |s| s["track"]["title"] == "bravo");

    // Chosen tracks play in the order asked; an id the library does not have is left out.
    let (_, all) = client.get("/api/tracks?offset=0&limit=5");
    let id = |title: &str| {
        all["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["title"] == title)
            .unwrap()["id"]
            .as_i64()
            .unwrap()
    };
    client.post(
        "/api/player/play",
        json!({ "ids": [id("echo"), 999_999, id("alpha")] }),
    );
    let chosen = client.player_until("echo playing", |s| {
        s["track"]["title"] == "echo" && s["status"] == "playing"
    });
    assert_eq!(chosen["queue_len"].as_u64(), Some(2));

    // ---- An add-on: the same folder, served by the demo add-on, added by its link.
    let (_, none) = client.get("/api/addons");
    assert_eq!(none, json!({ "addons": [] }));
    let demo = DemoAddon::bind(&music, 0, Duration::from_millis(120)).unwrap();
    let link = demo.link();
    std::thread::spawn(move || demo.run());

    // A link that is not an add-on is refused with the reason, and nothing is kept.
    // (A link without "/manifest.json" is taken as the address an add-on is under, and asked for one there.)
    let (status, refused) = client.send(
        "/api/addons",
        json!({ "link": link.replace("/manifest.json", "/nothing-here") }),
    );
    assert_eq!(
        (status, refused["error"]["message"].as_str()),
        (502, Some("there is no add-on at that address")),
        "{refused}"
    );
    let (status, refused) = client.send(
        "/api/addons",
        json!({ "link": "ftp://127.0.0.1/manifest.json" }),
    );
    assert_eq!(
        (status, refused["error"]["code"].as_str()),
        (400, Some("invalid_response"))
    );
    assert_eq!(client.get("/api/addons").1, json!({ "addons": [] }));

    let added = client.post("/api/addons", json!({ "link": link }));
    let listed = &added["addons"][0];
    assert_eq!(
        (
            listed["id"].as_str(),
            listed["name"].as_str(),
            listed["host"].as_str(),
            listed["reach"].as_str(),
            listed["enabled"].as_bool(),
            listed["problem"].is_null()
        ),
        (
            Some("demo.folder"),
            Some("Demo folder"),
            Some("127.0.0.1"),
            Some("here"),
            Some(true),
            true
        )
    );
    assert!(
        listed.get("link").is_none(),
        "the window is not given the link: it can carry a key"
    );
    // Adding it again does not make a second one.
    assert_eq!(
        client.post("/api/addons", json!({ "link": link }))["addons"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    // Searching the add-ons: one group for each, in the listener's order.
    let (_, found) = client.get("/api/addons/search?q=char");
    let group = &found["groups"][0];
    assert_eq!(
        (
            group["addon"]["id"].as_str(),
            group["addon"]["name"].as_str(),
            group["error"].is_null()
        ),
        (Some("demo.folder"), Some("Demo folder"), true)
    );
    let tracks = group["tracks"].as_array().unwrap();
    assert_eq!(tracks.len(), 1);
    assert_eq!(
        (
            tracks[0]["title"].as_str(),
            tracks[0]["max_tier"].as_str(),
            tracks[0]["duration_ms"].as_u64()
        ),
        (Some("charlie"), Some("lossless"), Some(2000))
    );
    assert_eq!(
        client.get("/api/addons/search?q=").1,
        json!({ "groups": [] })
    );
    assert_eq!(
        client.get("/api/addons/search?q=char&addon=someone-else").1,
        json!({ "groups": [] })
    );

    // Switched off, it is not asked; switched on again, it is.
    let off = client.post(
        "/api/addons/enabled",
        json!({ "id": "demo.folder", "enabled": false }),
    );
    assert_eq!(off["addons"][0]["enabled"].as_bool(), Some(false));
    assert_eq!(
        client.get("/api/addons/search?q=char").1,
        json!({ "groups": [] })
    );
    client.post(
        "/api/addons/enabled",
        json!({ "id": "demo.folder", "enabled": true }),
    );

    // Playing what the add-on found: the window hands back the tracks, the core asks the add-on for each stream
    // when it is about to play. While the first is being asked for, the player says so.
    let (_, all) = client.get("/api/addons/search?q=a&limit=50");
    let mut wanted: Vec<Value> = all["groups"][0]["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|t| t["title"] == "alpha" || t["title"] == "bravo")
        .cloned()
        .collect();
    wanted.sort_by_key(|t| t["title"].as_str().map(str::to_string));
    wanted.insert(
        1,
        json!({ "id": "999999", "title": "Nowhere", "artist": "Nobody" }),
    );
    let asked = client.post(
        "/api/player/play",
        json!({ "addon": "demo.folder", "tracks": wanted }),
    );
    assert_eq!(
        (
            asked["status"].as_str(),
            asked["track"]["title"].as_str(),
            asked["queue_len"].as_u64()
        ),
        (Some("loading"), Some("alpha"), Some(3))
    );
    let playing = client.player_until("the add-on's track playing", |s| {
        s["status"] == "playing" && s["track"]["title"] == "alpha" && s["duration_ms"] == 2000
    });
    assert_eq!(
        (
            playing["tier"].as_str(),
            playing["track"]["addon"]["addon"].as_str(),
            playing["track"]["id"].is_null()
        ),
        (Some("lossless"), Some("demo.folder"), true)
    );
    assert!(playing["track"].get("locator").is_none());
    // The engine reads the stream over HTTP and reports the same sound as from the file.
    let signal = client.player_until("the stream's signal path", |s| {
        s["signal"]["decoded"]["sample_rate"].is_number()
    })["signal"]
        .clone();
    assert_eq!(
        (
            signal["codec"].as_str(),
            signal["decoded"]["sample_rate"].as_u64(),
            signal["resampled"].as_bool()
        ),
        (Some("pcm_s16le"), Some(44_100), Some(false))
    );
    // A seek in a stream asks the add-on's server for the part from there.
    client.post("/api/player/seek", json!({ "seconds": 1.2 }));
    client.player_until("the seek in the stream", |s| {
        s["position_ms"]
            .as_u64()
            .is_some_and(|p| (950..=1400).contains(&p))
    });
    // On by itself to the next track the add-on has, past the one it does not have.
    let next = client.player_until("bravo, past the missing track", |s| {
        s["status"] == "playing" && s["track"]["title"] == "bravo"
    });
    assert_eq!(next["index"].as_u64(), Some(2));
    assert_eq!(
        next["error"].as_str(),
        Some("Nowhere could not be played: the add-on does not have it (it says: “no such track”)")
    );

    // The add-on is kept with the library: a core opened on the same library has it, without asking it anything.
    let again = Core::bind(Options {
        db: dir.join("library.db"),
        ui: None,
        port: 0,
        bench_out: None,
        audio: None,
        mpv: None,
        play_counts_between_seconds: None,
    })
    .unwrap();
    let second = Client {
        agent: client.agent.clone(),
        base: format!("http://127.0.0.1:{}", again.port()),
    };
    std::thread::spawn(move || again.run());
    assert_eq!(
        second.get("/api/addons").1["addons"][0]["id"].as_str(),
        Some("demo.folder")
    );

    // Removed, it is gone, and a track of it that is still queued says so.
    let removed = client.post("/api/addons/remove", json!({ "id": "demo.folder" }));
    assert_eq!(removed, json!({ "addons": [] }));
    client.post("/api/player/play", json!({ "addon": "demo.folder", "tracks": [{ "id": "1", "title": "Orphan", "artist": "Nobody" }] }));
    let orphan = client.player_until("the orphan's failure", |s| {
        s["resting"] == true && s["error"].is_string()
    });
    assert_eq!(
        orphan["error"].as_str(),
        Some("Orphan could not be played: its add-on was removed")
    );

    let stopped = client.post("/api/player/stop", json!({}));
    assert_eq!(stopped["queue_len"].as_u64(), Some(0));
    client.player_until("idle", |s| s["status"] == "idle");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_library_file_is_imported_and_its_songs_play_through_an_add_on() {
    let dir = std::env::temp_dir().join(format!("stash-api-import-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    // The music is the add-on's, not the library's: the library starts empty.
    let catalogue = dir.join("Catalogue");
    std::fs::create_dir_all(&catalogue).unwrap();
    for name in ["alpha", "bravo", "charlie", "delta", "echo"] {
        silence(&catalogue.join(format!("{name}.wav")));
    }
    let db = dir.join("library.db");
    let engine = engine();
    let core = Core::bind(Options {
        db: db.clone(),
        ui: None,
        port: 0,
        bench_out: None,
        audio: Some(Output::Silent),
        mpv: engine.clone(),
        play_counts_between_seconds: None,
    })
    .unwrap();
    let base = format!("http://127.0.0.1:{}", core.port());
    std::thread::spawn(move || core.run());
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into();
    let client = Client { agent, base };

    // What is not a Stash library file is refused in words, and nothing comes in.
    let (status, refused) = client.upload("/api/import", b"just some text");
    assert_eq!(
        (status, refused["error"]["message"].as_str()),
        (400, Some("That file is not a Stash library file"))
    );
    let (status, refused) = client.upload("/api/import", br#"{"kind":"stash-web-library","v":9}"#);
    assert_eq!(
        (status, refused["error"]["message"].as_str()),
        (
            400,
            Some("That file comes from a newer Stash than this one")
        )
    );

    // A file as the Android app or the web player writes it. The songs are known to the demo add-on as files without
    // tags, so by "Unknown artist".
    let song =
        |title: &str| json!({ "title": title, "artist": "Unknown artist", "durationMs": 2000 });
    let mut stale = song("charlie");
    stale["refs"] = json!({ "demo.folder": "999999", "youtube": "AE005nZeF-A" });
    let mut wrong_length = song("echo");
    wrong_length["durationMs"] = json!(95_000);
    let file = json!({
        "kind": "stash-web-library", "v": 1, "generator": "Stash for Android 0.9.125",
        "likes": [
            { "item": song("bravo"), "likedAt": 1_759_838_400_300i64 },
            { "item": { "title": "Nowhere", "artist": "Nobody" }, "likedAt": 1_759_838_400_200i64 },
            { "item": song("alpha"), "likedAt": 1_759_838_400_100i64 }
        ],
        "playlists": [{ "id": "app-7", "name": "Mix", "items": [stale, wrong_length, song("delta")] }],
        "history": [{ "item": song("alpha"), "playedAt": 1_759_838_402_000i64 }]
    })
    .to_string();
    let (status, imported) = client.upload("/api/import", file.as_bytes());
    assert_eq!(status, 200, "{imported}");
    assert_eq!(
        (imported["source"].as_str(), imported["generator"].as_str()),
        (Some("web-library"), Some("Stash for Android 0.9.125"))
    );
    assert_eq!(
        imported["summary"],
        json!({ "songs_added": 6, "songs_already": 0, "likes_added": 3, "likes_already": 0, "playlists_added": 1, "playlists_merged": 0, "playlist_songs_added": 0, "plays_added": 1, "plays_already": 0, "blocks_added": 0 })
    );
    assert_eq!(
        imported["counts"],
        json!({ "tracks": 6, "albums": 0, "artists": 2, "liked": 3, "playlists": 1 })
    );

    // What came in is listed: liked songs newest like first, the playlist in its order.
    let titles = |rows: &Value| {
        rows["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["title"].as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };
    let (_, liked) = client.get("/api/liked");
    assert_eq!(titles(&liked), ["bravo", "Nowhere", "alpha"]);
    assert_eq!(
        (
            liked["rows"][0]["origin"].as_str(),
            liked["rows"][0]["liked"].as_bool()
        ),
        (Some("described"), Some(true))
    );
    let (_, playlists) = client.get("/api/playlists");
    let mix = &playlists["rows"][0];
    assert_eq!(
        (
            mix["id"].as_i64(),
            mix["name"].as_str(),
            mix["tracks"].as_u64(),
            mix["followed"].as_bool(),
            mix["external_id"].as_str()
        ),
        (Some(1), Some("Mix"), Some(3), Some(false), Some("app-7"))
    );
    assert_eq!(playlists["rows"].as_array().map(Vec::len), Some(1));
    assert_eq!(
        titles(&client.get("/api/playlists/1/tracks").1),
        ["charlie", "echo", "delta"]
    );
    assert_eq!(
        titles(&client.get("/api/playlists/1/tracks?offset=2&limit=5").1),
        ["delta"]
    );
    // And found by search, like anything else in the library.
    assert_eq!(titles(&client.get("/api/search?q=nowh").1), ["Nowhere"]);

    if engine.is_none() {
        eprintln!("SKIPPED the player: no libmpv found");
        return;
    }

    // With no add-on there is nowhere to play a described song from, and the player says so.
    client.post("/api/player/play", json!({ "liked": true }));
    let nowhere = client.player_until("the refusal without add-ons", |s| {
        s["resting"] == true && s["error"].is_string()
    });
    assert_eq!(
        nowhere["error"].as_str(),
        Some(
            "alpha could not be played: it is not a file here, and there is no add-on to play it from"
        )
    );

    let demo = DemoAddon::bind(&catalogue, 0, Duration::from_millis(60)).unwrap();
    let link = demo.link();
    std::thread::spawn(move || demo.run());
    client.post("/api/addons", json!({ "link": link }));

    // The liked songs from the top: bravo is asked of the add-on (does it have this song?), then streamed.
    let asked = client.post("/api/player/play", json!({ "liked": true }));
    assert_eq!(
        (
            asked["status"].as_str(),
            asked["track"]["title"].as_str(),
            asked["queue_len"].as_u64()
        ),
        (Some("loading"), Some("bravo"), Some(3))
    );
    let bravo = client.player_until("bravo playing", |s| {
        s["status"] == "playing" && s["track"]["title"] == "bravo"
    });
    assert_eq!(
        (
            bravo["served_by"].as_str(),
            bravo["tier"].as_str(),
            bravo["track"]["addon"].is_null(),
            bravo["track"]["id"].is_number()
        ),
        (Some("demo.folder"), Some("lossless"), true, true)
    );
    // On by itself: the add-on does not have "Nowhere", so alpha is next, and the song left out is named.
    let alpha = client.player_until("alpha, past the song no add-on has", |s| {
        s["status"] == "playing" && s["track"]["title"] == "alpha"
    });
    assert_eq!(
        (alpha["index"].as_u64(), alpha["error"].as_str()),
        (
            Some(2),
            Some("Nowhere could not be played: none of your add-ons has it")
        )
    );

    // The playlist: charlie came in with a name the add-on no longer knows; the add-on is asked for the song again.
    // echo is in the add-on's folder under the same words but is a recording of another length: not the same song.
    client.post("/api/player/play", json!({ "playlist": 1 }));
    let charlie = client.player_until("charlie playing", |s| {
        s["status"] == "playing" && s["track"]["title"] == "charlie"
    });
    assert_eq!(charlie["served_by"].as_str(), Some("demo.folder"));
    let delta = client.player_until("delta, past echo", |s| {
        s["status"] == "playing" && s["track"]["title"] == "delta"
    });
    assert_eq!(
        (delta["index"].as_u64(), delta["error"].as_str()),
        (
            Some(2),
            Some("echo could not be played: none of your add-ons has it")
        )
    );
    client.post("/api/player/stop", json!({}));

    // What the add-on calls each song it played is kept with the song; the stale name was replaced, the other
    // source's name left alone.
    let library = Library::open(&db).unwrap();
    let refs = |title: &str| {
        let id = library.search(title, 1).unwrap()[0].id;
        library.describe(id).unwrap().unwrap().refs
    };
    let charlie_refs = refs("charlie");
    assert_eq!(charlie_refs.len(), 2);
    assert!(
        charlie_refs
            .iter()
            .any(|(source, theirs)| source == "demo.folder" && theirs != "999999")
    );
    assert!(charlie_refs.contains(&("youtube".to_string(), "AE005nZeF-A".to_string())));
    assert_eq!(refs("bravo").len(), 1);
    assert!(refs("Nowhere").is_empty());
    assert!(refs("echo").is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A Community post's songs come as title and artist alone: saving a copy or liking one makes them songs of the library.
#[test]
fn songs_only_described_are_kept_and_go_into_a_playlist() {
    let dir = std::env::temp_dir().join(format!("stash-api-told-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let core = Core::bind(Options {
        db: dir.join("library.db"),
        ui: None,
        port: 0,
        bench_out: None,
        audio: None,
        mpv: None,
        play_counts_between_seconds: None,
    })
    .unwrap();
    let base = format!("http://127.0.0.1:{}", core.port());
    std::thread::spawn(move || core.run());
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into();
    let client = Client { agent, base };
    let bus = json!({ "title": "Night Bus", "artist": "Juniper Row", "album": "Lilac", "isrc": "usabc1234567", "duration_ms": 201_000,
                      "youtube": "dQw4w9WgXcQ", "art": "https://i.scdn.co/image/x" });
    let salt = json!({ "title": "Salt Air", "artist": "The Florists" });
    let rows = |answer: &Value| -> Vec<i64> { answer["ids"].as_array().unwrap().iter().map(|id| id.as_i64().unwrap()).collect() };

    // Each one's row, in their order, the same one for a song that comes twice.
    let kept = client.post("/api/tracks/keep", json!({ "songs": [bus, salt, bus] }));
    let ids = rows(&kept);
    assert_eq!((ids[0], ids.len()), (ids[2], 3));
    assert_ne!(ids[0], ids[1]);
    assert_eq!(kept["counts"]["tracks"], 2);
    // And again another day: the rows it has.
    assert_eq!(rows(&client.post("/api/tracks/keep", json!({ "songs": [salt] }))), [ids[1]]);

    let copy = client.post("/api/playlists", json!({ "name": "Late night drive" }))["id"].as_i64().unwrap();
    assert_eq!(client.post(&format!("/api/playlists/{copy}/add"), json!({ "ids": ids[..2] }))["added"], 2);
    let (_, songs) = client.get(&format!("/api/playlists/{copy}/tracks"));
    let first = &songs["rows"][0];
    assert_eq!((&first["title"], &first["artist"], &first["album"], &first["origin"]), (&json!("Night Bus"), &json!("Juniper Row"), &json!("Lilac"), &json!("described")));
    assert_eq!(client.post("/api/tracks/like", json!({ "id": ids[1], "liked": true }))["counts"]["liked"], 1);

    // A song with nothing to know it by is refused, and nothing is kept of what came with it.
    let (status, _) = client.send("/api/tracks/keep", json!({ "songs": [{ "title": "One", "artist": "Two" }, { "title": "Alone" }] }));
    assert_eq!((status, client.get("/api/counts").1["tracks"].as_i64()), (400, Some(2)));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn what_is_done_here_goes_out_as_a_library_file() {
    let dir = std::env::temp_dir().join(format!("stash-api-lists-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let catalogue = dir.join("Catalogue");
    std::fs::create_dir_all(&catalogue).unwrap();
    for name in ["alpha", "bravo", "charlie"] {
        silence(&catalogue.join(format!("{name}.wav")));
    }
    let engine = engine();
    let core = Core::bind(Options {
        db: dir.join("library.db"),
        ui: None,
        port: 0,
        bench_out: None,
        audio: Some(Output::Silent),
        mpv: engine.clone(),
        // The rule's floor of 30 s would leave nothing to count in 2 s of silence: here half the track decides.
        play_counts_between_seconds: Some((0.2, 240.0)),
    })
    .unwrap();
    let base = format!("http://127.0.0.1:{}", core.port());
    std::thread::spawn(move || core.run());
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into();
    let client = Client { agent, base };
    let demo = DemoAddon::bind(&catalogue, 0, Duration::from_millis(20)).unwrap();
    let link = demo.link();
    std::thread::spawn(move || demo.run());
    client.post("/api/addons", json!({ "link": link }));

    // A track the add-on found is kept: it becomes a song of the library, once.
    let (_, found) = client.get("/api/addons/search?q=a&limit=10");
    let track = |title: &str| {
        found["groups"][0]["tracks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["title"] == title)
            .unwrap()
            .clone()
    };
    let keep = |title: &str| {
        client.post(
            "/api/tracks/keep",
            json!({ "addon": "demo.folder", "track": track(title) }),
        )["id"]
            .as_i64()
            .unwrap()
    };
    let (alpha, bravo, charlie) = (keep("alpha"), keep("bravo"), keep("charlie"));
    assert_eq!(keep("alpha"), alpha);
    assert_eq!(client.get("/api/counts").1["tracks"], 3);

    // Liked, and the like taken back.
    let liked = client.post("/api/tracks/like", json!({ "id": alpha, "liked": true }));
    assert_eq!(
        (liked["liked"].as_bool(), liked["counts"]["liked"].as_u64()),
        (Some(true), Some(1))
    );
    // The heart is the Stash like (sync-v1 §7.1): the answer says where the song is liked now.
    assert_eq!((liked["liked_any"].as_bool(), &liked["liked_on"]), (Some(true), &json!(["stash"])));
    client.post("/api/tracks/like", json!({ "id": bravo, "liked": true }));
    let unliked = client.post("/api/tracks/like", json!({ "id": bravo, "liked": false }));
    assert_eq!(unliked["counts"]["liked"].as_u64(), Some(1));
    assert_eq!(
        (unliked["liked"].as_bool(), unliked["liked_any"].as_bool(), &unliked["liked_on"]),
        (Some(false), Some(false), &Value::Null)
    );
    // The liked list says where each like was made.
    let rows = client.get("/api/liked").1;
    assert_eq!((rows["rows"][0]["id"].as_i64(), &rows["rows"][0]["liked_on"]), (Some(alpha), &json!(["stash"])));
    assert_eq!(
        client
            .send("/api/tracks/like", json!({ "id": 999, "liked": true }))
            .0,
        404
    );

    // A playlist: made, filled, reordered, renamed. A playlist without a name is refused in words.
    let (status, refused) = client.send("/api/playlists", json!({ "name": "   " }));
    assert_eq!(
        (status, refused["error"]["message"].as_str()),
        (400, Some("A playlist needs a name"))
    );
    let made = client.post("/api/playlists", json!({ "name": "Made here" }));
    let mix = made["id"].as_i64().unwrap();
    let row = &made["playlists"][0];
    assert_eq!(
        (
            row["id"].as_i64(),
            row["name"].as_str(),
            row["tracks"].as_u64(),
            row["followed"].as_bool()
        ),
        (Some(mix), Some("Made here"), Some(0), Some(false))
    );
    assert!(
        row["external_id"]
            .as_str()
            .is_some_and(|id| id.starts_with("desk-"))
            && row["created_at_ms"].is_number()
    );
    let added = client.post(
        &format!("/api/playlists/{mix}/add"),
        json!({ "ids": [alpha, bravo, charlie, alpha] }),
    );
    assert_eq!(
        (
            added["added"].as_u64(),
            added["playlists"][0]["tracks"].as_u64()
        ),
        (Some(3), Some(3))
    );
    let titles = |rows: &Value| {
        rows["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["title"].as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        client.post(
            &format!("/api/playlists/{mix}/move"),
            json!({ "from": 2, "to": 0 })
        )["done"],
        true
    );
    assert_eq!(
        titles(&client.get(&format!("/api/playlists/{mix}/tracks")).1),
        ["charlie", "alpha", "bravo"]
    );
    assert_eq!(
        client.post(
            &format!("/api/playlists/{mix}/remove"),
            json!({ "index": 2 })
        )["playlists"][0]["tracks"],
        2
    );
    assert_eq!(
        client.post(
            &format!("/api/playlists/{mix}/remove"),
            json!({ "index": 7 })
        )["done"],
        false
    );
    assert_eq!(
        client.post(
            &format!("/api/playlists/{mix}/rename"),
            json!({ "name": "Late drive" })
        )["playlists"][0]["name"],
        "Late drive"
    );

    // Folders: one made with the playlist in it, renamed, folded shut. A folder needs a name, said in words.
    let (status, refused) = client.send("/api/folders", json!({ "name": " " }));
    assert_eq!(
        (status, refused["error"]["message"].as_str()),
        (400, Some("A folder needs a name"))
    );
    let made = client.post("/api/folders", json!({ "name": "Night", "playlist": mix }));
    let night = made["id"].as_i64().unwrap();
    assert_eq!(
        (
            made["folders"][0]["name"].as_str(),
            made["playlists"][0]["folder"].as_i64()
        ),
        (Some("Night"), Some(night))
    );
    client.post(
        &format!("/api/folders/{night}/rename"),
        json!({ "name": "Nights" }),
    );
    let folded = client.post(
        &format!("/api/folders/{night}/fold"),
        json!({ "collapsed": true }),
    );
    assert_eq!(
        (
            folded["folders"][0]["name"].as_str(),
            folded["folders"][0]["collapsed"].as_bool()
        ),
        (Some("Nights"), Some(true))
    );
    assert_eq!(client.get("/api/folders").1["rows"][0]["name"], "Nights");
    let (status, _) = client.send("/api/folders/9999/rename", json!({ "name": "x" }));
    assert_eq!(status, 404);
    // Out of the folder and in again, by the playlist's own route; the answer carries the folders too.
    let out = client.post(
        &format!("/api/playlists/{mix}/folder"),
        json!({ "folder": null }),
    );
    assert_eq!(
        (
            out["playlists"][0].get("folder"),
            out["folders"].as_array().map(Vec::len)
        ),
        (None, Some(1))
    );
    client.post(
        &format!("/api/playlists/{mix}/folder"),
        json!({ "folder": night }),
    );

    // Played past its half, a song's play is kept.
    let export = || {
        let mut response = client
            .agent
            .get(&format!("{}/api/export", client.base))
            .call()
            .unwrap();
        let named = response
            .headers()
            .get("content-disposition")
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_string();
        (named, response.body_mut().read_json::<Value>().unwrap())
    };
    if engine.is_some() {
        client.post("/api/player/play", json!({ "playlist": mix }));
        client.player_until("charlie playing", |s| {
            s["status"] == "playing" && s["track"]["title"] == "charlie"
        });
        let deadline = Instant::now() + Duration::from_secs(8);
        while export().1["history"].as_array().unwrap().is_empty() {
            assert!(Instant::now() < deadline, "the play was not kept");
            std::thread::sleep(Duration::from_millis(50));
        }
        client.post("/api/player/stop", json!({}));
    } else {
        eprintln!("SKIPPED the player: no libmpv found");
    }

    // The library goes out as the file the other Stashes read.
    let (named, file) = export();
    assert!(
        named.starts_with("attachment; filename=\"stash-library-") && named.ends_with(".json\""),
        "{named}"
    );
    assert_eq!(
        (file["kind"].as_str(), file["v"].as_i64()),
        (Some("stash-web-library"), Some(1))
    );
    assert!(
        file["generator"]
            .as_str()
            .unwrap()
            .starts_with("Stash desktop ")
    );
    assert_eq!(file["likes"].as_array().unwrap().len(), 1);
    let like = &file["likes"][0]["item"];
    assert_eq!(
        (
            like["title"].as_str(),
            like["artist"].as_str(),
            like["durationMs"].as_u64(),
            like["refs"]["demo.folder"].is_string()
        ),
        (Some("alpha"), Some("Unknown artist"), Some(2000), true)
    );
    let playlist = &file["playlists"][0];
    assert_eq!(playlist["name"], "Late drive");
    // Folders are this computer's own: the file says nothing of them.
    assert!(!file.to_string().contains("Nights"), "{file}");
    assert_eq!(
        playlist["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["title"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["charlie", "alpha"]
    );
    if engine.is_some() {
        assert_eq!(file["history"][0]["item"]["title"], "charlie");
    }
    // The core's own import reads what it wrote: everything is here already.
    let (status, again) = client.upload("/api/import", file.to_string().as_bytes());
    assert_eq!(status, 200);
    assert_eq!(
        (
            again["summary"]["songs_added"].as_u64(),
            again["summary"]["likes_added"].as_u64(),
            again["summary"]["playlists_added"].as_u64(),
            again["summary"]["plays_added"].as_u64()
        ),
        (Some(0), Some(0), Some(0), Some(0))
    );

    // Several songs out of a playlist at once, each by its place and the song there; not when a place holds another song
    // now (the playlist changed since they were picked): then nothing goes.
    let batch = client.post("/api/playlists", json!({ "name": "Batch" }))["id"]
        .as_i64()
        .unwrap();
    client.post(
        &format!("/api/playlists/{batch}/add"),
        json!({ "ids": [alpha, bravo, charlie] }),
    );
    let titles_of = |id: i64| -> Vec<String> {
        client
            .get(&format!("/api/playlists/{id}/tracks?offset=0&limit=10"))
            .1["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["title"].as_str().unwrap().to_string())
            .collect()
    };
    let stale = client.post(
        &format!("/api/playlists/{batch}/remove"),
        json!({ "places": [{ "index": 0, "id": alpha }, { "index": 1, "id": charlie }] }),
    );
    assert_eq!(
        (stale["done"].as_bool(), titles_of(batch)),
        (
            Some(false),
            vec!["alpha", "bravo", "charlie"]
                .into_iter()
                .map(String::from)
                .collect::<Vec<_>>()
        )
    );
    let removed = client.post(
        &format!("/api/playlists/{batch}/remove"),
        json!({ "places": [{ "index": 2, "id": charlie }, { "index": 0, "id": alpha }] }),
    );
    assert_eq!(
        (removed["done"].as_bool(), titles_of(batch)),
        (Some(true), vec!["bravo".to_string()])
    );
    client.post(&format!("/api/playlists/{batch}/delete"), json!({}));

    // The folder deleted: its playlist stays, out of any folder.
    let gone = client.post(&format!("/api/folders/{night}/delete"), json!({}));
    assert_eq!(
        (
            gone["folders"].as_array().map(Vec::len),
            gone["playlists"].as_array().map(Vec::len),
            gone["playlists"][0].get("folder")
        ),
        (Some(0), Some(1), None)
    );

    let deleted = client.post(&format!("/api/playlists/{mix}/delete"), json!({}));
    assert_eq!(
        (
            deleted["done"].as_bool(),
            deleted["playlists"].as_array().map(Vec::len),
            deleted["counts"]["tracks"].as_u64()
        ),
        (Some(true), Some(0), Some(3))
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_add_on_made_for_eclipse_is_added_searched_and_played_from() {
    let dir = std::env::temp_dir().join(format!("stash-api-eclipse-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let catalogue = dir.join("Catalogue");
    std::fs::create_dir_all(&catalogue).unwrap();
    for name in ["alpha", "bravo"] {
        silence(&catalogue.join(format!("{name}.wav")));
    }
    let engine = engine();
    let core = Core::bind(Options {
        db: dir.join("library.db"),
        ui: None,
        port: 0,
        bench_out: None,
        audio: Some(Output::Silent),
        mpv: engine.clone(),
        play_counts_between_seconds: None,
    })
    .unwrap();
    let base = format!("http://127.0.0.1:{}", core.port());
    std::thread::spawn(move || core.run());
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into();
    let client = Client { agent, base };
    let demo = DemoAddon::bind_as(&catalogue, 0, Duration::from_millis(20), true).unwrap();
    let link = demo.link();
    std::thread::spawn(move || demo.run());

    // Its manifest has no `stash`, and its id is written with capitals: it is taken as the contract maps it.
    let added = client.post("/api/addons", json!({ "link": link }));
    let listed = &added["addons"][0];
    assert_eq!(
        (
            listed["id"].as_str(),
            listed["name"].as_str(),
            listed["problem"].is_null()
        ),
        (
            Some("demo.folder.eclipse"),
            Some("Demo folder (Eclipse)"),
            true
        )
    );
    assert_eq!(listed["resources"], json!(["search", "stream", "resolve"]));
    // An address with nothing at it is said to have no add-on.
    let (status, refused) = client.send(
        "/api/addons",
        json!({ "link": link.replace("manifest.json", "nothing/manifest.json") }),
    );
    assert_eq!(
        (status, refused["error"]["message"].as_str()),
        (502, Some("there is no add-on at that address"))
    );

    // Its search rows have numbers for ids and lengths in seconds.
    let (_, found) = client.get("/api/addons/search?q=bravo");
    let track = found["groups"][0]["tracks"][0].clone();
    assert_eq!(
        (
            track["title"].as_str(),
            track["duration_ms"].as_u64(),
            track["id"].is_string(),
            track["max_tier"].is_null()
        ),
        (Some("bravo"), Some(2000), true, true)
    );

    // A library song known by its description: the add-on is asked whether it has it, in Eclipse's way.
    let file = json!({ "kind": "stash-web-library", "v": 1, "likes": [{ "item": { "title": "alpha", "artist": "Unknown artist", "durationMs": 2000 }, "likedAt": 5 }] }).to_string();
    assert_eq!(client.upload("/api/import", file.as_bytes()).0, 200);

    if engine.is_none() {
        eprintln!("SKIPPED the player: no libmpv found");
        return;
    }
    client.post(
        "/api/player/play",
        json!({ "addon": "demo.folder.eclipse", "tracks": [track] }),
    );
    let playing = client.player_until("the Eclipse add-on's track playing", |s| {
        s["status"] == "playing" && s["track"]["title"] == "bravo"
    });
    // It said "LOSSLESS" and a wav: read as lossless, and the engine agrees.
    assert_eq!(
        (playing["tier"].as_str(), playing["served_by"].as_str()),
        (Some("lossless"), Some("demo.folder.eclipse"))
    );
    let signal = client.player_until("its signal path", |s| {
        s["signal"]["decoded"]["sample_rate"].is_number()
    })["signal"]
        .clone();
    assert_eq!(signal["codec"].as_str(), Some("pcm_s16le"));

    client.post("/api/player/play", json!({ "liked": true }));
    let liked = client.player_until("the liked song from the Eclipse add-on", |s| {
        s["status"] == "playing" && s["track"]["title"] == "alpha"
    });
    assert_eq!(
        (liked["served_by"].as_str(), liked["error"].is_null()),
        (Some("demo.folder.eclipse"), true)
    );
    client.post("/api/player/stop", json!({}));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_library_song_is_found_by_searching_an_add_on_that_cannot_be_asked_for_it() {
    let dir = std::env::temp_dir().join(format!("stash-api-matching-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let catalogue = dir.join("Catalogue");
    std::fs::create_dir_all(&catalogue).unwrap();
    for name in ["alpha", "alpha (Live)", "bravo - 2011 Remaster"] {
        silence(&catalogue.join(format!("{name}.wav")));
    }
    let engine = engine();
    let db = dir.join("library.db");
    let core = Core::bind(Options {
        db: db.clone(),
        ui: None,
        port: 0,
        bench_out: None,
        audio: Some(Output::Silent),
        mpv: engine.clone(),
        play_counts_between_seconds: None,
    })
    .unwrap();
    let base = format!("http://127.0.0.1:{}", core.port());
    std::thread::spawn(move || core.run());
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into();
    let client = Client { agent, base };
    // An add-on as many are: made for Eclipse, with search and streams and nothing else.
    let demo = DemoAddon::bind_with(&catalogue, 0, Duration::from_millis(20), true, false).unwrap();
    let link = demo.link();
    std::thread::spawn(move || demo.run());
    let added = client.post("/api/addons", json!({ "link": link }));
    assert_eq!(added["addons"][0]["resources"], json!(["search", "stream"]));

    let song =
        |title: &str| json!({ "title": title, "artist": "Unknown artist", "durationMs": 2000 });
    let file = json!({ "kind": "stash-web-library", "v": 1, "playlists": [{ "id": "p1", "name": "Mix", "items": [song("Alpha"), song("Charlie"), song("Bravo")] }] }).to_string();
    assert_eq!(client.upload("/api/import", file.as_bytes()).0, 200);
    if engine.is_none() {
        eprintln!("SKIPPED the player: no libmpv found");
        return;
    }

    // Alpha: the add-on has it twice; the live take is not the song. Charlie: it has nothing like it. Bravo: it has
    // it under a release label.
    client.post("/api/player/play", json!({ "playlist": 1 }));
    let alpha = client.player_until("Alpha playing", |s| {
        s["status"] == "playing" && s["track"]["title"] == "Alpha"
    });
    assert_eq!(alpha["served_by"].as_str(), Some("demo.folder.eclipse"));
    let bravo = client.player_until("Bravo, past Charlie", |s| {
        s["status"] == "playing" && s["track"]["title"] == "Bravo"
    });
    assert_eq!(
        (bravo["index"].as_u64(), bravo["error"].as_str()),
        (
            Some(2),
            Some("Charlie could not be played: none of your add-ons has it")
        )
    );
    client.post("/api/player/stop", json!({}));

    // What the add-on calls each song it played is kept, so the next time there is nothing to search for; the take
    // that was picked for Alpha is the studio one.
    let library = Library::open(&db).unwrap();
    let kept = |title: &str| {
        library
            .describe(library.search(title, 1).unwrap()[0].id)
            .unwrap()
            .unwrap()
            .refs
    };
    let (_, found) = client.get("/api/addons/search?q=alpha");
    let studio = found["groups"][0]["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["title"] == "alpha")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(kept("Alpha"), [("demo.folder.eclipse".to_string(), studio)]);
    assert_eq!(kept("Bravo").len(), 1);
    assert!(kept("Charlie").is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_folder_is_scanned_from_the_window_and_the_players_settings_are_kept() {
    let dir = std::env::temp_dir().join(format!("stash-api-basics-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let music = dir.join("Music");
    std::fs::create_dir_all(&music).unwrap();
    for name in ["alpha", "bravo", "charlie", "delta"] {
        silence(&music.join(format!("{name}.wav")));
    }
    let db = dir.join("library.db");
    let engine = engine();
    let options = || Options {
        db: db.clone(),
        ui: None,
        port: 0,
        bench_out: None,
        audio: Some(Output::Silent),
        mpv: engine.clone(),
        play_counts_between_seconds: None,
    };
    let core = Core::bind(options()).unwrap();
    let base = format!("http://127.0.0.1:{}", core.port());
    std::thread::spawn(move || core.run());
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into();
    let client = Client { agent, base };

    // Nothing to scan yet; a folder that is not there is refused in words.
    let (_, idle) = client.get("/api/scan");
    assert_eq!(
        (
            idle["scan"]["running"].as_bool(),
            idle["folders"].as_array().map(Vec::len)
        ),
        (Some(false), Some(0))
    );
    assert_eq!(
        client.send("/api/scan", json!({})).1["error"]["message"],
        "There is no music folder to scan yet"
    );
    assert_eq!(
        client
            .send("/api/scan", json!({ "folder": dir.join("nowhere") }))
            .1["error"]["message"],
        "That folder was not found"
    );

    // The folder is read in the background; when it is done the library has its songs and remembers the folder.
    client.post("/api/scan", json!({ "folder": music }));
    let scanned = |client: &Client, finished: u64| {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let (_, state) = client.get("/api/scan");
            if state["scan"]["finished"].as_u64() == Some(finished)
                && state["scan"]["running"] == false
            {
                return state;
            }
            assert!(
                Instant::now() < deadline,
                "the scan did not finish: {state}"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    let done = scanned(&client, 1);
    assert_eq!(
        (
            done["scan"]["report"]["files"].as_u64(),
            done["scan"]["report"]["added"].as_u64(),
            done["scan"]["error"].is_null()
        ),
        (Some(4), Some(4), true)
    );
    assert_eq!(done["folders"].as_array().map(Vec::len), Some(1));
    assert_eq!(client.get("/api/counts").1["tracks"], 4);
    // Scan again, with no folder named: the remembered one; a new file is found, the rest are as they were.
    silence(&music.join("echo.wav"));
    client.post("/api/scan", json!({}));
    let again = scanned(&client, 2);
    assert_eq!(
        (
            again["scan"]["report"]["added"].as_u64(),
            again["scan"]["report"]["unchanged"].as_u64()
        ),
        (Some(1), Some(4))
    );
    assert_eq!(client.get("/api/counts").1["tracks"], 5);

    if engine.is_none() {
        eprintln!("SKIPPED the player: no libmpv found");
        return;
    }
    // The volume and the sound card setting.
    let quieter = client.post("/api/player/volume", json!({ "percent": 42 }));
    assert_eq!(
        (quieter["volume"].as_u64(), quieter["exclusive"].as_bool()),
        (Some(42), Some(false))
    );
    assert_eq!(
        client.post("/api/player/exclusive", json!({ "exclusive": true }))["exclusive"],
        true
    );

    // The queue, and a jump into it.
    client.post("/api/player/play", json!({ "offset": 0 }));
    client.player_until("alpha playing", |s| {
        s["status"] == "playing" && s["track"]["title"] == "alpha"
    });
    let (_, queue) = client.get("/api/player/queue");
    let rows = queue["rows"].as_array().unwrap();
    assert_eq!(
        rows.iter()
            .map(|r| (r["place"].as_u64().unwrap(), r["title"].as_str().unwrap()))
            .collect::<Vec<_>>(),
        [
            (0, "alpha"),
            (1, "bravo"),
            (2, "charlie"),
            (3, "delta"),
            (4, "echo")
        ]
    );
    assert!(rows[0].get("locator").is_none());
    assert_eq!(
        client.get("/api/player/queue?offset=3&limit=1").1["rows"][0]["title"],
        "delta"
    );
    client.post("/api/player/jump", json!({ "index": 3 }));
    let delta = client.player_until("delta after the jump", |s| {
        s["status"] == "playing" && s["track"]["title"] == "delta"
    });
    assert_eq!(
        (delta["index"].as_u64(), delta["queue_len"].as_u64()),
        (Some(3), Some(5))
    );
    client.post("/api/player/stop", json!({}));

    // A core opened on the same library later has the volume and the setting as they were left.
    let later = Core::bind(options()).unwrap();
    let second = Client {
        agent: client.agent.clone(),
        base: format!("http://127.0.0.1:{}", later.port()),
    };
    std::thread::spawn(move || later.run());
    let (_, kept) = second.get("/api/player");
    assert_eq!(
        (kept["volume"].as_u64(), kept["exclusive"].as_bool()),
        (Some(42), Some(true))
    );
    assert_eq!(
        second.get("/api/scan").1["folders"]
            .as_array()
            .map(Vec::len),
        Some(1)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_lists_and_the_queue_the_window_is_built_on() {
    let dir = std::env::temp_dir().join(format!("stash-api-port-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let music = dir.join("Music");
    std::fs::create_dir_all(&music).unwrap();
    for name in ["alpha", "bravo", "charlie", "delta"] {
        silence(&music.join(format!("{name}.wav")));
    }
    let db = dir.join("library.db");
    {
        let mut library = Library::open(&db).unwrap();
        scan_folder(&mut library, &music, |_| {}).unwrap();
        // An album with a cover, from another Stash: two songs known by their description.
        let file = json!({ "kind": "stash-web-library", "v": 1, "likes": [
            { "item": { "title": "One", "artist": "Band", "album": "Record", "durationMs": 2000, "artwork": [{ "url": "https://covers.example/record.jpg" }] }, "likedAt": 9 },
            { "item": { "title": "Two", "artist": "Band", "album": "Record", "durationMs": 2000 }, "likedAt": 8 }
        ] }).to_string();
        library
            .import(&stash_core::import::read_bytes(file.as_bytes()).unwrap())
            .unwrap();
        let id = library.search("alpha", 1).unwrap()[0].id;
        library.record_play(id, 5_000).unwrap();
        library.record_play(id, 7_000).unwrap();
    }
    let engine = engine();
    let core = Core::bind(Options {
        db,
        ui: None,
        port: 0,
        bench_out: None,
        audio: Some(Output::Silent),
        mpv: engine.clone(),
        play_counts_between_seconds: None,
    })
    .unwrap();
    let base = format!("http://127.0.0.1:{}", core.port());
    std::thread::spawn(move || core.run());
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into();
    let client = Client { agent, base };
    let titles = |rows: &Value| {
        rows.as_array()
            .unwrap()
            .iter()
            .map(|r| r["title"].as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };

    // A search finds albums and artists as well as songs: by the album's title, and an artist's albums by the name.
    let (_, found) = client.get("/api/search?q=reco");
    assert_eq!(titles(&found["rows"]).len(), 2, "{found}");
    assert_eq!(titles(&found["albums"]), ["Record"]);
    assert_eq!(
        found["albums"][0]["art"].as_str(),
        Some("https://covers.example/record.jpg")
    );
    assert_eq!(found["artists"], json!([]));
    let (_, found) = client.get("/api/search?q=band");
    assert_eq!(titles(&found["albums"]), ["Record"]);
    assert_eq!(found["artists"][0]["name"].as_str(), Some("Band"));
    assert_eq!(found["artists"][0]["tracks"].as_u64(), Some(2));
    // A song's title is not an album or an artist.
    let (_, found) = client.get("/api/search?q=alpha");
    assert_eq!(
        (
            found["rows"].as_array().unwrap().len(),
            &found["albums"],
            &found["artists"]
        ),
        (1, &json!([]), &json!([]))
    );

    // A row says what a list needs to draw and link it.
    let (_, liked) = client.get("/api/liked");
    let one = &liked["rows"][0];
    assert_eq!(
        (
            one["title"].as_str(),
            one["art"].as_str(),
            one["liked_at_ms"].as_i64(),
            one["origin"].as_str()
        ),
        (
            Some("One"),
            Some("https://covers.example/record.jpg"),
            Some(9),
            Some("described")
        )
    );
    assert!(
        one["album_id"].is_number()
            && one["artist_id"].is_number()
            && one["added_at_ms"].is_number()
    );
    // History: every play, the newest first.
    let (_, history) = client.get("/api/history");
    assert_eq!(
        history["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| (
                r["title"].as_str().unwrap(),
                r["played_at_ms"].as_i64().unwrap()
            ))
            .collect::<Vec<_>>(),
        [("alpha", 7_000), ("alpha", 5_000)]
    );

    // Albums and artists, and one of each.
    let (_, albums) = client.get("/api/albums");
    let record = &albums["rows"][0];
    assert_eq!(
        (
            record["title"].as_str(),
            record["artist"].as_str(),
            record["tracks"].as_u64(),
            record["art"].as_str()
        ),
        (
            Some("Record"),
            Some("Band"),
            Some(2),
            Some("https://covers.example/record.jpg")
        )
    );
    let (_, album) = client.get(&format!("/api/albums/{}", record["id"]));
    assert_eq!(
        (album["album"]["title"].as_str(), titles(&album["rows"])),
        (Some("Record"), vec!["One".to_string(), "Two".into()])
    );
    assert_eq!(client.get("/api/albums/99999").0, 404);
    let (_, artists) = client.get("/api/artists");
    let band = artists["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["name"] == "Band")
        .unwrap()
        .clone();
    assert_eq!(
        (band["tracks"].as_u64(), band["albums"].as_u64()),
        (Some(2), Some(1))
    );
    let (_, artist) = client.get(&format!("/api/artists/{}", band["id"]));
    assert_eq!(
        (
            artist["artist"]["name"].as_str(),
            artist["rows"].as_array().map(Vec::len),
            artist["albums"][0]["title"].as_str()
        ),
        (Some("Band"), Some(2), Some("Record"))
    );

    if engine.is_none() {
        eprintln!("SKIPPED the player: no libmpv found");
        return;
    }
    // A list of chosen tracks, from a place in it, saying where from. An id the library does not have is left out,
    // and the place still means the same track.
    let (_, rows) = client.get("/api/tracks?offset=0&limit=10");
    let id = |title: &str| {
        rows["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["title"] == title)
            .unwrap()["id"]
            .as_i64()
            .unwrap()
    };
    let items = json!([{ "id": id("alpha") }, { "id": 999_999 }, { "id": id("bravo") }, { "id": id("charlie") }]);
    let started = client.post(
        "/api/player/play",
        json!({ "items": items, "start": 2, "from": "A test" }),
    );
    assert_eq!(
        (
            started["queue_len"].as_u64(),
            started["from"].as_str(),
            started["shuffle"].as_bool(),
            started["repeat"].as_str()
        ),
        (Some(3), Some("A test"), Some(false), Some("off"))
    );
    let bravo = client.player_until("bravo, the chosen one", |s| {
        s["status"] == "playing" && s["track"]["title"] == "bravo"
    });
    assert_eq!(
        (
            bravo["index"].as_u64(),
            bravo["track"]["duration_ms"].as_u64()
        ),
        (Some(1), Some(2000))
    );
    let version = bravo["queue_version"].as_u64().unwrap();

    // The queue is edited: one added next, one taken out, one moved.
    client.post(
        "/api/player/enqueue",
        json!({ "items": [{ "id": id("delta") }], "next": true }),
    );
    let queue = |client: &Client| titles(&client.get("/api/player/queue").1["rows"]);
    assert_eq!(queue(&client), ["alpha", "bravo", "delta", "charlie"]);
    client.post("/api/player/remove", json!({ "index": 0 }));
    let moved = client.post("/api/player/move", json!({ "from": 2, "to": 1 }));
    assert_eq!(queue(&client), ["bravo", "charlie", "delta"]);
    assert!(moved["queue_version"].as_u64().unwrap() > version);
    assert_eq!(
        (moved["index"].as_u64(), moved["track"]["title"].as_str()),
        (Some(0), Some("bravo"))
    );
    let next = client.player_until("charlie, as the edited queue says", |s| {
        s["status"] == "playing" && s["index"] == 1
    });
    assert_eq!(next["track"]["title"], "charlie");

    assert_eq!(
        client.post("/api/player/shuffle", json!({ "on": true }))["shuffle"],
        true
    );
    assert_eq!(
        client.post("/api/player/repeat", json!({ "mode": "all" }))["repeat"],
        "all"
    );
    client.post("/api/player/shuffle", json!({ "on": false }));
    assert_eq!(queue(&client), ["bravo", "charlie", "delta"]);

    // An album from one of its rows on.
    let album_play = client.post(
        "/api/player/play",
        json!({ "album": record["id"], "offset": 1, "from": "Record" }),
    );
    assert_eq!(
        (
            album_play["queue_len"].as_u64(),
            album_play["track"]["title"].as_str(),
            album_play["from"].as_str()
        ),
        (Some(1), Some("Two"), Some("Record")),
        "{album_play}"
    );
    // It is not a file here, and there is no add-on to play it from. That is said, and the player shows the song all
    // the while: it never goes blank in between.
    let began = Instant::now();
    loop {
        let (_, s) = client.get("/api/player");
        assert_eq!(s["track"]["title"], "Two", "{:?} on: {s}", began.elapsed());
        if began.elapsed() > Duration::from_millis(400) && s["error"].is_string() {
            assert_eq!(s["resting"], true, "{s}");
            break;
        }
        assert!(began.elapsed() < Duration::from_secs(8), "no word of it: {s}");
    }
    client.post("/api/player/stop", json!({}));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_screen_of_the_window_is_the_page_and_a_missing_file_is_missing() {
    let dir = std::env::temp_dir().join(format!("stash-api-ui-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let ui = dir.join("ui");
    std::fs::create_dir_all(ui.join("_app")).unwrap();
    std::fs::write(
        ui.join("index.html"),
        "<!doctype html><title>the page</title>",
    )
    .unwrap();
    std::fs::write(ui.join("_app").join("start.js"), "export {}").unwrap();
    let core = Core::bind(Options {
        db: dir.join("library.db"),
        ui: Some(ui),
        port: 0,
        bench_out: None,
        audio: None,
        mpv: None,
        play_counts_between_seconds: None,
    })
    .unwrap();
    let base = format!("http://127.0.0.1:{}", core.port());
    std::thread::spawn(move || core.run());
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into();
    let fetch = |path: &str| {
        let mut response = agent.get(&format!("{base}{path}")).call().unwrap();
        let kind = response
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_string();
        let status = response.status().as_u16();
        (
            status,
            kind,
            response.body_mut().read_to_string().unwrap_or_default(),
        )
    };

    let (status, kind, body) = fetch("/");
    assert_eq!((status, kind.starts_with("text/html")), (200, true));
    assert!(body.contains("the page"));
    // A screen's address is the page again, however deep.
    for screen in ["/library", "/album/lib/7", "/settings"] {
        let (status, kind, body) = fetch(screen);
        assert_eq!(
            (status, kind.starts_with("text/html")),
            (200, true),
            "{screen}"
        );
        assert!(body.contains("the page"), "{screen}");
    }
    // A real file is itself; a missing one is missing, not the page.
    let (status, kind, _) = fetch("/_app/start.js");
    assert_eq!((status, kind.starts_with("text/javascript")), (200, true));
    assert_eq!(fetch("/_app/gone.js").0, 404);
    // The API is never the page, and nothing climbs out of the folder.
    assert_eq!(fetch("/api/nothing").0, 404);
    assert!(!fetch("/api/nothing").2.contains("the page"));
    assert_eq!(fetch("/..%2Flibrary.db").0 / 100, 4);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_files_picture_is_served_and_a_file_without_one_stops_offering_it() {
    let dir = std::env::temp_dir().join(format!("stash-api-art-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let with = dir.join("With");
    let without = dir.join("Without");
    let beside = dir.join("Beside");
    for folder in [&without, &beside] {
        std::fs::create_dir_all(folder).unwrap();
    }
    stash_core::synth::write_files(&with, 3, 4, 0.1, true).unwrap();
    silence(&without.join("bare.wav"));
    silence(&without.join("unplugged.wav"));
    silence(&beside.join("kept.wav"));
    std::fs::write(beside.join("Folder.png"), b"\x89PNG\r\n\x1a\nthe rest").unwrap();
    let db = dir.join("library.db");
    {
        let mut library = Library::open(&db).unwrap();
        scan_folder(&mut library, &dir, |_| {}).unwrap();
    }
    let core = Core::bind(Options {
        db,
        ui: None,
        port: 0,
        bench_out: None,
        audio: None,
        mpv: None,
        play_counts_between_seconds: None,
    })
    .unwrap();
    let base = format!("http://127.0.0.1:{}", core.port());
    std::thread::spawn(move || core.run());
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into();
    let picture = |address: &str| {
        let mut response = agent.get(&format!("{base}{address}")).call().unwrap();
        let header = |name: &str| {
            response
                .headers()
                .get(name)
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default()
                .to_string()
        };
        let (kind, kept) = (
            header("content-type"),
            format!("{} vary={}", header("cache-control"), header("vary")),
        );
        let status = response.status().as_u16();
        (
            status,
            kind,
            kept,
            response.body_mut().read_to_vec().unwrap_or_default(),
        )
    };
    let client = Client {
        agent: agent.clone(),
        base: base.clone(),
    };
    let row = |title: &str| {
        let (_, found) = client.get(&format!("/api/search?q={title}&limit=1"));
        found["rows"][0].clone()
    };

    // Every file is offered a picture at first: whether it has one is not known until it is asked for.
    let bare = row("bare");
    let address = bare["art"].as_str().unwrap().to_string();
    assert_eq!(address, format!("/api/art/track/{}", bare["id"]));
    let (status, ..) = picture(&address);
    assert_eq!(status, 404);
    // Asked once and found without: the row no longer offers one.
    assert!(row("bare")["art"].is_null());

    // A file that cannot be reached right now (its drive is unplugged) is not judged: it is offered again.
    std::fs::remove_file(without.join("unplugged.wav")).unwrap();
    let away = row("unplugged");
    assert_eq!(picture(away["art"].as_str().unwrap()).0, 404);
    assert!(row("unplugged")["art"].is_string());

    // The picture inside a file, as the image its bytes are, and the window may keep it.
    let (_, all) = client.get("/api/tracks?offset=0&limit=10");
    let inside = all["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["album"].is_string())
        .unwrap()
        .clone();
    let (status, kind, kept, bytes) = picture(inside["art"].as_str().unwrap());
    assert_eq!((status, kind.as_str()), (200, "image/bmp"));
    // Kept, but not across origins: the colour-reading request must get its own answer.
    assert!(
        kept.contains("max-age") && kept.contains("vary=Origin"),
        "{kept}"
    );
    assert_eq!(&bytes[..2], b"BM");
    // Its album and its artist show the same picture.
    let (_, album) = client.get(&format!("/api/albums/{}", inside["album_id"]));
    assert!(
        album["album"]["art"]
            .as_str()
            .unwrap()
            .starts_with("/api/art/track/")
    );
    let (_, artist) = client.get(&format!("/api/artists/{}", inside["artist_id"]));
    assert!(
        artist["artist"]["art"]
            .as_str()
            .unwrap()
            .starts_with("/api/art/track/")
    );

    // The folder's picture, for a file with none inside.
    let kept_row = row("kept");
    let (status, kind, _, _) = picture(kept_row["art"].as_str().unwrap());
    assert_eq!((status, kind.as_str()), (200, "image/png"));
    assert!(row("kept")["art"].is_string());

    // Not a track, not a number.
    assert_eq!(picture("/api/art/track/999999").0, 404);
    assert_eq!(picture("/api/art/track/..%2Fx").0, 404);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_queue_is_there_again_when_the_program_is_opened_again() {
    let dir = std::env::temp_dir().join(format!("stash-api-kept-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let music = dir.join("Music");
    std::fs::create_dir_all(&music).unwrap();
    for name in ["alpha", "bravo", "charlie", "delta"] {
        silence(&music.join(format!("{name}.wav")));
    }
    let db = dir.join("library.db");
    {
        let mut library = Library::open(&db).unwrap();
        scan_folder(&mut library, &music, |_| {}).unwrap();
    }
    let Some(engine) = engine() else {
        eprintln!("SKIPPED the kept queue: no libmpv found");
        return;
    };
    let open = || {
        let core = Core::bind(Options {
            db: db.clone(),
            ui: None,
            port: 0,
            bench_out: None,
            audio: Some(Output::Silent),
            mpv: Some(engine.clone()),
            play_counts_between_seconds: None,
        })
        .unwrap();
        let base = format!("http://127.0.0.1:{}", core.port());
        std::thread::spawn(move || core.run());
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(10)))
            .build()
            .into();
        Client { agent, base }
    };
    let kept = |key: &str| {
        Library::open(&db)
            .unwrap()
            .setting(key)
            .unwrap()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .unwrap_or(Value::Null)
    };
    let until_kept = |what: &str, done: &dyn Fn(&Value, &Value) -> bool| {
        let started = Instant::now();
        loop {
            let (queue, place) = (kept("queue"), kept("queue.place"));
            if done(&queue, &place) {
                return (queue, place);
            }
            assert!(
                started.elapsed() < Duration::from_secs(8),
                "waited 8 s for {what}; kept: {queue} / {place}"
            );
            std::thread::sleep(Duration::from_millis(100));
        }
    };

    // The first run: the library plays from its third song, repeat is on, and it is paused a second in.
    let first = open();
    assert_eq!(first.get("/api/player").1["status"], "idle");
    first.post("/api/player/repeat", json!({ "mode": "all" }));
    first.post(
        "/api/player/play",
        json!({ "offset": 0, "from": "Your library" }),
    );
    first.post("/api/player/jump", json!({ "index": 2 }));
    first.player_until("the third song", |s| {
        s["status"] == "playing" && s["index"] == 2
    });
    first.post("/api/player/pause", json!({ "paused": true }));
    first.post("/api/player/seek", json!({ "seconds": 1.0 }));
    // (Paused, the engine says the place asked for less what its output still holds: on Linux, a sixth of a second
    // before it. The nearest second is what is kept.)
    first.player_until("paused a second in", |s| {
        s["status"] == "paused"
            && s["position_ms"]
                .as_u64()
                .is_some_and(|ms| (750..1500).contains(&ms))
    });
    let (queue, place) = until_kept(
        "the queue and the place to be written down",
        &|queue, place| {
            queue["items"]
                .as_array()
                .is_some_and(|items| items.len() == 4)
                && place["place"] == 2
                && place["seconds"] == 1.0
        },
    );
    // A song of the library is kept by its row, nothing more.
    assert!(
        queue["items"].as_array().unwrap().iter().all(Value::is_i64),
        "{queue}"
    );
    assert_eq!(
        (place["repeat"].as_str(), place["from"].as_str()),
        (Some("all"), Some("Your library"))
    );

    // Before the next run the first song's file goes away.
    std::fs::remove_file(music.join("alpha.wav")).unwrap();
    {
        let mut library = Library::open(&db).unwrap();
        scan_folder(&mut library, &music, |_| {}).unwrap();
    }

    // The second run opens on the same song, paused where it was, in a queue without the song that is gone.
    let second = open();
    let back = second.get("/api/player").1;
    assert_eq!(
        (
            back["status"].as_str(),
            back["resting"].as_bool(),
            back["index"].as_u64(),
            back["queue_len"].as_u64(),
            back["track"]["title"].as_str(),
            back["position_ms"].as_u64(),
            back["repeat"].as_str(),
            back["from"].as_str(),
        ),
        (
            Some("paused"),
            Some(true),
            Some(1),
            Some(3),
            Some("charlie"),
            Some(1000),
            Some("all"),
            Some("Your library")
        )
    );
    let (_, rows) = second.get("/api/player/queue?offset=0&limit=10");
    let titles: Vec<&str> = rows["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, ["bravo", "charlie", "delta"]);
    // Nothing plays by itself; play goes on from the second it was left at.
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(second.get("/api/player").1["resting"], true);
    second.post("/api/player/pause", json!({ "paused": false }));
    let on = second.player_until("the song to go on", |s| {
        s["status"] == "playing"
            && s["resting"] == false
            && s["index"] == 1
            && s["position_ms"].as_u64().is_some_and(|ms| ms >= 900)
    });
    assert_eq!(on["track"]["title"].as_str(), Some("charlie"));

    // Stopped, there is nothing to bring back.
    second.post("/api/player/stop", json!({}));
    until_kept("the empty queue to be written down", &|queue, _| {
        queue["items"].as_array().is_some_and(Vec::is_empty)
    });
    let third = open();
    let empty = third.get("/api/player").1;
    assert_eq!(
        (
            empty["status"].as_str(),
            empty["queue_len"].as_u64(),
            empty["repeat"].as_str()
        ),
        (Some("idle"), Some(0), Some("all"))
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_sound_output_is_chosen_and_kept() {
    let Some(engine) = engine() else {
        eprintln!("SKIPPED the sound outputs: no libmpv found");
        return;
    };
    let dir = std::env::temp_dir().join(format!("stash-api-device-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let db = dir.join("library.db");
    let open = || {
        let core = Core::bind(Options {
            db: db.clone(),
            ui: None,
            port: 0,
            bench_out: None,
            audio: Some(Output::Silent),
            mpv: Some(engine.clone()),
            play_counts_between_seconds: None,
        })
        .unwrap();
        let base = format!("http://127.0.0.1:{}", core.port());
        std::thread::spawn(move || core.run());
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(10)))
            .build()
            .into();
        Client { agent, base }
    };

    let first = open();
    let (_, listed) = first.get("/api/player/devices");
    assert_eq!(
        listed["devices"][0]["name"].as_str(),
        Some("auto"),
        "{listed}"
    );
    assert_eq!(
        (listed["device"].as_str(), &listed["missing"]),
        (Some("auto"), &Value::Null)
    );
    // An output that is not there is refused.
    let refused = first
        .agent
        .post(format!("{}/api/player/device", first.base))
        .send_json(json!({ "name": "nowhere/1" }))
        .unwrap();
    assert_eq!(refused.status().as_u16(), 400);
    // One that is: chosen, and kept for the next run.
    let last = listed["devices"].as_array().unwrap().last().unwrap()["name"]
        .as_str()
        .unwrap()
        .to_string();
    let chosen = first.post("/api/player/device", json!({ "name": last }));
    assert_eq!(chosen["device"].as_str(), Some(last.as_str()));
    // Evening out loudness: refused unless off, track or album; kept for the next run like the output.
    let wrong = first
        .agent
        .post(format!("{}/api/player/replaygain", first.base))
        .send_json(json!({ "mode": "loud" }))
        .unwrap();
    assert_eq!(wrong.status().as_u16(), 400);
    assert_eq!(
        first.post("/api/player/replaygain", json!({ "mode": "album" }))["replaygain"].as_str(),
        Some("album")
    );
    let second = open();
    assert_eq!(
        second.get("/api/player/devices").1["device"].as_str(),
        Some(last.as_str())
    );
    assert_eq!(
        second.get("/api/player").1["replaygain"].as_str(),
        Some("album")
    );

    // Chosen, then gone (unplugged) by the next run: the system's choice plays, and the window is told which one is missing.
    Library::open(&db)
        .unwrap()
        .set_setting(
            "device",
            &json!({ "name": "wasapi/{gone}", "description": "Headphones" }).to_string(),
        )
        .unwrap();
    let third = open();
    let (_, now) = third.get("/api/player/devices");
    assert_eq!(
        (
            now["device"].as_str(),
            now["missing"]["description"].as_str()
        ),
        (Some("auto"), Some("Headphones"))
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn lyrics_come_from_the_file_then_the_add_on_and_are_kept() {
    let dir = std::env::temp_dir().join(format!("stash-api-lyrics-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (music, served) = (dir.join("Music"), dir.join("Served"));
    std::fs::create_dir_all(&music).unwrap();
    std::fs::create_dir_all(&served).unwrap();
    silence(&music.join("alpha.wav"));
    std::fs::write(
        music.join("alpha.lrc"),
        "[00:00.50]Alpha, from the file\n[00:01.50]and its second line\n",
    )
    .unwrap();
    silence(&music.join("bravo.wav"));
    silence(&served.join("charlie.wav"));
    std::fs::write(
        served.join("charlie.lrc"),
        "[00:00.20]Charlie, from the add-on\n",
    )
    .unwrap();
    silence(&served.join("delta.wav"));
    let db = dir.join("library.db");
    {
        let mut library = Library::open(&db).unwrap();
        scan_folder(&mut library, &music, |_| {}).unwrap();
        // Nothing reaches LRCLIB from a test.
        library.set_setting("lyrics.lrclib", "0").unwrap();
    }
    let addon = DemoAddon::bind(&served, 0, Duration::ZERO).unwrap();
    let link = addon.link();
    std::thread::spawn(move || addon.run());
    let core = Core::bind(Options {
        db: db.clone(),
        ui: None,
        port: 0,
        bench_out: None,
        audio: None,
        mpv: None,
        play_counts_between_seconds: None,
    })
    .unwrap();
    let base = format!("http://127.0.0.1:{}", core.port());
    std::thread::spawn(move || core.run());
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into();
    let client = Client { agent, base };
    let id_of = |title: &str| {
        client.get(&format!("/api/search?q={title}&limit=1")).1["rows"][0]["id"]
            .as_i64()
            .unwrap()
    };

    // A file with a .lrc beside it: timed lines, each ending where the next starts.
    let (_, alpha) = client.get(&format!("/api/lyrics?id={}", id_of("alpha")));
    assert_eq!(alpha["via"].as_str(), Some("the .lrc file"));
    assert_eq!(
        alpha["lyrics"]["synced"][0],
        json!({ "startMs": 500, "endMs": 1500, "text": "Alpha, from the file" })
    );
    assert_eq!(
        alpha["lyrics"]["plain"].as_str(),
        Some("Alpha, from the file\nand its second line")
    );
    // A file without, and no add-on: none.
    let bravo_id = id_of("bravo");
    assert_eq!(
        client.get(&format!("/api/lyrics?id={bravo_id}")).1,
        json!({ "lyrics": null, "via": null })
    );

    // An add-on's track: its add-on is asked by its own id.
    client.post("/api/addons", json!({ "link": link }));
    let (_, found) = client.get("/api/addons/search?q=charlie&limit=1");
    let track = found["groups"][0]["tracks"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (_, charlie) = client.get(&format!(
        "/api/lyrics?addon=demo.folder&track={track}&title=charlie&artist=Unknown%20artist"
    ));
    assert_eq!(charlie["via"].as_str(), Some("Demo folder"));
    assert_eq!(
        charlie["lyrics"]["synced"][0]["text"].as_str(),
        Some("Charlie, from the add-on")
    );
    // Any song by what it is: the add-on is asked by title and artist; one it has none for is none.
    let (_, by_words) = client.get("/api/lyrics?title=charlie&artist=Unknown%20artist");
    assert_eq!(
        by_words["lyrics"]["synced"][0]["text"].as_str(),
        Some("Charlie, from the add-on")
    );
    assert_eq!(
        client
            .get("/api/lyrics?title=delta&artist=Unknown%20artist")
            .1["lyrics"],
        Value::Null
    );

    // What the network gave is kept: asked again with the add-on gone, the same lyrics.
    client.post("/api/addons/remove", json!({ "id": "demo.folder" }));
    let (_, kept) = client.get("/api/lyrics?title=charlie&artist=Unknown%20artist");
    assert_eq!(
        (
            kept["via"].as_str(),
            kept["lyrics"]["synced"][0]["text"].as_str()
        ),
        (Some("Demo folder"), Some("Charlie, from the add-on"))
    );

    // The LRCLIB switch.
    assert_eq!(
        client.get("/api/settings/lyrics").1,
        json!({ "lrclib": false })
    );
    assert_eq!(
        client.post("/api/settings/lyrics", json!({ "lrclib": true })),
        json!({ "lrclib": true })
    );
    assert_eq!(
        Library::open(&db)
            .unwrap()
            .setting("lyrics.lrclib")
            .unwrap()
            .as_deref(),
        Some("1")
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn songs_from_add_ons_are_saved_as_files_and_given_back() {
    let dir = std::env::temp_dir().join(format!("stash-api-downloads-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (served, saved) = (dir.join("Served"), dir.join("Saved"));
    std::fs::create_dir_all(&served).unwrap();
    silence(&served.join("echo.wav"));
    silence(&served.join("foxtrot.wav"));
    let addon = DemoAddon::bind(&served, 0, Duration::ZERO).unwrap();
    let eclipse = DemoAddon::bind_as(&served, 0, Duration::ZERO, true).unwrap();
    let (link, eclipse_link) = (addon.link(), eclipse.link());
    std::thread::spawn(move || addon.run());
    std::thread::spawn(move || eclipse.run());
    let core = Core::bind(Options {
        db: dir.join("library.db"),
        ui: None,
        port: 0,
        bench_out: None,
        audio: None,
        mpv: None,
        play_counts_between_seconds: None,
    })
    .unwrap();
    let base = format!("http://127.0.0.1:{}", core.port());
    std::thread::spawn(move || core.run());
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into();
    let client = Client { agent, base };
    let folder = saved.to_string_lossy().into_owned();
    assert_eq!(
        client.post("/api/downloads/folder", json!({ "folder": folder }))["folder"].as_str(),
        Some(folder.as_str())
    );
    client.post("/api/addons", json!({ "link": link }));
    client.post("/api/addons", json!({ "link": eclipse_link }));
    // A song an add-on found, kept in the library.
    let keep = |addon: &str, title: &str| -> i64 {
        let (_, found) = client.get(&format!(
            "/api/addons/search?q={title}&addon={addon}&limit=1"
        ));
        let track = found["groups"][0]["tracks"][0].clone();
        client.post(
            "/api/tracks/keep",
            json!({ "addon": addon, "track": track }),
        )["id"]
            .as_i64()
            .unwrap()
    };
    let until_settled = || -> Value {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let (_, list) = client.get("/api/downloads");
            let c = &list["counts"];
            if c["queued"] == 0 && c["saving"] == 0 {
                return list;
            }
            assert!(Instant::now() < deadline, "still saving: {list}");
            std::thread::sleep(Duration::from_millis(50));
        }
    };

    // Through the contract's download route.
    let echo = keep("demo.folder", "echo");
    assert_eq!(
        client.post("/api/downloads", json!({ "ids": [echo] }))["queued"],
        1
    );
    let list = until_settled();
    let row = &list["rows"][0];
    assert_eq!(
        (
            row["id"].as_i64(),
            row["state"].as_str(),
            row["origin"].as_str(),
            row["codec"].as_str(),
            row["addon"].as_str()
        ),
        (
            Some(echo),
            Some("saved"),
            Some("file"),
            Some("pcm"),
            Some("demo.folder")
        ),
        "{list}"
    );
    let file = saved.join("Unknown artist").join("echo.wav");
    assert!(file.is_file(), "{list}");
    // What the add-on was asked for is counted (its allowance is the listener's).
    let (_, used) = client.get("/api/addons/use?since=0");
    let demo = &used["addons"]["demo.folder"];
    assert_eq!(
        (demo["downloads"].as_u64(), demo["streams"].as_u64()),
        (Some(1), Some(0)),
        "{used}"
    );
    assert!(demo["found_at_ms"].is_i64(), "{used}");
    // Its tags say what the library knows it by.
    {
        use lofty::file::TaggedFileExt;
        use lofty::tag::Accessor;
        let tagged = lofty::read_from_path(&file).unwrap();
        let tag = tagged.primary_tag().unwrap();
        assert_eq!(
            (tag.title().as_deref(), tag.artist().as_deref()),
            (Some("echo"), Some("Unknown artist"))
        );
    }
    // Asked again: it is a file now, nothing to do.
    assert_eq!(
        client.post("/api/downloads", json!({ "ids": [echo] }))["queued"],
        0
    );

    // From an add-on made for Eclipse: its stream is the whole file.
    let foxtrot = keep("demo.folder.eclipse", "foxtrot");
    client.post("/api/downloads", json!({ "ids": [foxtrot] }));
    let list = until_settled();
    assert_eq!(list["counts"]["saved"], 2, "{list}");
    assert!(saved.join("Unknown artist").join("foxtrot.wav").is_file());

    // Given back: the file goes, its emptied folder with it, and the song plays through the add-ons again.
    client.post("/api/downloads/remove", json!({ "ids": [echo, foxtrot] }));
    assert!(!file.exists() && !saved.join("Unknown artist").exists());
    assert!(saved.is_dir(), "the downloads folder itself stays");
    let (_, rows) = client.get("/api/search?q=echo&limit=5");
    assert_eq!(rows["rows"][0]["origin"].as_str(), Some("described"));
    assert_eq!(
        client.get("/api/downloads").1["counts"],
        json!({ "queued": 0, "saving": 0, "saved": 0, "failed": 0 })
    );

    // With no add-on left that can save it, it waits, and saving says why: nothing is marked as not saved (an add-on
    // switched off for a while would otherwise fail every song on the list).
    client.post("/api/addons/remove", json!({ "id": "demo.folder" }));
    client.post("/api/addons/remove", json!({ "id": "demo.folder.eclipse" }));
    client.post("/api/downloads", json!({ "ids": [echo] }));
    let deadline = Instant::now() + Duration::from_secs(10);
    let list = loop {
        let (_, list) = client.get("/api/downloads");
        if !list["held"].is_null() {
            break list;
        }
        assert!(Instant::now() < deadline, "saving did not wait: {list}");
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(
        (
            list["counts"]["failed"].as_u64(),
            list["counts"]["queued"].as_u64(),
            list["held"]["why"].as_str()
        ),
        (Some(0), Some(1), Some("there is no add-on to save it from")),
        "{list}"
    );
    // An add-on added again: saving goes on at once (it does not wait out its minute), and the song is saved.
    client.post("/api/addons", json!({ "link": link }));
    let list = until_settled();
    assert_eq!(list["counts"]["saved"].as_u64(), Some(1), "{list}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn autoplay_goes_on_with_songs_like_the_last_when_the_queue_ends() {
    let Some(engine) = engine() else {
        eprintln!("SKIPPED autoplay: no libmpv found");
        return;
    };
    let dir = std::env::temp_dir().join(format!("stash-api-autoplay-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let music = dir.join("Music");
    std::fs::create_dir_all(&music).unwrap();
    for name in ["one", "two", "three", "four"] {
        silence_for(&music.join(format!("{name}.wav")), 4);
    }
    let db = dir.join("library.db");
    {
        let mut library = Library::open(&db).unwrap();
        scan_folder(&mut library, &music, |_| {}).unwrap();
    }
    let core = Core::bind(Options {
        db: db.clone(),
        ui: None,
        port: 0,
        bench_out: None,
        audio: Some(Output::Silent),
        mpv: Some(engine),
        play_counts_between_seconds: None,
    })
    .unwrap();
    let base = format!("http://127.0.0.1:{}", core.port());
    std::thread::spawn(move || core.run());
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into();
    let client = Client { agent, base };
    let until = |what: &str, wanted: &dyn Fn(&Value) -> bool| -> Value {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let (_, state) = client.get("/api/player");
            if wanted(&state) {
                return state;
            }
            assert!(Instant::now() < deadline, "waited for {what}: {state}");
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    assert_eq!(
        client.get("/api/settings/autoplay").1,
        json!({ "on": true })
    );
    let one = client.get("/api/search?q=one&limit=1").1["rows"][0]["id"]
        .as_i64()
        .unwrap();

    // One song queued: as it starts, the other three follow it (no file can be picked twice).
    client.post("/api/player/play", json!({ "items": [{ "id": one }] }));
    let grown = until("the queue to grow", &|s| s["queue_len"].as_u64() == Some(4));
    assert_eq!(grown["index"].as_u64(), Some(0));
    let (_, queue) = client.get("/api/player/queue?offset=0&limit=10");
    let mut ids: Vec<i64> = queue["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["id"].as_i64())
        .collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), 4, "{queue}");

    // Switched off: the queue ends where it ends.
    assert_eq!(
        client.post("/api/settings/autoplay", json!({ "on": false })),
        json!({ "on": false })
    );
    client.post("/api/player/play", json!({ "items": [{ "id": one }] }));
    until("the song to start", &|s| {
        s["status"] == "playing" && s["queue_len"].as_u64() == Some(1)
    });
    std::thread::sleep(Duration::from_millis(2500));
    assert_eq!(client.get("/api/player").1["queue_len"].as_u64(), Some(1));

    // The queue's last song can't be played (no add-on has it): it is passed over before it starts, and autoplay
    // goes on all the same.
    client.post("/api/settings/autoplay", json!({ "on": true }));
    let file = json!({
        "kind": "stash-web-library", "v": 1, "generator": "a test",
        "likes": [{ "item": { "title": "Nowhere", "artist": "Nobody" }, "likedAt": 1_759_838_400_000i64 }]
    })
    .to_string();
    assert_eq!(client.upload("/api/import", file.as_bytes()).0, 200);
    let id = |q: &str| {
        client.get(&format!("/api/search?q={q}&limit=1")).1["rows"][0]["id"]
            .as_i64()
            .unwrap()
    };
    client.post(
        "/api/player/play",
        json!({ "items": [{ "id": id("two") }, { "id": id("nowhere") }] }),
    );
    let grown = until(
        "the queue to grow past the song that can't be played",
        &|s| s["queue_len"].as_u64().is_some_and(|n| n > 2),
    );
    // The player says which song it passed over (the window offers to find it).
    assert_eq!(grown["error_id"].as_i64(), Some(id("nowhere")), "{grown}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_page_asks_the_program_around_the_core_for_the_mini_player() {
    use stashd::serve::View;
    use std::sync::{Arc, Mutex};

    let dir = std::env::temp_dir().join(format!("stash-api-window-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let options = |name: &str| Options {
        db: dir.join(name),
        ui: None,
        port: 0,
        bench_out: None,
        audio: None,
        mpv: None,
        play_counts_between_seconds: None,
    };
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into();
    let ask = |base: &str, body: Value| -> (u16, Value) {
        let mut response = agent
            .post(&format!("{base}/api/window"))
            .send_json(body)
            .unwrap();
        (
            response.status().as_u16(),
            response.body_mut().read_json().unwrap_or(Value::Null),
        )
    };

    // A core on its own (served to a browser) has no window to change.
    let alone = Core::bind(options("alone.db")).unwrap();
    let base = format!("http://127.0.0.1:{}", alone.port());
    std::thread::spawn(move || alone.run());
    let client = Client {
        agent: agent.clone(),
        base: base.clone(),
    };
    assert_eq!(client.get("/api/window"), (200, json!({ "mini": false })));
    assert_eq!(ask(&base, json!({ "view": "mini" })).0, 404);

    // Inside a program that owns its windows, the ask reaches it, and its answer is the reply.
    let asked: Arc<Mutex<Vec<View>>> = Arc::default();
    let works = Arc::new(Mutex::new(true));
    let shell = {
        let (asked, works) = (Arc::clone(&asked), Arc::clone(&works));
        Arc::new(move |view: View| {
            asked.lock().unwrap().push(view);
            *works.lock().unwrap()
        })
    };
    let windowed = Core::bind(options("windowed.db"))
        .unwrap()
        .with_window(shell);
    let base = format!("http://127.0.0.1:{}", windowed.port());
    std::thread::spawn(move || windowed.run());
    let client = Client {
        agent: agent.clone(),
        base: base.clone(),
    };
    assert_eq!(client.get("/api/window"), (200, json!({ "mini": true })));
    assert_eq!(
        client.post("/api/window", json!({ "view": "mini" })),
        json!({ "view": "mini" })
    );
    assert_eq!(
        client.post("/api/window", json!({ "view": "full" })),
        json!({ "view": "full" })
    );
    assert_eq!(ask(&base, json!({ "view": "small" })).0, 400);
    *works.lock().unwrap() = false;
    assert_eq!(ask(&base, json!({ "view": "mini" })).0, 503);
    assert_eq!(*asked.lock().unwrap(), [View::Mini, View::Full, View::Mini]);
}

#[test]
fn songs_no_add_on_finds_wait_to_be_fixed_by_hand() {
    let dir = std::env::temp_dir().join(format!("stash-api-unfound-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (served, saved) = (dir.join("Served"), dir.join("Saved"));
    std::fs::create_dir_all(&served).unwrap();
    silence(&served.join("golf.wav"));
    silence(&served.join("hotel.wav"));
    let addon = DemoAddon::bind(&served, 0, Duration::ZERO).unwrap();
    let link = addon.link();
    std::thread::spawn(move || addon.run());
    let core = Core::bind(Options {
        db: dir.join("library.db"),
        ui: None,
        port: 0,
        bench_out: None,
        audio: None,
        mpv: None,
        play_counts_between_seconds: None,
    })
    .unwrap();
    let base = format!("http://127.0.0.1:{}", core.port());
    std::thread::spawn(move || core.run());
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into();
    let client = Client { agent, base };
    client.post(
        "/api/downloads/folder",
        json!({ "folder": saved.to_string_lossy() }),
    );
    // Golf is on the add-on; Hotel is too, but the library's length for it is not the add-on's (so asking for it
    // finds nothing); India is nowhere.
    let song = |title: &str, ms: u64| json!({ "title": title, "artist": "Unknown artist", "durationMs": ms });
    let file = json!({
        "kind": "stash-web-library", "v": 1, "generator": "a test",
        "likes": [
            { "item": song("golf", 2_000), "likedAt": 1_759_838_400_300i64 },
            { "item": song("hotel", 95_000), "likedAt": 1_759_838_400_200i64 },
            { "item": song("india", 2_000), "likedAt": 1_759_838_400_100i64 }
        ]
    })
    .to_string();
    assert_eq!(client.upload("/api/import", file.as_bytes()).0, 200);
    client.post("/api/addons", json!({ "link": link }));
    let id = |title: &str| {
        client.get(&format!("/api/search?q={title}&limit=1")).1["rows"][0]["id"]
            .as_i64()
            .unwrap()
    };
    let (golf, hotel, india) = (id("golf"), id("hotel"), id("india"));
    // Until nothing is coming in, and nothing waits to be saved or saving waits.
    let save = |ids: &[i64]| {
        client.post("/api/downloads", json!({ "ids": ids }));
        client.post("/api/downloads/retry", json!({ "ids": ids }));
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let (_, list) = client.get("/api/downloads");
            let c = &list["counts"];
            if c["saving"] == 0 && (c["queued"] == 0 || !list["held"].is_null()) {
                return list;
            }
            assert!(Instant::now() < deadline, "still saving: {list}");
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    let unfound = || client.get("/api/unfound").1;

    // An add-on's "I don't have it" counts only once it is finding other songs it is asked for. Until then India
    // waits: asked once, its "no" is not believed; tried again, the "no" is remembered, nothing is asked, and saving
    // waits instead of asking over and over.
    let list = save(&[india]);
    assert_eq!(
        (
            list["counts"]["queued"].as_u64(),
            list["counts"]["failed"].as_u64(),
            list["held"]["why"].as_str()
        ),
        (
            Some(1),
            Some(0),
            Some("your add-ons are not finding songs just now")
        ),
        "{list}"
    );
    assert_eq!(unfound()["open"], 0);
    // Golf is found (Try again ends the wait). The add-on is finding songs now: India is asked again, its "no" is
    // believed, and it is listed.
    let list = save(&[golf]);
    assert_eq!(
        (
            list["counts"]["saved"].as_u64(),
            list["counts"]["failed"].as_u64()
        ),
        (Some(1), Some(1)),
        "{list}"
    );
    assert_eq!(unfound()["open"], 1, "{}", unfound());
    // Hotel is asked, and listed too.
    save(&[hotel]);
    assert_eq!(unfound()["open"], 2, "{}", unfound());
    // Switched off and on again, the add-on is asked again, and its "no" for India is still believed.
    client.post(
        "/api/addons/enabled",
        json!({ "id": "demo.folder", "enabled": false }),
    );
    client.post(
        "/api/addons/enabled",
        json!({ "id": "demo.folder", "enabled": true }),
    );
    save(&[india]);
    let listed = unfound();
    let mut titles: Vec<&str> = listed["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["title"].as_str().unwrap())
        .collect();
    titles.sort_unstable();
    assert_eq!(
        (listed["open"].as_u64(), titles),
        (Some(2), vec!["hotel", "india"]),
        "{listed}"
    );
    let mut marked: Vec<i64> = serde_json::from_value(listed["marked"].clone()).unwrap();
    marked.sort_unstable();
    assert_eq!(marked, {
        let mut both = vec![hotel, india];
        both.sort_unstable();
        both
    });

    // The add-on's closest results for Hotel, searched as the library knows it, or in other words.
    let (status, found) = client.get(&format!("/api/unfound/{hotel}/candidates"));
    assert_eq!(status, 200, "{found}");
    assert_eq!(found["query"].as_str(), Some("Unknown artist hotel"));
    let tracks = &found["groups"][0]["tracks"];
    let pick = tracks
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["title"] == "hotel")
        .unwrap_or_else(|| panic!("{found}"))["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        client
            .get(&format!("/api/unfound/{hotel}/candidates?q=golf"))
            .1["query"]
            .as_str(),
        Some("golf")
    );
    assert_eq!(client.get("/api/unfound/12345678/candidates").0, 404);

    // Picked: it leaves the list, and the save that failed goes again and comes from the pick.
    let fixed = client.post(
        "/api/unfound/fix",
        json!({ "id": hotel, "addon": "demo.folder", "track": pick }),
    );
    assert_eq!(
        (fixed["open"].as_u64(), fixed["saving"].as_bool()),
        (Some(1), Some(true)),
        "{fixed}"
    );
    let deadline = Instant::now() + Duration::from_secs(20);
    while client.get("/api/downloads").1["counts"]["saved"] != 2 {
        assert!(
            Instant::now() < deadline,
            "{}",
            client.get("/api/downloads").1
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(saved.join("Unknown artist").join("hotel.wav").is_file());

    // "None of these": off the list, still known not to play.
    let aside = client.post("/api/unfound/aside", json!({ "ids": [india] }));
    assert_eq!(
        (aside["open"].as_u64(), aside["marked"].clone()),
        (Some(0), json!([india]))
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_song_played_from_an_add_on_is_kept_and_plays_again_without_it() {
    let Some(engine) = engine() else {
        eprintln!("SKIPPED played copies: no libmpv found");
        return;
    };
    let dir = std::env::temp_dir().join(format!("stash-api-played-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let served = dir.join("Served");
    std::fs::create_dir_all(&served).unwrap();
    // Not a WAV: the player hangs up on one early and asks for it again from its sound on, and of a song that did not
    // come through whole in one answer no copy is kept (a short one mostly has, before it hangs up).
    flac_silence(&served.join("kilo.flac"), 3);
    let addon = DemoAddon::bind(&served, 0, Duration::ZERO).unwrap();
    let link = addon.link();
    std::thread::spawn(move || addon.run());
    let core = Core::bind(Options {
        db: dir.join("library.db"),
        ui: None,
        port: 0,
        bench_out: None,
        audio: Some(Output::Silent),
        mpv: Some(engine),
        play_counts_between_seconds: None,
    })
    .unwrap();
    let base = format!("http://127.0.0.1:{}", core.port());
    std::thread::spawn(move || core.run());
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into();
    let client = Client { agent, base };
    let until = |what: &str, wanted: &dyn Fn() -> Option<Value>| -> Value {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            if let Some(found) = wanted() {
                return found;
            }
            // What there is to go by when it does not come: the player's word, and the copies' folder.
            if Instant::now() >= deadline {
                let copies: Vec<_> = std::fs::read_dir(dir.join("Played"))
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|e| (e.file_name(), e.metadata().map(|m| m.len()).ok()))
                    .collect();
                let (_, player) = client.get("/api/player");
                panic!("waited for {what}; copies: {copies:?}; the player says {player}");
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    let file = json!({
        "kind": "stash-web-library", "v": 1, "generator": "a test",
        "likes": [{ "item": { "title": "kilo", "artist": "Unknown artist", "durationMs": 3000 }, "likedAt": 1_759_838_400_000i64 }]
    })
    .to_string();
    assert_eq!(client.upload("/api/import", file.as_bytes()).0, 200);
    client.post("/api/addons", json!({ "link": link }));
    let kilo = client.get("/api/search?q=kilo&limit=1").1["rows"][0]["id"]
        .as_i64()
        .unwrap();
    assert_eq!(
        client.get("/api/played").1,
        json!({ "songs": 0, "bytes": 0, "cap_mb": 2048 })
    );

    // Played from the add-on: the engine reads it through the core, which keeps what passes.
    client.post("/api/player/play", json!({ "items": [{ "id": kilo }] }));
    let room = until("the copy to be kept", &|| {
        let (_, room) = client.get("/api/played");
        (room["songs"] == 1).then_some(room)
    });
    let size = std::fs::metadata(served.join("kilo.flac")).unwrap().len();
    assert_eq!(room["bytes"].as_u64(), Some(size), "{room}");
    let copy = dir.join("Played").join(format!("{kilo}.flac"));
    assert_eq!(
        std::fs::read(&copy).unwrap(),
        std::fs::read(served.join("kilo.flac")).unwrap()
    );

    // One stream was asked of the add-on.
    let (_, used) = client.get("/api/addons/use?since=0");
    assert_eq!(
        used["addons"]["demo.folder"]["streams"].as_u64(),
        Some(1),
        "{used}"
    );

    // A track played from the add-on's own search, not in the library, goes through the core as well (held to the
    // add-on's reach), and no copy is kept of it.
    let found = client.get("/api/addons/search?q=kilo").1;
    let track = found["groups"][0]["tracks"][0].clone();
    assert!(track["id"].is_string(), "{found}");
    client.post("/api/player/stop", json!({}));
    client.post(
        "/api/player/play",
        json!({ "addon": "demo.folder", "tracks": [track] }),
    );
    until("the add-on's track to play", &|| {
        let (_, s) = client.get("/api/player");
        (s["status"] == "playing" && s["served_by"] == "demo.folder").then_some(s)
    });
    let ended = until("the add-on's track to end", &|| {
        let (_, s) = client.get("/api/player");
        (s["resting"] == true).then_some(s)
    });
    assert!(ended["error"].is_null(), "{ended}");
    let (_, used) = client.get("/api/addons/use?since=0");
    assert_eq!(
        used["addons"]["demo.folder"]["streams"].as_u64(),
        Some(2),
        "{used}"
    );
    assert_eq!(client.get("/api/played").1["songs"], 1);
    assert!(!dir.join("Played").join("0.flac").exists());

    // With the add-on gone, it plays from the copy.
    client.post("/api/addons/remove", json!({ "id": "demo.folder" }));
    client.post("/api/player/stop", json!({}));
    client.post("/api/player/play", json!({ "items": [{ "id": kilo }] }));
    let state = until("it to play from the copy", &|| {
        let (_, s) = client.get("/api/player");
        (s["status"] == "playing").then_some(s)
    });
    assert!(state["served_by"].is_null(), "{state}");
    assert!(state["error"].is_null(), "{state}");

    // Cleared: the copy is gone.
    client.post("/api/player/stop", json!({}));
    assert_eq!(client.post("/api/played/clear", json!({}))["songs"], 0);
    assert!(!copy.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn smart_playlists_fill_themselves_and_are_not_edited_by_hand() {
    let dir = std::env::temp_dir().join(format!("stash-api-smart-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let core = Core::bind(Options {
        db: dir.join("library.db"),
        ui: None,
        port: 0,
        bench_out: None,
        audio: None,
        mpv: None,
        play_counts_between_seconds: None,
    })
    .unwrap();
    let base = format!("http://127.0.0.1:{}", core.port());
    std::thread::spawn(move || core.run());
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into();
    let client = Client { agent, base };
    let song = |title: &str, artist: &str| json!({ "title": title, "artist": artist, "durationMs": 200_000 });
    let file = json!({
        "kind": "stash-web-library", "v": 1, "generator": "a test",
        "likes": [
            { "item": song("Quiet Rooms", "The Lanterns"), "likedAt": 1_759_838_400_300i64 },
            { "item": song("Afterglow", "Beyoncé"), "likedAt": 1_759_838_400_200i64 },
            { "item": song("Paper Boats", "The Lanterns"), "likedAt": 1_759_838_400_100i64 }
        ]
    })
    .to_string();
    assert_eq!(client.upload("/api/import", file.as_bytes()).0, 200);
    let titles = |answer: &Value| -> Vec<String> {
        answer["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["title"].as_str().unwrap().to_string())
            .collect()
    };

    // Made with rules: listed with them, and as many songs as they pick.
    let made = client.post(
        "/api/playlists",
        json!({ "name": "Lanterns", "rules": { "rules": [{ "field": "artist", "op": "contains", "value": "lanterns" }], "order": "title" } }),
    );
    let smart = made["id"].as_i64().unwrap();
    let listed = made["playlists"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == smart)
        .unwrap()
        .clone();
    assert_eq!(listed["tracks"], 2, "{listed}");
    assert_eq!(listed["rules"]["order"], "title", "{listed}");
    assert_eq!(
        titles(&client.get(&format!("/api/playlists/{smart}/tracks")).1),
        ["Paper Boats", "Quiet Rooms"]
    );

    // Its songs are its rules': none are added, removed or moved by hand.
    let afterglow = client.get("/api/search?q=afterglow&limit=1").1["rows"][0]["id"].clone();
    for (verb, body) in [
        ("add", json!({ "ids": [afterglow] })),
        ("remove", json!({ "index": 0 })),
        ("move", json!({ "from": 0, "to": 1 })),
    ] {
        let (status, said) = client.send(&format!("/api/playlists/{smart}/{verb}"), body);
        assert_eq!(status, 409, "{verb}: {said}");
    }

    // The editor's preview: how many, and the first few; rules that make no sense are refused in words.
    let preview = client.post(
        "/api/playlists/preview",
        json!({ "rules": { "rules": [{ "field": "artist", "op": "contains", "value": "beyonce" }] } }),
    );
    assert_eq!(
        (preview["count"].as_u64(), titles(&preview)),
        (Some(1), vec!["Afterglow".to_string()])
    );
    let (status, said) = client.send(
        "/api/playlists/preview",
        json!({ "rules": { "rules": [{ "field": "artist", "op": "at_least", "value": 3 }] } }),
    );
    assert_eq!(status, 400, "{said}");
    assert!(said.to_string().contains("cannot be compared"), "{said}");

    // New rules; a playlist made by hand takes none.
    let changed = client.post(
        &format!("/api/playlists/{smart}/rules"),
        json!({ "rules": { "rules": [{ "field": "liked", "op": "is" }], "order": "title" } }),
    );
    assert_eq!(changed["done"], true, "{changed}");
    assert_eq!(
        titles(&client.get(&format!("/api/playlists/{smart}/tracks")).1),
        ["Afterglow", "Paper Boats", "Quiet Rooms"]
    );
    let plain = client.post("/api/playlists", json!({ "name": "By hand" }))["id"].clone();
    let refused = client.post(
        &format!("/api/playlists/{plain}/rules"),
        json!({ "rules": { "rules": [] } }),
    );
    assert_eq!(refused["done"], false, "{refused}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_web_page_cannot_use_the_core_and_the_window_can() {
    let dir = std::env::temp_dir().join(format!("stash-api-pages-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let core = Core::bind(Options {
        db: dir.join("library.db"),
        ui: None,
        port: 0,
        bench_out: None,
        audio: None,
        mpv: None,
        play_counts_between_seconds: None,
    })
    .unwrap();
    let base = format!("http://127.0.0.1:{}", core.port());
    std::thread::spawn(move || core.run());
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into();
    let status = |headers: &[(&str, &str)]| {
        let mut asked = agent.get(format!("{base}/api/counts"));
        for (name, value) in headers {
            asked = asked.header(*name, *value);
        }
        asked.call().unwrap().status().as_u16()
    };
    let other = ("Sec-Fetch-Site", "cross-site");
    // A web page's image, or its no-cors request: from another site, naming no page of the window.
    assert_eq!(status(&[other]), 403);
    assert_eq!(
        status(&[other, ("Referer", "https://pages.example/a/page")]),
        403
    );
    assert_eq!(status(&[other, ("Origin", "https://pages.example")]), 403);
    // The window: by its origin, or, for its pictures, by the page they were asked from.
    assert_eq!(status(&[other, ("Origin", "http://tauri.localhost")]), 200);
    assert_eq!(
        status(&[other, ("Referer", "http://tauri.localhost/library")]),
        200
    );
    // On a Mac and on Linux (tauri://localhost) a picture never names the page it was asked from: a plain one says as
    // little as a web page's, above, and one asked for with crossorigin says the window's origin.
    assert_eq!(status(&[other, ("Origin", "tauri://localhost")]), 200);
    // The page the core serves itself, the listener typing the address, and programs that are not browsers.
    assert_eq!(status(&[("Sec-Fetch-Site", "same-origin")]), 200);
    assert_eq!(status(&[("Sec-Fetch-Site", "none")]), 200);
    assert_eq!(status(&[]), 200);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_page_at_the_windows_address_needs_the_windows_key() {
    let dir = std::env::temp_dir().join(format!("stash-api-key-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let core = Core::bind(Options {
        db: dir.join("library.db"),
        ui: None,
        port: 0,
        bench_out: None,
        audio: None,
        mpv: None,
        play_counts_between_seconds: None,
    })
    .unwrap()
    .with_key("a-key-for-this-run".into());
    let port = core.port();
    let base = format!("http://127.0.0.1:{port}");
    std::thread::spawn(move || core.run());
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into();
    let status = |path: &str, headers: &[(&str, &str)]| {
        let mut asked = agent.get(format!("{base}{path}"));
        for (name, value) in headers {
            asked = asked.header(*name, *value);
        }
        asked.call().unwrap().status().as_u16()
    };
    let other = ("Sec-Fetch-Site", "cross-site");
    let window = ("Origin", "http://tauri.localhost");
    // A page at tauri.localhost in a browser names the window's origin, but has no key, or not this run's.
    assert_eq!(status("/api/counts", &[other, window]), 403);
    assert_eq!(status("/api/counts?k=a-guess", &[other, window]), 403);
    assert_eq!(
        status(
            "/api/counts",
            &[other, ("Referer", "http://tauri.localhost/library")]
        ),
        403
    );
    // The window has it: its requests, and its pictures.
    assert_eq!(
        status("/api/counts?k=a-key-for-this-run", &[other, window]),
        200
    );
    assert_eq!(
        status(
            "/api/tracks?offset=0&limit=5&k=a-key-for-this-run",
            &[other, ("Origin", "tauri://localhost")]
        ),
        200
    );
    assert_eq!(
        status(
            "/api/counts?k=a-key-for-this-run",
            &[other, ("Referer", "http://tauri.localhost/library")]
        ),
        200
    );
    // The page the core serves itself, and programs that are not browsers, need no key.
    let own = format!("http://127.0.0.1:{port}");
    assert_eq!(
        status(
            "/api/counts",
            &[("Sec-Fetch-Site", "same-origin"), ("Origin", own.as_str())]
        ),
        200
    );
    assert_eq!(status("/api/counts", &[]), 200);
    let _ = std::fs::remove_dir_all(&dir);
}

/// How the stand-in for ListenBrainz behaves.
#[derive(Clone, Copy, PartialEq)]
enum Mood {
    Taking,
    Away,
    Refusing,
    /// Calls every play wrong, as a server set up wrongly may.
    Wrong,
}

/// A stand-in for ListenBrainz: it checks a token, and what is sent, the way the service does; it keeps what it takes,
/// and it can be away, or refuse every token.
struct Brainz {
    url: String,
    mood: std::sync::Arc<std::sync::Mutex<Mood>>,
    got: std::sync::Arc<std::sync::Mutex<Vec<Value>>>,
}

impl Brainz {
    fn start() -> Self {
        use std::sync::{Arc, Mutex};
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let url = format!(
            "http://127.0.0.1:{}",
            server.server_addr().to_ip().unwrap().port()
        );
        let mood = Arc::new(Mutex::new(Mood::Taking));
        let got = Arc::new(Mutex::new(Vec::new()));
        let (moods, kept) = (Arc::clone(&mood), Arc::clone(&got));
        std::thread::spawn(move || {
            for mut request in server.incoming_requests() {
                let token = request
                    .headers()
                    .iter()
                    .find(|h| h.field.equiv("Authorization"))
                    .map(|h| h.value.as_str().to_string())
                    .unwrap_or_default();
                let mut body = String::new();
                let _ = request.as_reader().read_to_string(&mut body);
                let refused = json!({ "code": 401, "error": "Invalid authorization token." });
                let (status, answer) = match request.url() {
                    "/1/validate-token" if token == "Token good" => (
                        200,
                        json!({ "code": 200, "message": "Token valid.", "valid": true, "user_name": "listener" }),
                    ),
                    "/1/validate-token" => (
                        200,
                        json!({ "code": 200, "message": "Token invalid.", "valid": false }),
                    ),
                    "/1/submit-listens" => match *moods.lock().unwrap() {
                        _ if token != "Token good" => (401, refused),
                        Mood::Refusing => (401, refused),
                        Mood::Away => (503, Value::Null),
                        Mood::Wrong => (
                            400,
                            json!({ "code": 400, "error": "Every play is wrong here." }),
                        ),
                        Mood::Taking => match checked(&body) {
                            Ok(taken) => {
                                kept.lock().unwrap().push(taken);
                                (200, json!({ "status": "ok" }))
                            }
                            Err(why) => (400, json!({ "code": 400, "error": why })),
                        },
                    },
                    _ => (404, json!({ "code": 404, "error": "Not found" })),
                };
                let text = if answer.is_null() {
                    String::new()
                } else {
                    answer.to_string()
                };
                let _ = request
                    .respond(tiny_http::Response::from_string(text).with_status_code(status));
            }
        });
        Brainz { url, mood, got }
    }

    fn be(&self, mood: Mood) {
        *self.mood.lock().unwrap() = mood;
    }

    /// The listens taken of one kind ("single", "import", "playing_now"), in the order they came.
    fn listens(&self, kind: &str) -> Vec<Value> {
        self.got
            .lock()
            .unwrap()
            .iter()
            .filter(|sent| sent["listen_type"] == kind)
            .flat_map(|sent| sent["payload"].as_array().cloned().unwrap_or_default())
            .collect()
    }

    /// The titles of the plays taken ("single" and "import").
    fn plays(&self) -> Vec<String> {
        let mut plays = self.listens("single");
        plays.extend(self.listens("import"));
        plays
            .iter()
            .map(|l| {
                l["track_metadata"]["track_name"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string()
            })
            .collect()
    }
}

/// What ListenBrainz checks of what is sent to it.
fn checked(body: &str) -> Result<Value, String> {
    let sent: Value =
        serde_json::from_str(body).map_err(|_| "Cannot parse JSON document".to_string())?;
    let kind = sent["listen_type"]
        .as_str()
        .ok_or("JSON document must contain listen_type")?;
    let payload = sent["payload"]
        .as_array()
        .ok_or("JSON document must contain payload")?;
    match kind {
        "single" | "playing_now" if payload.len() != 1 => {
            return Err(format!(
                "JSON document should contain exactly one listen for {kind}"
            ));
        }
        "import" if payload.is_empty() => {
            return Err("JSON document should not contain an empty payload".into());
        }
        "single" | "playing_now" | "import" => {}
        _ => return Err("listen_type must be one of 'single', 'import' or 'playing_now'".into()),
    }
    for listen in payload {
        for key in ["artist_name", "track_name"] {
            if !listen["track_metadata"][key]
                .as_str()
                .is_some_and(|s| !s.is_empty())
            {
                return Err(format!(
                    "JSON document does not contain required track_metadata.{key}"
                ));
            }
        }
        match (kind, listen.get("listened_at")) {
            ("playing_now", Some(_)) => {
                return Err(
                    "JSON document must not contain listened_at while submitting playing_now"
                        .into(),
                );
            }
            ("single" | "import", None) => {
                return Err("JSON document must contain listened_at".into());
            }
            ("single" | "import", Some(at)) if !at.as_i64().is_some_and(|t| t > 1_033_430_400) => {
                return Err("Value for key listened_at is too low".into());
            }
            _ => {}
        }
    }
    Ok(sent)
}

/// Waits up to 10 s for `done`.
fn until(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < deadline, "waited 10 s for: {what}");
        std::thread::sleep(Duration::from_millis(25));
    }
}

#[test]
fn plays_go_to_listenbrainz_and_wait_while_it_is_away() {
    let Some(engine) = engine() else {
        eprintln!("SKIPPED scrobbling: no libmpv found");
        return;
    };
    let dir = std::env::temp_dir().join(format!("stash-api-scrobble-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (music, catalogue) = (dir.join("Music"), dir.join("Catalogue"));
    std::fs::create_dir_all(&music).unwrap();
    std::fs::create_dir_all(&catalogue).unwrap();
    silence(&music.join("untagged.wav"));
    for name in ["alpha", "bravo", "charlie"] {
        silence(&catalogue.join(format!("{name}.wav")));
    }
    let db = dir.join("library.db");
    {
        let mut library = Library::open(&db).unwrap();
        assert_eq!(scan_folder(&mut library, &music, |_| {}).unwrap().added, 1);
    }
    let brainz = Brainz::start();
    let core = Core::bind(Options {
        db,
        ui: None,
        port: 0,
        bench_out: None,
        audio: Some(Output::Silent),
        mpv: Some(engine),
        // The rule's floor of 30 s would leave nothing to count in 2 s of silence: here half the track decides.
        play_counts_between_seconds: Some((0.2, 240.0)),
    })
    .unwrap();
    let base = format!("http://127.0.0.1:{}", core.port());
    std::thread::spawn(move || core.run());
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into();
    let client = Client { agent, base };
    let demo = DemoAddon::bind(&catalogue, 0, Duration::from_millis(20)).unwrap();
    let link = demo.link();
    std::thread::spawn(move || demo.run());
    client.post("/api/addons", json!({ "link": link }));
    let target = || client.get("/api/scrobbling").1["targets"][0].clone();
    let play = |id: &str, title: &str, artist: &str| {
        client.post(
            "/api/player/play",
            json!({ "addon": "demo.folder", "tracks": [{ "id": id, "title": title, "artist": artist, "album": "Night Drive" }] }),
        );
    };

    // No service yet. A token the service does not take, no token, and an address that is not one are refused in words.
    assert_eq!(client.get("/api/scrobbling").1, json!({ "targets": [] }));
    let refused = |body: Value| {
        let (status, answer) = client.send("/api/scrobbling", body);
        (
            status,
            answer["error"]["message"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
        )
    };
    assert_eq!(
        refused(json!({ "token": "wrong", "url": brainz.url })),
        (400, "That server did not take that token".to_string())
    );
    assert_eq!(
        refused(json!({ "token": " ", "url": brainz.url })),
        (400, "A token is needed".to_string())
    );
    assert_eq!(
        refused(json!({ "token": "good", "url": "ftp://example.org" })).0,
        400
    );
    assert_eq!(
        refused(json!({ "token": "good", "url": format!("{}/elsewhere", brainz.url) })),
        (
            400,
            "Nothing at that address answers as ListenBrainz does".to_string()
        )
    );

    // The right token, at the address of one of the service's own paths: the service is kept at its root, under the
    // name it knows the listener by, and the token is never given back.
    let added = client.post(
        "/api/scrobbling",
        json!({ "token": "good", "url": format!("{}/1/submit-listens", brainz.url) }),
    );
    let id = added["id"].as_i64().unwrap();
    assert!(
        !added.to_string().contains("good"),
        "the token is not given back: {added}"
    );
    let kept = &added["targets"][0];
    assert_eq!(
        (
            kept["url"].as_str(),
            kept["user"].as_str(),
            kept["enabled"].as_bool(),
            kept["waiting"].as_i64()
        ),
        (
            Some(brainz.url.as_str()),
            Some("listener"),
            Some(true),
            Some(0)
        )
    );

    // A file without tags plays and counts, and is not sent: "Unknown artist" names no one.
    client.post("/api/player/play", json!({ "offset": 0 }));
    until("the untagged file's play to count", || {
        client.get("/api/history?offset=0&limit=5").1["rows"]
            .as_array()
            .is_some_and(|r| r.len() == 1)
    });

    // A song from an add-on: shown as playing now, then sent once its play counts.
    let before = (std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        - 1) as i64;
    play("1", "Paper Boats", "The Lanterns");
    until("the play to be taken", || brainz.plays() == ["Paper Boats"]);
    let now = brainz.listens("playing_now");
    assert_eq!(now[0]["track_metadata"]["track_name"], "Paper Boats");
    assert!(
        now.iter()
            .all(|l| l["track_metadata"]["track_name"] != "untagged")
    );
    let single = &brainz.listens("single")[0];
    let at = single["listened_at"].as_i64().unwrap();
    assert!(
        at >= before && at <= before + 10,
        "listened_at {at} is when it began"
    );
    let song = &single["track_metadata"];
    assert_eq!(
        (
            song["artist_name"].as_str(),
            song["release_name"].as_str(),
            song["additional_info"]["media_player"].as_str()
        ),
        (Some("The Lanterns"), Some("Night Drive"), Some("Stash"))
    );
    until("the service to show it sent", || target()["sent"] == 1);
    assert_eq!(
        (target()["waiting"].as_i64(), target()["trouble"].is_null()),
        (Some(0), true)
    );

    // The service is away: the play waits, with why in words, and goes when the service is asked again.
    brainz.be(Mood::Away);
    play("2", "Afterglow", "Mira Sol");
    until("the play to wait", || {
        target()["waiting"] == 1 && target()["trouble"]["message"] == "it answered 503"
    });
    brainz.be(Mood::Taking);
    client.post(&format!("/api/scrobbling/{id}/again"), json!({}));
    until("the waiting play to be taken", || target()["sent"] == 2);
    assert_eq!(brainz.plays(), ["Paper Boats", "Afterglow"]);
    assert_eq!(
        (target()["waiting"].as_i64(), target()["trouble"].is_null()),
        (Some(0), true)
    );

    // The token is refused: plays wait and nothing is sent, until the token is given again.
    brainz.be(Mood::Refusing);
    play("3", "Cinder Hands", "Oda Lune");
    until("the token to be refused", || {
        target()["refused"] == true && target()["waiting"] == 1
    });
    assert_eq!(target()["trouble"]["message"], "it refused the token");
    brainz.be(Mood::Taking);
    client.post(
        "/api/scrobbling",
        json!({ "token": "good", "url": brainz.url }),
    );
    until("the play to go once the token is given again", || {
        target()["sent"] == 3
    });
    assert_eq!(brainz.plays(), ["Paper Boats", "Afterglow", "Cinder Hands"]);
    assert_eq!(target()["refused"], false);

    // A service that calls every play wrong takes none: the play waits, and is not let go.
    brainz.be(Mood::Wrong);
    play("2", "Afterglow", "Mira Sol");
    until("the service to be in trouble", || {
        target()["waiting"] == 1
            && target()["trouble"]["message"]
                == "it took none of the plays it was sent: Every play is wrong here."
    });
    assert_eq!(target()["dropped"], 0);
    brainz.be(Mood::Taking);
    client.post(&format!("/api/scrobbling/{id}/again"), json!({}));
    until("the waiting play to be taken", || target()["sent"] == 4);

    // Off: plays are not kept for it.
    let off = client.post(
        &format!("/api/scrobbling/{id}/enabled"),
        json!({ "enabled": false }),
    );
    assert_eq!(off["targets"][0]["enabled"], false);
    play("1", "Paper Boats", "The Lanterns");
    // Past the point its play counts (1 s of 2 s), then to its end: the play counted, and was not kept for the service.
    client.player_until("the song past the point its play counts", |s| {
        s["track"]["title"] == "Paper Boats"
            && s["status"] == "playing"
            && s["position_ms"].as_u64().is_some_and(|p| p >= 1100)
    });
    let ended = client.player_until("the song to end", |s| s["resting"] == true);
    assert!(ended["error"].is_null(), "it played through: {ended}");
    assert_eq!(
        (target()["waiting"].as_i64(), target()["sent"].as_i64()),
        (Some(0), Some(4))
    );
    assert_eq!(brainz.plays().len(), 4);

    // Removed; a service that is not there is said to be so.
    assert_eq!(
        client.post(&format!("/api/scrobbling/{id}/remove"), json!({})),
        json!({ "targets": [] })
    );
    assert_eq!(
        client
            .send(&format!("/api/scrobbling/{id}/again"), json!({}))
            .0,
        404
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn offline_plays_only_what_is_here_and_asks_no_add_on() {
    let Some(engine) = engine() else {
        eprintln!("SKIPPED offline: no libmpv found");
        return;
    };
    let dir = std::env::temp_dir().join(format!("stash-api-offline-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (music, catalogue) = (dir.join("Music"), dir.join("Catalogue"));
    std::fs::create_dir_all(&music).unwrap();
    std::fs::create_dir_all(&catalogue).unwrap();
    for name in ["first", "second"] {
        silence(&music.join(format!("{name}.wav")));
    }
    for name in ["alpha", "bravo", "charlie"] {
        silence(&catalogue.join(format!("{name}.wav")));
    }
    let db = dir.join("library.db");
    {
        let mut library = Library::open(&db).unwrap();
        assert_eq!(scan_folder(&mut library, &music, |_| {}).unwrap().added, 2);
    }
    let core = Core::bind(Options {
        db: db.clone(),
        ui: None,
        port: 0,
        bench_out: None,
        audio: Some(Output::Silent),
        mpv: Some(engine),
        play_counts_between_seconds: None,
    })
    .unwrap();
    let base = format!("http://127.0.0.1:{}", core.port());
    std::thread::spawn(move || core.run());
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into();
    let client = Client { agent, base };
    let demo = DemoAddon::bind(&catalogue, 0, Duration::from_millis(20)).unwrap();
    let link = demo.link();
    std::thread::spawn(move || demo.run());
    client.post("/api/addons", json!({ "link": link.clone() }));

    // Two of the add-on's songs, kept in the library: they play from the add-on.
    let (_, found) = client.get("/api/addons/search?q=a&limit=10");
    let keep = |title: &str| {
        let track = found["groups"][0]["tracks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["title"] == title)
            .unwrap()
            .clone();
        client.post(
            "/api/tracks/keep",
            json!({ "addon": "demo.folder", "track": track }),
        )["id"]
            .as_i64()
            .unwrap()
    };
    let (alpha, bravo) = (keep("alpha"), keep("bravo"));
    let (_, files) = client.get("/api/tracks?offset=0&limit=10");
    let file = |title: &str| {
        files["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["title"] == title)
            .unwrap()["id"]
            .as_i64()
            .unwrap()
    };
    let (first, second) = (file("first"), file("second"));
    // "alpha" has a copy kept as it was played (as the relay keeps one).
    {
        let played = dir.join("Played");
        std::fs::create_dir_all(&played).unwrap();
        let name = format!("{alpha}.wav");
        silence(&played.join(&name));
        let bytes = std::fs::metadata(played.join(&name)).unwrap().len();
        let mut library = Library::open(&db).unwrap();
        let (kept, _) = library
            .keep_played_copy(
                alpha,
                &name,
                bytes,
                Some("lossless"),
                Some("demo.folder"),
                1,
            )
            .unwrap();
        assert!(kept);
    }
    let mix = client.post("/api/playlists", json!({ "name": "Mixed" }))["id"]
        .as_i64()
        .unwrap();
    client.post(
        &format!("/api/playlists/{mix}/add"),
        json!({ "ids": [bravo, first, alpha, second] }),
    );

    // Each row says whether it plays with no connection: a file here, or a song with a copy kept.
    let (_, rows) = client.get(&format!("/api/playlists/{mix}/tracks?offset=0&limit=10"));
    let here: Vec<(&str, bool)> = rows["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["title"].as_str().unwrap(), r["here"].as_bool().unwrap()))
        .collect();
    assert_eq!(
        here,
        [
            ("bravo", false),
            ("first", true),
            ("alpha", true),
            ("second", true)
        ]
    );

    // Offline, and it holds from one run to the next.
    assert_eq!(client.get("/api/offline").1, json!({ "offline": false, "mode": null }));
    assert_eq!(
        client.post("/api/offline", json!({ "offline": true })),
        json!({ "offline": true, "mode": null })
    );
    assert_eq!(
        Library::open(&db)
            .unwrap()
            .setting("offline")
            .unwrap()
            .as_deref(),
        Some("1")
    );

    // Songs none of which is here are refused in words.
    let (status, refused) = client.send("/api/player/play", json!({ "ids": [bravo] }));
    assert_eq!(
        (status, refused["error"]["message"].as_str()),
        (
            409,
            Some("Stash is offline, and none of that is on this computer")
        )
    );
    // From the top of the list, the song that is not here is passed over and the queue holds only what is: the kept
    // copy plays, and no add-on is asked.
    client.post("/api/player/play", json!({ "playlist": mix, "offset": 0 }));
    let (_, queue) = client.get("/api/player/queue");
    let titles: Vec<&str> = queue["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, ["first", "alpha", "second"]);
    let copy = client.player_until("alpha from its copy", |s| {
        s["track"]["title"] == "alpha" && s["status"] == "playing"
    });
    assert_eq!(
        (copy["tier"].as_str(), copy["served_by"].as_str()),
        (Some("lossless"), None)
    );
    let (_, used) = client.get("/api/addons/use?since=0");
    assert_eq!(
        used["addons"]["demo.folder"]["streams"], 0,
        "no add-on was asked: {used}"
    );

    // Nothing else asks an add-on: a search, adding one, a song's candidates.
    assert_eq!(client.get("/api/addons/search?q=a").0, 409);
    assert_eq!(client.send("/api/addons", json!({ "link": link })).0, 409);
    assert_eq!(
        client.get(&format!("/api/unfound/{bravo}/candidates")).0,
        409
    );
    // Nor is a scrobbling service asked to check a token.
    assert_eq!(
        client.send("/api/scrobbling", json!({ "token": "good" })).0,
        409
    );
    // A song that is not here is not added to the queue; one that is, is.
    assert_eq!(
        client
            .send("/api/player/enqueue", json!({ "items": [{ "id": bravo }] }))
            .0,
        409
    );
    assert_eq!(
        client
            .send("/api/player/enqueue", json!({ "items": [{ "id": first }] }))
            .0,
        200
    );

    // Back online, the add-on's songs play again.
    assert_eq!(
        client.post("/api/offline", json!({ "offline": false })),
        json!({ "offline": false, "mode": null })
    );

    // How Stash runs, chosen once: on the listener's own files only it is offline, and stays so until they choose
    // otherwise (going back online by the switch alone does nothing).
    assert_eq!(
        client.post("/api/offline", json!({ "mode": "local" })),
        json!({ "offline": true, "mode": "local" })
    );
    assert_eq!(
        client.post("/api/offline", json!({ "offline": false })),
        json!({ "offline": true, "mode": "local" })
    );
    assert_eq!(
        client.get("/api/offline").1,
        json!({ "offline": true, "mode": "local" })
    );
    assert_eq!(
        client.post("/api/offline", json!({ "mode": "everything" })),
        json!({ "offline": false, "mode": "everything" })
    );
    client.post("/api/player/play", json!({ "playlist": mix, "offset": 0 }));
    let online = client.player_until("bravo from the add-on", |s| {
        s["track"]["title"] == "bravo" && s["status"] == "playing"
    });
    assert_eq!(online["served_by"].as_str(), Some("demo.folder"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn shortcuts_are_held_by_the_shell_and_do_what_they_say() {
    use stashd::serve::View;
    use std::sync::{Arc, Mutex};

    let Some(engine) = engine() else {
        eprintln!("SKIPPED shortcuts: no libmpv found");
        return;
    };
    let dir = std::env::temp_dir().join(format!("stash-api-shortcuts-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (music, catalogue) = (dir.join("Music"), dir.join("Catalogue"));
    std::fs::create_dir_all(&music).unwrap();
    std::fs::create_dir_all(&catalogue).unwrap();
    for name in ["first", "second"] {
        silence_for(&music.join(format!("{name}.wav")), 30);
    }
    silence_for(&catalogue.join("alpha.wav"), 30);
    let db = dir.join("library.db");
    {
        let mut library = Library::open(&db).unwrap();
        assert_eq!(scan_folder(&mut library, &music, |_| {}).unwrap().added, 2);
    }

    // A stand-in for the desktop shell: it notes each set of keys it is handed, and another app has Ctrl+Alt+Down.
    type Held = Vec<(String, String)>;
    let held: Arc<Mutex<Vec<Held>>> = Arc::default();
    let keys_shell = {
        let held = Arc::clone(&held);
        Arc::new(move |wanted: &[(String, String)]| {
            held.lock().unwrap().push(wanted.to_vec());
            wanted
                .iter()
                .filter(|(_, keys)| keys == "Ctrl+Alt+Down")
                .map(|(action, _)| (action.clone(), "Another app uses those keys".to_string()))
                .collect::<Vec<_>>()
        })
    };
    let shown: Arc<Mutex<Vec<View>>> = Arc::default();
    let window_shell = {
        let shown = Arc::clone(&shown);
        Arc::new(move |view: View| {
            shown.lock().unwrap().push(view);
            true
        })
    };
    let core = Core::bind(Options {
        db: db.clone(),
        ui: None,
        port: 0,
        bench_out: None,
        audio: Some(Output::Silent),
        mpv: Some(engine),
        play_counts_between_seconds: None,
    })
    .unwrap()
    .with_window(window_shell)
    .with_shortcuts(keys_shell);
    let base = format!("http://127.0.0.1:{}", core.port());
    std::thread::spawn(move || core.run());
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into();
    let client = Client { agent, base };
    let last_held = || held.lock().unwrap().last().cloned();
    let pairs = |list: &[(&str, &str)]| -> Vec<(String, String)> {
        list.iter()
            .map(|(a, k)| (a.to_string(), k.to_string()))
            .collect()
    };

    // Off at first: the shell is asked to hold nothing. Each action has its keys, the like and show none.
    until("the shell to be asked once", || last_held().is_some());
    assert_eq!(last_held(), Some(Vec::new()));
    let (_, first) = client.get("/api/settings/shortcuts");
    assert_eq!(
        first,
        json!({
            "available": true,
            "on": false,
            "actions": ["toggle", "next", "previous", "volume_up", "volume_down", "like", "show"],
            "keys": {
                "toggle": "Ctrl+Alt+Home", "next": "Ctrl+Alt+PageDown", "previous": "Ctrl+Alt+PageUp",
                "volume_up": "Ctrl+Alt+Up", "volume_down": "Ctrl+Alt+Down", "like": "", "show": ""
            },
            "trouble": {}
        })
    );

    // On: the shell holds the five with keys, and says which one another app has.
    let on = client.post("/api/settings/shortcuts", json!({ "on": true }));
    let five = pairs(&[
        ("like", ""),
        ("next", "Ctrl+Alt+PageDown"),
        ("previous", "Ctrl+Alt+PageUp"),
        ("show", ""),
        ("toggle", "Ctrl+Alt+Home"),
        ("volume_down", "Ctrl+Alt+Down"),
        ("volume_up", "Ctrl+Alt+Up"),
    ])
    .into_iter()
    .filter(|(_, keys)| !keys.is_empty())
    .collect::<Vec<_>>();
    assert_eq!(last_held(), Some(five.clone()));
    assert_eq!(
        (&on["on"], &on["trouble"]),
        (
            &json!(true),
            &json!({ "volume_down": "Another app uses those keys" })
        )
    );

    // Keys the listener picks are named one way; keys another shortcut has, keys that would take typing, and an
    // action there is not, are refused in words.
    let liked = client.post(
        "/api/settings/shortcuts",
        json!({ "keys": { "like": "alt+ctrl+End" } }),
    );
    assert_eq!(liked["keys"]["like"], "Ctrl+Alt+End");
    assert!(
        last_held()
            .unwrap()
            .contains(&("like".into(), "Ctrl+Alt+End".into()))
    );
    let (status, taken) = client.send(
        "/api/settings/shortcuts",
        json!({ "keys": { "show": "Ctrl+Alt+Home" } }),
    );
    assert_eq!(
        (status, &taken["error"]["taken_by"]),
        (409, &json!("toggle"))
    );
    let (status, typing) = client.send(
        "/api/settings/shortcuts",
        json!({ "keys": { "show": "KeyS" } }),
    );
    assert_eq!(
        (status, typing["error"]["message"].as_str()),
        (
            400,
            Some("A shortcut needs Ctrl, Alt or the Windows key, with one other key")
        )
    );
    assert_eq!(
        client
            .send(
                "/api/settings/shortcuts",
                json!({ "keys": { "dance": "Ctrl+Alt+F9" } })
            )
            .0,
        404
    );
    // While the listener picks keys, none is held; then they all are again.
    client.post("/api/settings/shortcuts", json!({ "paused": true }));
    assert_eq!(last_held(), Some(Vec::new()));
    client.post("/api/settings/shortcuts", json!({ "paused": false }));
    assert_eq!(last_held().unwrap().len(), 6);
    // Kept in the library.
    let stored = Library::open(&db)
        .unwrap()
        .setting("shortcuts")
        .unwrap()
        .unwrap();
    assert!(
        stored.contains("Ctrl+Alt+End") && stored.contains("\"on\":true"),
        "{stored}"
    );

    // What each key does. Play and pause.
    let (_, files) = client.get("/api/tracks?offset=0&limit=10");
    let file = |title: &str| {
        files["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["title"] == title)
            .unwrap()["id"]
            .as_i64()
            .unwrap()
    };
    let (first, second) = (file("first"), file("second"));
    client.post("/api/player/volume", json!({ "percent": 100 }));
    client.post("/api/player/play", json!({ "ids": [first, second] }));
    client.player_until("first to play", |s| {
        s["track"]["title"] == "first" && s["status"] == "playing"
    });
    let act = |action: &str| client.send("/api/shortcut", json!({ "action": action }));
    assert_eq!(act("toggle").0, 200);
    client.player_until("a pause", |s| s["status"] == "paused");
    act("toggle");
    client.player_until("playing again", |s| s["status"] == "playing");
    // Next and previous.
    act("next");
    client.player_until("second", |s| s["track"]["title"] == "second");
    act("previous");
    client.player_until("first again", |s| s["track"]["title"] == "first");
    // The volume, in steps of 5, never past 100.
    act("volume_down");
    act("volume_down");
    assert_eq!(client.get("/api/player").1["volume"], 90);
    for _ in 0..3 {
        act("volume_up");
    }
    assert_eq!(client.get("/api/player").1["volume"], 100);

    // A like: the song playing is liked, and the count of changes every window reads goes up.
    let before = client.get("/api/player").1["edits"].as_i64().unwrap();
    let (status, like) = act("like");
    assert_eq!((status, &like["id"]), (200, &json!(first)));
    let (_, likes) = client.get("/api/liked?offset=0&limit=10");
    assert_eq!(likes["rows"][0]["title"], "first");
    assert_eq!(
        client.get("/api/player").1["edits"].as_i64().unwrap(),
        before + 1
    );
    // A like in a window counts too, and its answer says the count, so that window knows the change was its own.
    let unliked = client.post("/api/tracks/like", json!({ "id": first, "liked": false }));
    assert_eq!(unliked["edits"].as_i64().unwrap(), before + 2);

    // An add-on's song is made a song of the library, and liked.
    let demo = DemoAddon::bind(&catalogue, 0, Duration::from_millis(20)).unwrap();
    let link = demo.link();
    std::thread::spawn(move || demo.run());
    client.post("/api/addons", json!({ "link": link }));
    let (_, found) = client.get("/api/addons/search?q=alpha&limit=10");
    let alpha = found["groups"][0]["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["title"] == "alpha")
        .unwrap()
        .clone();
    client.post(
        "/api/player/play",
        json!({ "addon": "demo.folder", "tracks": [alpha] }),
    );
    client.player_until("alpha from the add-on", |s| {
        s["track"]["title"] == "alpha" && s["status"] == "playing"
    });
    let (status, kept) = act("like");
    assert_eq!(status, 200, "{kept}");
    let (_, likes) = client.get("/api/liked?offset=0&limit=10");
    let titles: Vec<&str> = likes["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, ["alpha"]);
    assert_eq!(likes["rows"][0]["id"], kept["id"]);

    // Show brings the full window, and an action there is not is refused.
    assert_eq!(act("show"), (200, json!({ "done": true })));
    assert_eq!(*shown.lock().unwrap(), [View::Full]);
    assert_eq!(act("dance").0, 404);

    // Switched off, nothing is held.
    client.post("/api/settings/shortcuts", json!({ "on": false }));
    assert_eq!(last_held(), Some(Vec::new()));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn without_a_shell_there_are_no_shortcuts_to_hold() {
    let dir =
        std::env::temp_dir().join(format!("stash-api-shortcuts-alone-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let core = Core::bind(Options {
        db: dir.join("library.db"),
        ui: None,
        port: 0,
        bench_out: None,
        audio: Some(Output::Silent),
        mpv: None,
        play_counts_between_seconds: None,
    })
    .unwrap();
    let base = format!("http://127.0.0.1:{}", core.port());
    std::thread::spawn(move || core.run());
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into();
    let client = Client { agent, base };
    let (_, alone) = client.get("/api/settings/shortcuts");
    assert_eq!(
        (&alone["available"], &alone["on"]),
        (&json!(false), &json!(false))
    );
    // The choice is still kept, for a program that can hold the keys.
    let on = client.post("/api/settings/shortcuts", json!({ "on": true }));
    assert_eq!((&on["on"], &on["trouble"]), (&json!(true), &json!({})));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn offline_takes_back_the_song_handed_ahead() {
    let Some(engine) = engine() else {
        eprintln!("SKIPPED offline ahead: no libmpv found");
        return;
    };
    let dir = std::env::temp_dir().join(format!("stash-api-offline-ahead-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (music, catalogue) = (dir.join("Music"), dir.join("Catalogue"));
    std::fs::create_dir_all(&music).unwrap();
    std::fs::create_dir_all(&catalogue).unwrap();
    // "first" is long enough that the next song is asked for only near its end (30 s before).
    silence_for(&music.join("first.wav"), 60);
    silence(&music.join("second.wav"));
    silence_for(&catalogue.join("bravo.wav"), 30);
    let db = dir.join("library.db");
    {
        let mut library = Library::open(&db).unwrap();
        assert_eq!(scan_folder(&mut library, &music, |_| {}).unwrap().added, 2);
    }
    let core = Core::bind(Options {
        db: db.clone(),
        ui: None,
        port: 0,
        bench_out: None,
        audio: Some(Output::Silent),
        mpv: Some(engine),
        play_counts_between_seconds: None,
    })
    .unwrap();
    let base = format!("http://127.0.0.1:{}", core.port());
    std::thread::spawn(move || core.run());
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into();
    let client = Client { agent, base };
    let demo = DemoAddon::bind(&catalogue, 0, Duration::from_millis(20)).unwrap();
    let link = demo.link();
    std::thread::spawn(move || demo.run());
    client.post("/api/addons", json!({ "link": link }));
    let (_, found) = client.get("/api/addons/search?q=bravo&limit=10");
    let bravo = found["groups"][0]["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["title"] == "bravo")
        .unwrap()
        .clone();
    let (_, files) = client.get("/api/tracks?offset=0&limit=10");
    let file = |title: &str| {
        files["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["title"] == title)
            .unwrap()["id"]
            .as_i64()
            .unwrap()
    };
    let streams =
        || client.get("/api/addons/use?since=0").1["addons"]["demo.folder"]["streams"].clone();

    // Online: a file, the add-on's song, another file. Near the first one's end, the add-on's song is asked for and
    // handed to the engine, ready to follow without a gap.
    client.post(
        "/api/player/play",
        json!({ "items": [{ "id": file("first") }, { "addon": "demo.folder", "track": bravo }, { "id": file("second") }] }),
    );
    client.player_until("first to play", |s| {
        s["track"]["title"] == "first" && s["status"] == "playing"
    });
    client.post("/api/player/seek", json!({ "seconds": 45 }));
    until("the add-on's song to be asked for", || streams() == 1);
    std::thread::sleep(Duration::from_millis(400));

    // Offline: it is taken back. The song playing plays on; when it ends, the add-on's song is passed over (the add-on
    // is not asked again) and the next file plays.
    client.post("/api/offline", json!({ "offline": true }));
    // The queue says which of its songs play with no connection (the window dims the others).
    let (_, queue) = client.get("/api/player/queue");
    let here: Vec<(&str, bool)> = queue["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["title"].as_str().unwrap(), r["here"].as_bool().unwrap()))
        .collect();
    assert_eq!(here, [("first", true), ("bravo", false), ("second", true)]);
    let (_, still) = client.get("/api/player");
    assert_eq!(
        (still["track"]["title"].as_str(), still["status"].as_str()),
        (Some("first"), Some("playing"))
    );
    client.post("/api/player/seek", json!({ "seconds": 59.5 }));
    let next = client.player_until("the song after first", |s| {
        s["status"] == "playing" && s["track"]["title"] != "first"
    });
    assert_eq!(next["track"]["title"], "second", "{next}");
    assert_eq!(streams(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn paused_saving_keeps_the_list_and_resume_goes_on_with_it() {
    let dir = std::env::temp_dir().join(format!("stash-api-pause-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (served, saved) = (dir.join("Served"), dir.join("Saved"));
    std::fs::create_dir_all(&served).unwrap();
    silence(&served.join("echo.wav"));
    let addon = DemoAddon::bind(&served, 0, Duration::ZERO).unwrap();
    let link = addon.link();
    std::thread::spawn(move || addon.run());
    let core = Core::bind(Options {
        db: dir.join("library.db"),
        ui: None,
        port: 0,
        bench_out: None,
        audio: None,
        mpv: None,
        play_counts_between_seconds: None,
    })
    .unwrap();
    let base = format!("http://127.0.0.1:{}", core.port());
    std::thread::spawn(move || core.run());
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into();
    let client = Client { agent, base };
    client.post("/api/downloads/folder", json!({ "folder": saved.to_string_lossy() }));
    client.post("/api/addons", json!({ "link": link }));
    let (_, found) = client.get("/api/addons/search?q=echo&addon=demo.folder&limit=1");
    let track = found["groups"][0]["tracks"][0].clone();
    let echo = client.post("/api/tracks/keep", json!({ "addon": "demo.folder", "track": track }))["id"]
        .as_i64()
        .unwrap();

    // Paused first: the song goes on the list and stays there.
    assert_eq!(client.post("/api/downloads/pause", json!({ "on": true }))["paused"], true);
    assert_eq!(client.post("/api/downloads", json!({ "ids": [echo] }))["queued"], 1);
    std::thread::sleep(Duration::from_secs(3));
    let (_, list) = client.get("/api/downloads");
    assert_eq!(list["paused"], true);
    assert_eq!((list["counts"]["queued"].as_i64(), list["counts"]["saved"].as_i64()), (Some(1), Some(0)), "{list}");

    // Resume: it is saved.
    assert_eq!(client.post("/api/downloads/pause", json!({ "on": false }))["paused"], false);
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let (_, list) = client.get("/api/downloads");
        if list["counts"]["saved"] == 1 {
            break;
        }
        assert!(Instant::now() < deadline, "not saved after Resume: {list}");
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_list_kept_on_this_computer_saves_its_songs_and_those_that_come_later() {
    let dir =
        std::env::temp_dir().join(format!("stash-api-kept-lists-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (served, saved) = (dir.join("Served"), dir.join("Saved"));
    std::fs::create_dir_all(&served).unwrap();
    for name in ["echo", "foxtrot", "golf", "hotel", "india", "juliet"] {
        silence(&served.join(format!("{name}.wav")));
    }
    let addon = DemoAddon::bind(&served, 0, Duration::ZERO).unwrap();
    let link = addon.link();
    std::thread::spawn(move || addon.run());
    let core = Core::bind(Options {
        db: dir.join("library.db"),
        ui: None,
        port: 0,
        bench_out: None,
        audio: None,
        mpv: None,
        play_counts_between_seconds: None,
    })
    .unwrap();
    let base = format!("http://127.0.0.1:{}", core.port());
    std::thread::spawn(move || core.run());
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into();
    let client = Client { agent, base };
    let folder = saved.to_string_lossy().into_owned();
    client.post("/api/downloads/folder", json!({ "folder": folder }));
    client.post("/api/addons", json!({ "link": link }));
    let keep = |title: &str| -> i64 {
        let (_, found) = client.get(&format!(
            "/api/addons/search?q={title}&addon=demo.folder&limit=1"
        ));
        let track = found["groups"][0]["tracks"][0].clone();
        client.post(
            "/api/tracks/keep",
            json!({ "addon": "demo.folder", "track": track }),
        )["id"]
            .as_i64()
            .unwrap()
    };
    let [echo, foxtrot, golf, hotel, india, juliet] =
        ["echo", "foxtrot", "golf", "hotel", "india", "juliet"].map(keep);
    let road = client.post("/api/playlists", json!({ "name": "Road" }))["id"]
        .as_i64()
        .unwrap();
    client.post(
        &format!("/api/playlists/{road}/add"),
        json!({ "ids": [echo] }),
    );
    let kept = |path: &str| -> Value { client.get(path).1 };
    let road_kept = format!("/api/playlists/{road}/download");
    // Waits until nothing is queued or coming in and each song of the list is spoken for (a song just added is not
    // queued until the list is looked at again, a moment later), and answers how far the list is.
    let settled = |path: &str| -> Value {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let now = kept(path);
            let (_, list) = client.get("/api/downloads");
            let spoken_for: i64 = ["here", "failed", "declined"]
                .iter()
                .filter_map(|what| now[what].as_i64())
                .sum();
            if now["waiting"] == 0
                && list["counts"]["queued"] == 0
                && list["counts"]["saving"] == 0
                && now["songs"].as_i64() == Some(spoken_for)
            {
                return now;
            }
            assert!(Instant::now() < deadline, "still saving: {now} {list}");
            std::thread::sleep(Duration::from_millis(50));
        }
    };

    // Not kept: nothing is saved.
    assert_eq!(
        kept(&road_kept),
        json!({ "on": false, "songs": 1, "here": 0, "waiting": 0, "failed": 0 , "declined": 0 })
    );
    // Kept: its song is saved, and its row says so.
    let on = client.post(&road_kept, json!({ "on": true }));
    assert_eq!(on["on"], true);
    assert_eq!(
        settled(&road_kept),
        json!({ "on": true, "songs": 1, "here": 1, "waiting": 0, "failed": 0 , "declined": 0 })
    );
    let (_, lists) = client.get("/api/playlists");
    let row = lists["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == road)
        .unwrap()
        .clone();
    assert_eq!(row["download"], true, "{row}");
    assert!(saved.join("Unknown artist").join("echo.wav").is_file());
    // A song added to it later is saved too.
    client.post(
        &format!("/api/playlists/{road}/add"),
        json!({ "ids": [foxtrot] }),
    );
    assert_eq!(settled(&road_kept)["here"], 2);

    // Taken off this computer by the listener: the kept list does not put it back (each try may cost the add-on's
    // allowance), though the lists are looked at again after any change. Asked for by hand, it comes back.
    client.post("/api/downloads/remove", json!({ "ids": [foxtrot] }));
    assert!(!saved.join("Unknown artist").join("foxtrot.wav").exists());
    client.post("/api/tracks/like", json!({ "id": echo, "liked": true }));
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        kept(&road_kept),
        json!({ "on": true, "songs": 2, "here": 1, "waiting": 0, "failed": 0, "declined": 1 })
    );
    client.post("/api/downloads", json!({ "ids": [foxtrot] }));
    assert_eq!(
        settled(&road_kept),
        json!({ "on": true, "songs": 2, "here": 2, "waiting": 0, "failed": 0, "declined": 0 })
    );
    client.post("/api/tracks/like", json!({ "id": echo, "liked": false }));

    // The liked songs, kept: the liked ones are saved, and a song liked later.
    client.post("/api/tracks/like", json!({ "id": golf, "liked": true }));
    assert_eq!(
        client.post("/api/liked/download", json!({ "on": true }))["on"],
        true
    );
    assert_eq!(settled("/api/liked/download")["here"], 1);
    client.post("/api/tracks/like", json!({ "id": hotel, "liked": true }));
    assert_eq!(
        settled("/api/liked/download"),
        json!({ "on": true, "songs": 2, "here": 2, "waiting": 0, "failed": 0 , "declined": 0 })
    );

    // A song that cannot be saved (the add-on has lost it) is said so, and is not tried again on its own: keeping the
    // list again does not put it back on the list (the listener can, in Library › Downloads).
    std::fs::remove_file(served.join("india.wav")).unwrap();
    client.post(
        &format!("/api/playlists/{road}/add"),
        json!({ "ids": [india] }),
    );
    assert_eq!(settled(&road_kept)["failed"], 1);
    client.post(&road_kept, json!({ "on": false }));
    let again = client.post(&road_kept, json!({ "on": true }));
    assert_eq!(
        (&again["failed"], &again["waiting"]),
        (&json!(1), &json!(0))
    );

    // Stopped: a song added later is not saved, and the songs saved stay.
    client.post(&road_kept, json!({ "on": false }));
    client.post(
        &format!("/api/playlists/{road}/add"),
        json!({ "ids": [juliet] }),
    );
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(
        kept(&road_kept),
        json!({ "on": false, "songs": 4, "here": 2, "waiting": 0, "failed": 1 , "declined": 0 })
    );
    assert!(saved.join("Unknown artist").join("foxtrot.wav").is_file());

    // Library › Songs, "On this computer": the four saved, in title order, and a page of them anywhere.
    assert_eq!(client.get("/api/tracks/here").1["count"], 4);
    let (_, here) = client.get("/api/tracks?here=1&offset=0&limit=10");
    let titles: Vec<&str> = here["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, ["echo", "foxtrot", "golf", "hotel"], "{here}");
    assert!(
        here["rows"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["here"] == true)
    );
    let (_, page) = client.get("/api/tracks?here=1&offset=2&limit=1");
    assert_eq!(page["rows"][0]["title"], "golf", "{page}");
    // Without it, every song.
    let (_, all) = client.get("/api/tracks?offset=0&limit=10");
    assert_eq!(all["rows"].as_array().unwrap().len(), 6, "{all}");
    // Searched among them: every song's artist finds the four here, and all six without it.
    let (_, found) = client.get("/api/search?q=unknown&here=1");
    assert_eq!(found["rows"].as_array().unwrap().len(), 4, "{found}");
    assert!(
        found["rows"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["here"] == true)
    );
    let (_, found) = client.get("/api/search?q=unknown");
    assert_eq!(found["rows"].as_array().unwrap().len(), 6, "{found}");

    // Refused: a switch with no true or false, and a playlist there is not.
    assert_eq!(client.send(&road_kept, json!({ "on": "yes" })).0, 400);
    assert_eq!(client.get("/api/playlists/999999/download").0, 404);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn letting_a_list_go_takes_its_waiting_songs_off_the_list() {
    let dir = std::env::temp_dir().join(format!("stash-api-let-go-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (served, saved) = (dir.join("Served"), dir.join("Saved"));
    std::fs::create_dir_all(&served).unwrap();
    for name in ["alpha", "bravo", "charlie", "delta"] {
        silence(&served.join(format!("{name}.wav")));
    }
    // Every answer held back, so songs wait their turn while one comes in.
    let addon = DemoAddon::bind(&served, 0, Duration::from_millis(700)).unwrap();
    let link = addon.link();
    std::thread::spawn(move || addon.run());
    let core = Core::bind(Options {
        db: dir.join("library.db"),
        ui: None,
        port: 0,
        bench_out: None,
        audio: None,
        mpv: None,
        play_counts_between_seconds: None,
    })
    .unwrap();
    let base = format!("http://127.0.0.1:{}", core.port());
    std::thread::spawn(move || core.run());
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into();
    let client = Client { agent, base };
    client.post(
        "/api/downloads/folder",
        json!({ "folder": saved.to_string_lossy() }),
    );
    client.post("/api/addons", json!({ "link": link }));
    let keep = |title: &str| -> i64 {
        let (_, found) = client.get(&format!(
            "/api/addons/search?q={title}&addon=demo.folder&limit=1"
        ));
        let track = found["groups"][0]["tracks"][0].clone();
        client.post(
            "/api/tracks/keep",
            json!({ "addon": "demo.folder", "track": track }),
        )["id"]
            .as_i64()
            .unwrap()
    };
    let [alpha, bravo, charlie, delta] = ["alpha", "bravo", "charlie", "delta"].map(keep);
    let slow = client.post("/api/playlists", json!({ "name": "Slow" }))["id"]
        .as_i64()
        .unwrap();
    client.post(
        &format!("/api/playlists/{slow}/add"),
        json!({ "ids": [alpha, bravo, charlie, delta] }),
    );
    let slow_kept = format!("/api/playlists/{slow}/download");

    // Kept: the first song comes in, the rest wait. The last is liked, and the liked songs are kept too.
    assert_eq!(client.post(&slow_kept, json!({ "on": true }))["waiting"], 4);
    client.post("/api/tracks/like", json!({ "id": delta, "liked": true }));
    client.post("/api/liked/download", json!({ "on": true }));
    // Let go: the one coming in finishes, the liked one still waits its turn, and the other two are taken off.
    let off = client.post(&slow_kept, json!({ "on": false }));
    assert_eq!(
        (&off["on"], &off["waiting"]),
        (&json!(false), &json!(2)),
        "{off}"
    );
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let (_, list) = client.get("/api/downloads");
        if list["counts"]["queued"] == 0 && list["counts"]["saving"] == 0 {
            break;
        }
        assert!(Instant::now() < deadline, "still saving: {list}");
        std::thread::sleep(Duration::from_millis(50));
    }
    // Looked at again (as after any change), the kept lists do not put them back.
    client.post("/api/tracks/like", json!({ "id": alpha, "liked": true }));
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        client.get(&slow_kept).1,
        json!({ "on": false, "songs": 4, "here": 2, "waiting": 0, "failed": 0 , "declined": 0 })
    );
    let (_, list) = client.get("/api/downloads");
    let mut states: Vec<(i64, String)> = list["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["id"].as_i64().unwrap(),
                r["state"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    states.sort();
    assert_eq!(
        states,
        vec![(alpha, "saved".to_string()), (delta, "saved".to_string())],
        "{list}"
    );

    // Kept again, then deleted while its songs wait: they are taken off the list too (the one coming in finishes).
    let again = client.post(&slow_kept, json!({ "on": true }));
    assert_eq!(again["waiting"], 2, "{again}");
    let deadline = Instant::now() + Duration::from_secs(10);
    while client.get("/api/downloads").1["counts"]["saving"] != 1 {
        assert!(Instant::now() < deadline, "nothing came in");
        std::thread::sleep(Duration::from_millis(20));
    }
    client.post(&format!("/api/playlists/{slow}/delete"), json!({}));
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let (_, list) = client.get("/api/downloads");
        if list["counts"]["queued"] == 0 && list["counts"]["saving"] == 0 {
            // Alpha and delta from before, and the one that was coming in.
            assert_eq!(list["counts"]["saved"], 3, "{list}");
            break;
        }
        assert!(Instant::now() < deadline, "still saving: {list}");
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = (bravo, charlie);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_add_on_whose_allowance_is_spent_holds_saving_and_fails_nothing() {
    let dir = std::env::temp_dir().join(format!("stash-api-held-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (served, saved) = (dir.join("Served"), dir.join("Saved"));
    std::fs::create_dir_all(&served).unwrap();
    for name in ["alpha", "bravo", "charlie"] {
        silence(&served.join(format!("{name}.wav")));
    }
    let addon = DemoAddon::bind(&served, 0, Duration::ZERO).unwrap();
    let (link, spent, gone) = (addon.link(), addon.allowance_spent(), addon.out_of_reach());
    std::thread::spawn(move || addon.run());
    let core = Core::bind(Options {
        db: dir.join("library.db"),
        ui: None,
        port: 0,
        bench_out: None,
        audio: None,
        mpv: None,
        play_counts_between_seconds: None,
    })
    .unwrap();
    let base = format!("http://127.0.0.1:{}", core.port());
    std::thread::spawn(move || core.run());
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into();
    let client = Client { agent, base };
    client.post(
        "/api/downloads/folder",
        json!({ "folder": saved.to_string_lossy() }),
    );
    client.post("/api/addons", json!({ "link": link }));
    let keep = |title: &str| -> i64 {
        let (_, found) = client.get(&format!(
            "/api/addons/search?q={title}&addon=demo.folder&limit=1"
        ));
        let track = found["groups"][0]["tracks"][0].clone();
        client.post(
            "/api/tracks/keep",
            json!({ "addon": "demo.folder", "track": track }),
        )["id"]
            .as_i64()
            .unwrap()
    };
    let ids = ["alpha", "bravo", "charlie"].map(keep);
    let list = client.post("/api/playlists", json!({ "name": "Spent" }))["id"]
        .as_i64()
        .unwrap();
    client.post(&format!("/api/playlists/{list}/add"), json!({ "ids": ids }));

    let held_when = |what: &str, why: &dyn Fn(&str) -> bool| -> serde_json::Value {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let (_, now) = client.get("/api/downloads");
            if now["held"]["why"].as_str().is_some_and(why) {
                break now;
            }
            assert!(
                Instant::now() < deadline,
                "saving did not wait for {what}: {now}"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    let held_for = |words: &str| held_when(words, &|why| why.contains(words));

    // No add-on to save from (the only one is switched off): saving waits instead of failing every song.
    client.post(
        "/api/addons/enabled",
        json!({ "id": "demo.folder", "enabled": false }),
    );
    client.post(
        &format!("/api/playlists/{list}/download"),
        json!({ "on": true }),
    );
    let held = held_for("no add-on");
    assert_eq!(
        (&held["counts"]["queued"], &held["counts"]["failed"]),
        (&json!(3), &json!(0)),
        "{held}"
    );

    // Switched on while its allowance is spent: saving asks at once (it does not wait out its minute), the first song
    // is refused, and saving waits instead of asking for every song. Nothing is marked as not saved, so the kept list
    // is not left short.
    spent.store(true, std::sync::atomic::Ordering::Relaxed);
    client.post(
        "/api/addons/enabled",
        json!({ "id": "demo.folder", "enabled": true }),
    );
    held_for("allowance");
    std::thread::sleep(Duration::from_millis(500));
    let (_, now) = client.get("/api/downloads");
    assert_eq!(
        (
            &now["counts"]["queued"],
            &now["counts"]["failed"],
            &now["counts"]["saved"]
        ),
        (&json!(3), &json!(0), &json!(0)),
        "{now}"
    );
    assert!(now["held"]["until_ms"].as_i64().unwrap() > 0, "{now}");

    // The allowance is back and the listener tries again: saving asks at once. The add-on is out of reach now (no
    // connection, its server down): everyone's trouble again, and nothing was spent, so saving waits, a minute at
    // first, and still marks nothing as not saved.
    spent.store(false, std::sync::atomic::Ordering::Relaxed);
    gone.set(true).unwrap();
    client.post("/api/downloads/retry", json!({}));
    // (Not trouble that may be the song's own: nothing was asked, and the window says so.)
    let away = held_for("no add-on can be reached");
    std::thread::sleep(Duration::from_millis(500));
    let (_, now) = client.get("/api/downloads");
    assert_eq!(
        (
            &now["counts"]["queued"],
            &now["counts"]["failed"],
            &now["counts"]["saved"]
        ),
        (&json!(3), &json!(0), &json!(0)),
        "{now}"
    );
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let left = away["held"]["until_ms"].as_i64().unwrap() - now_ms;
    assert!((0..=61_000).contains(&left), "{away}");
    // Saying "online" while Stash already was (as a window that starts does) ends no wait.
    client.post("/api/offline", json!({ "offline": false }));
    let (_, now) = client.get("/api/downloads");
    assert_eq!(
        (&now["held"]["why"], &now["held"]["until_ms"]),
        (&away["held"]["why"], &away["held"]["until_ms"]),
        "{now}"
    );

    // It can be reached again, and the connection comes back (Stash was offline): saving goes on at once, without
    // waiting out its minute, and every song is saved.
    gone.set(false).unwrap();
    client.post("/api/offline", json!({ "offline": true }));
    client.post("/api/offline", json!({ "offline": false }));
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let (_, now) = client.get("/api/downloads");
        if now["counts"]["saved"] == 3 {
            assert!(now["held"].is_null(), "{now}");
            break;
        }
        assert!(Instant::now() < deadline, "still waiting: {now}");
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn songs_and_artists_chosen_not_to_be_played_are_left_out() {
    let Some(engine) = engine() else {
        eprintln!("SKIPPED blocks: no libmpv found");
        return;
    };
    let dir = std::env::temp_dir().join(format!("stash-api-blocks-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let music = dir.join("Music");
    // Two made-up artists, three songs each.
    stash_core::synth::write_files(&music.join("A"), 3, 7, 20.0, false).unwrap();
    stash_core::synth::write_files(&music.join("B"), 3, 11, 20.0, false).unwrap();
    let db = dir.join("library.db");
    {
        let mut library = Library::open(&db).unwrap();
        assert_eq!(scan_folder(&mut library, &music, |_| {}).unwrap().added, 6);
    }
    let core = Core::bind(Options {
        db,
        ui: None,
        port: 0,
        bench_out: None,
        audio: Some(Output::Silent),
        mpv: Some(engine),
        play_counts_between_seconds: None,
    })
    .unwrap();
    let base = format!("http://127.0.0.1:{}", core.port());
    std::thread::spawn(move || core.run());
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into();
    let client = Client { agent, base };
    client.post("/api/player/volume", json!({ "percent": 0 }));
    // What a queue holds is counted below: autoplay, which adds songs once a queue's last one starts, stays out.
    client.post("/api/settings/autoplay", json!({ "on": false }));
    let rows = || {
        client.get("/api/tracks?offset=0&limit=20").1["rows"]
            .as_array()
            .unwrap()
            .clone()
    };
    let all = rows();
    let artist_of = |row: &Value| row["artist"].as_str().unwrap().to_string();
    // An artist with two songs or more, and a song by another.
    let artist = all
        .iter()
        .map(artist_of)
        .find(|a| all.iter().filter(|r| artist_of(r) == *a).count() >= 2)
        .expect("an artist with two songs");
    let other = all
        .iter()
        .find(|r| artist_of(r) != artist)
        .expect("another artist's song")
        .clone();
    let queued = || -> Vec<String> {
        client.get("/api/player/queue?offset=0&limit=50").1["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["title"].as_str().unwrap().to_string())
            .collect()
    };

    // Played from a row whose place moved since the window read it: the song clicked plays, not the one now there.
    client.post(
        "/api/player/play",
        json!({ "offset": 0, "id": all[2]["id"] }),
    );
    assert_eq!(
        queued().first().map(String::as_str),
        all[2]["title"].as_str(),
        "{:?}",
        queued()
    );

    // A song chosen not to be played: its row says so, and the library played through leaves it out.
    let said = client.post(
        "/api/blocks",
        json!({ "kind": "song", "title": other["title"], "artist": other["artist"], "blocked": true }),
    );
    assert_eq!(said["rows"].as_array().unwrap().len(), 1, "{said}");
    assert_eq!(
        said["songs"],
        json!([{ "id": other["id"], "blocked": "song" }]),
        "{said}"
    );
    let flagged: Vec<Value> = rows().iter().map(|r| r["blocked"].clone()).collect();
    assert_eq!(
        flagged.iter().filter(|b| **b == "song").count(),
        1,
        "{flagged:?}"
    );
    assert_eq!(
        flagged.iter().filter(|b| b.is_null()).count(),
        5,
        "{flagged:?}"
    );
    client.post("/api/player/play", json!({ "offset": 0 }));
    let titles = queued();
    assert_eq!(titles.len(), all.len() - 1, "{titles:?}");
    assert!(!titles.contains(&other["title"].as_str().unwrap().to_string()));
    // Asked for by itself, it plays.
    client.post("/api/player/play", json!({ "ids": [other["id"]] }));
    client.player_until("the song asked for to play", |s| {
        s["track"]["title"] == other["title"] && s["status"] == "playing"
    });
    // Added to Up next with others, it is left out; by itself, it is added.
    let others: Vec<Value> = all
        .iter()
        .filter(|r| r["id"] != other["id"])
        .take(2)
        .map(|r| json!({ "id": r["id"] }))
        .collect();
    let mut group = others.clone();
    group.push(json!({ "id": other["id"] }));
    client.post("/api/player/enqueue", json!({ "items": group }));
    assert_eq!(queued().len(), 3, "{:?}", queued());
    client.post(
        "/api/player/enqueue",
        json!({ "items": [{ "id": other["id"] }] }),
    );
    assert_eq!(queued().len(), 4, "{:?}", queued());

    // An artist chosen not to be played while one of its songs plays: that song is skipped, and its other songs leave
    // Up next.
    let theirs: Vec<Value> = all
        .iter()
        .filter(|r| artist_of(r) == artist)
        .cloned()
        .collect();
    let mut list: Vec<Value> = theirs.iter().map(|r| json!({ "id": r["id"] })).collect();
    let keeper = all
        .iter()
        .find(|r| artist_of(r) != artist && r["id"] != other["id"])
        .expect("a third song by someone else")
        .clone();
    list.push(json!({ "id": keeper["id"] }));
    client.post("/api/player/play", json!({ "items": list }));
    client.player_until("the artist's first song to play", |s| {
        s["track"]["title"] == theirs[0]["title"] && s["status"] == "playing"
    });
    client.post(
        "/api/blocks",
        json!({ "kind": "artist", "artist": artist, "blocked": true }),
    );
    // The artist's songs say how they are kept out; the song chosen by itself still says it is the song.
    let kinds: Vec<Value> = rows().iter().map(|r| r["blocked"].clone()).collect();
    assert_eq!(
        kinds.iter().filter(|b| **b == "artist").count(),
        3,
        "{kinds:?}"
    );
    client.player_until("the next song by someone else", |s| {
        s["track"]["title"] == keeper["title"]
    });
    let left = queued();
    assert!(
        theirs
            .iter()
            .skip(1)
            .all(|r| !left.contains(&r["title"].as_str().unwrap().to_string())),
        "{left:?}"
    );
    // Every song from the one asked for on is the artist's: nothing plays, and it is said why.
    let ids: Vec<Value> = theirs.iter().map(|r| json!({ "id": r["id"] })).collect();
    let (status, refused) = client.send("/api/player/play", json!({ "items": ids }));
    assert_eq!(status, 409, "{refused}");

    // Played again: the artist's songs come back; the song chosen before stays out.
    client.post(
        "/api/blocks",
        json!({ "kind": "artist", "artist": artist, "blocked": false }),
    );
    let (_, listed) = client.get("/api/blocks");
    assert_eq!(listed["rows"].as_array().unwrap().len(), 1, "{listed}");
    assert_eq!(rows().iter().filter(|r| !r["blocked"].is_null()).count(), 1);

    // The song chosen not to be played, played by itself again: choosing not to play an artist leaves it playing (only
    // what a choice covers leaves the queue).
    client.post("/api/player/play", json!({ "ids": [other["id"]] }));
    client.player_until("the song chosen by itself", |s| {
        s["track"]["title"] == other["title"] && s["status"] == "playing"
    });
    client.post(
        "/api/blocks",
        json!({ "kind": "artist", "artist": artist, "blocked": true }),
    );
    std::thread::sleep(Duration::from_millis(300));
    let (_, still) = client.get("/api/player");
    assert_eq!(still["track"]["title"], other["title"], "{still}");

    // Played again by the key the list gives (what was kept of a long name may be shorter than it was).
    let (_, listed) = client.get("/api/blocks");
    let row = listed["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["kind"] == "artist")
        .expect("the artist's row")
        .clone();
    client.post(
        "/api/blocks",
        json!({ "kind": "artist", "key": row["key"], "blocked": false }),
    );
    let (_, listed) = client.get("/api/blocks");
    assert_eq!(listed["rows"].as_array().unwrap().len(), 1, "{listed}");

    // The artist's songs before the one playing leave the queue too: it may start over.
    let before: Vec<Value> = vec![
        json!({ "id": theirs[0]["id"] }),
        json!({ "id": theirs[1]["id"] }),
        json!({ "id": keeper["id"] }),
    ];
    client.post("/api/player/play", json!({ "items": before, "start": 2 }));
    client.player_until("the third song, by someone else", |s| {
        s["track"]["title"] == keeper["title"] && s["status"] == "playing"
    });
    client.post(
        "/api/blocks",
        json!({ "kind": "artist", "artist": artist, "blocked": true }),
    );
    let (_, now) = client.get("/api/player");
    assert_eq!(
        (queued(), &now["track"]["title"], &now["index"]),
        (
            vec![keeper["title"].as_str().unwrap().to_string()],
            &keeper["title"],
            &json!(0)
        ),
        "{now}"
    );
    client.post(
        "/api/blocks",
        json!({ "kind": "artist", "artist": artist, "blocked": false }),
    );

    // Several songs at once (picked in a list): chosen not to be played in one go, each by its words (one with nothing
    // to know it by is passed over), and they leave the queue; played again in one go.
    let picked = json!([
        { "title": theirs[0]["title"], "artist": theirs[0]["artist"] },
        { "title": theirs[1]["title"], "artist": theirs[1]["artist"] },
        { "title": "!!!", "artist": "?" }
    ]);
    let three = vec![
        json!({ "id": theirs[0]["id"] }),
        json!({ "id": theirs[1]["id"] }),
        json!({ "id": keeper["id"] }),
    ];
    client.post("/api/player/play", json!({ "items": three, "start": 2 }));
    client.player_until("the third song again", |s| {
        s["track"]["title"] == keeper["title"] && s["status"] == "playing"
    });
    let said = client.post(
        "/api/blocks",
        json!({ "kind": "song", "songs": picked, "blocked": true }),
    );
    let mut marked: Vec<(i64, String)> = said["songs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            (
                s["id"].as_i64().unwrap(),
                s["blocked"].as_str().unwrap_or_default().to_string(),
            )
        })
        .collect();
    marked.sort_unstable();
    let mut two = vec![
        (theirs[0]["id"].as_i64().unwrap(), "song".to_string()),
        (theirs[1]["id"].as_i64().unwrap(), "song".to_string()),
    ];
    two.sort_unstable();
    assert_eq!(
        (marked, said["rows"].as_array().map(Vec::len)),
        (two, Some(3)),
        "{said}"
    );
    let (_, now) = client.get("/api/player");
    assert_eq!(
        (queued(), &now["track"]["title"], &now["index"]),
        (
            vec![keeper["title"].as_str().unwrap().to_string()],
            &keeper["title"],
            &json!(0)
        ),
        "{now}"
    );
    let again = client.post(
        "/api/blocks",
        json!({ "kind": "song", "songs": picked, "blocked": false }),
    );
    assert_eq!(again["rows"].as_array().map(Vec::len), Some(1), "{again}");

    // Refused: no kind, no artist, a name with nothing to know it by.
    assert_eq!(
        client
            .send(
                "/api/blocks",
                json!({ "kind": "album", "artist": "x", "blocked": true })
            )
            .0,
        400
    );
    assert_eq!(
        client
            .send(
                "/api/blocks",
                json!({ "kind": "song", "title": "x", "blocked": true })
            )
            .0,
        400
    );
    assert_eq!(
        client
            .send(
                "/api/blocks",
                json!({ "kind": "artist", "artist": "!!!", "blocked": true })
            )
            .0,
        400
    );
    client.post("/api/player/stop", json!({}));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A song's credit as the artists it names, each linked to their own page when the library knows them by themselves;
/// an artist's page lists their songs with others.
#[test]
fn a_credit_names_each_artist_and_an_artist_has_their_songs_with_others() {
    let dir = std::env::temp_dir().join(format!("stash-api-credits-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let core = Core::bind(Options {
        db: dir.join("library.db"),
        ui: None,
        port: 0,
        bench_out: None,
        audio: None,
        mpv: None,
        play_counts_between_seconds: None,
    })
    .unwrap();
    let base = format!("http://127.0.0.1:{}", core.port());
    std::thread::spawn(move || core.run());
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into();
    let client = Client { agent, base };
    let likes: Vec<Value> = [
        ("One", "Drake"),
        ("Two", "Future"),
        ("Three", "Drake & Future"),
        ("Four", "Newcomer (feat. Drake)"),
        ("Five", "Simon & Garfunkel"),
    ]
    .iter()
    .enumerate()
    .map(|(n, (title, artist))| {
        json!({ "item": { "title": title, "artist": artist }, "likedAt": 1_759_838_400_000i64 + n as i64 })
    })
    .collect();
    let file = json!({ "kind": "stash-web-library", "v": 1, "likes": likes });
    let (status, _) = client.upload("/api/import", file.to_string().as_bytes());
    assert_eq!(status, 200);
    let (_, artists) = client.get("/api/artists?offset=0&limit=50");
    let id = |name: &str| -> i64 {
        artists["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["name"] == name)
            .unwrap_or_else(|| panic!("{name} in {artists}"))["id"]
            .as_i64()
            .unwrap()
    };
    let (drake, future) = (id("Drake"), id("Future"));

    let said = client.post(
        "/api/credits",
        json!({ "credits": ["Drake & Future", "Newcomer (feat. Drake)", "Simon & Garfunkel", "Drake", 7] }),
    );
    assert_eq!(
        said["credits"]["Drake & Future"],
        json!([
            { "before": "", "name": "Drake", "id": drake },
            { "before": " & ", "name": "Future", "id": future }
        ])
    );
    assert_eq!(
        said["credits"]["Newcomer (feat. Drake)"],
        json!([
            { "before": "", "name": "Newcomer" },
            { "before": " (feat. ", "name": "Drake", "after": ")", "id": drake }
        ])
    );
    // A duo's own name, and one artist: no parts. What is not a credit is passed over.
    assert_eq!(said["credits"]["Simon & Garfunkel"], json!([]));
    assert_eq!(said["credits"]["Drake"], json!([]));
    assert_eq!(
        said["credits"].as_object().map(|o| o.len()),
        Some(4),
        "{said}"
    );

    let (_, page) = client.get(&format!("/api/artists/{drake}"));
    let titles = |rows: &Value| -> Vec<String> {
        let mut out: Vec<String> = rows
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["title"].as_str().unwrap().to_string())
            .collect();
        out.sort();
        out
    };
    assert_eq!(
        (titles(&page["rows"]), titles(&page["with"])),
        (
            vec!["One".to_string()],
            vec!["Four".to_string(), "Three".into()]
        ),
        "{page}"
    );
    let (_, duo) = client.get(&format!("/api/artists/{}", id("Simon & Garfunkel")));
    assert_eq!(duo["with"], json!([]));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A playlist file from another player comes in: files the library has (by full or relative path), a file it did not
/// have (added), a song by its words; a web address and an entry naming nothing are left out. A playlist goes out as
/// an .m3u8 of its files, and that file comes back in whole.
#[cfg(windows)] // M3U written with Windows separators + a `Z:` drive; see macOS notes
#[test]
fn a_playlist_file_comes_in_and_goes_out() {
    let dir = std::env::temp_dir().join(format!("stash-api-m3u-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (music, elsewhere, lists) = (dir.join("Music"), dir.join("Elsewhere"), dir.join("Lists"));
    for folder in [&music, &elsewhere, &lists] {
        std::fs::create_dir_all(folder).unwrap();
    }
    silence(&music.join("alpha.wav"));
    silence(&music.join("bravo.wav"));
    silence(&elsewhere.join("charlie.wav"));
    let core = Core::bind(Options {
        db: dir.join("library.db"),
        ui: None,
        port: 0,
        bench_out: None,
        audio: None,
        mpv: None,
        play_counts_between_seconds: None,
    })
    .unwrap();
    let base = format!("http://127.0.0.1:{}", core.port());
    std::thread::spawn(move || core.run());
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into();
    let client = Client { agent, base };
    client.post("/api/scan", json!({ "folder": music.to_string_lossy() }));
    let deadline = Instant::now() + Duration::from_secs(10);
    while client.get("/api/counts").1["tracks"] != 2 {
        assert!(Instant::now() < deadline, "the scan did not finish");
        std::thread::sleep(Duration::from_millis(50));
    }

    let alpha = std::path::absolute(music.join("alpha.wav")).unwrap();
    let road = lists.join("Road.m3u8");
    std::fs::write(
        &road,
        format!(
            "#EXTM3U\n#PLAYLIST:Road trip\n#EXTINF:2,Unknown artist - alpha\n{}\n../Music/bravo.wav\n\
             #EXTINF:2,Someone - charlie\n..\\Elsewhere\\charlie.wav\n#EXTINF:200,Nobody Here - Far Away\n\
             Z:\\nowhere\\far away.mp3\n#EXTINF:-1,Radio\nhttp://radio.example/stream\nnameless.mp3\n",
            alpha.display()
        ),
    )
    .unwrap();
    let came = client.post(
        "/api/playlists/file",
        json!({ "path": road.to_string_lossy() }),
    );
    let brought = &came["brought"];
    assert_eq!(
        (
            brought["name"].as_str(),
            brought["songs"].as_u64(),
            brought["files"].as_u64(),
            brought["added"].as_u64(),
            brought["by_words"].as_u64(),
            brought["left_out"].as_u64()
        ),
        (
            Some("Road trip"),
            Some(4),
            Some(2),
            Some(1),
            Some(1),
            Some(2)
        ),
        "{came}"
    );
    assert!(
        came["edits"].as_u64().is_some() && came["counts"]["tracks"] == 4,
        "{came}"
    );
    let id = brought["id"].as_i64().unwrap();
    let titles = |id: i64| -> Vec<String> {
        client
            .get(&format!("/api/playlists/{id}/tracks?offset=0&limit=50"))
            .1["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["title"].as_str().unwrap().to_string())
            .collect()
    };
    assert_eq!(titles(id), ["alpha", "bravo", "charlie", "Far Away"]);

    // Out: the files, by their full paths; the song only the add-ons could play is left out, and said so.
    let mut response = client
        .agent
        .get(&format!("{}/api/playlists/{id}/file", client.base))
        .call()
        .unwrap();
    let said = |name: &str| {
        response
            .headers()
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string)
    };
    let (songs, left_out, disposition) = (
        said("x-songs"),
        said("x-left-out"),
        said("content-disposition"),
    );
    let text = response.body_mut().read_to_string().unwrap();
    assert_eq!(
        (songs.as_deref(), left_out.as_deref()),
        (Some("3"), Some("1")),
        "{text}"
    );
    assert!(
        disposition.is_some_and(|d| d.contains("Road trip.m3u8")),
        "{text}"
    );
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines[..3],
        [
            "#EXTM3U",
            "#PLAYLIST:Road trip",
            "#EXTINF:2,Unknown artist - alpha"
        ]
    );
    assert_eq!(lines[3], alpha.to_string_lossy());
    assert_eq!(lines.len(), 2 + 3 * 2, "{text}");
    // ...and it comes back in whole: every entry a file the library has.
    let again = dir.join("Again.m3u8");
    std::fs::write(&again, &text).unwrap();
    let back = client.post(
        "/api/playlists/file",
        json!({ "path": again.to_string_lossy() }),
    );
    assert_eq!(
        (
            back["brought"]["files"].as_u64(),
            back["brought"]["added"].as_u64(),
            back["brought"]["by_words"].as_u64(),
            back["brought"]["left_out"].as_u64()
        ),
        (Some(3), Some(0), Some(0), Some(0)),
        "{back}"
    );
    assert_eq!(
        titles(back["brought"]["id"].as_i64().unwrap()),
        ["alpha", "bravo", "charlie"]
    );

    // Refused, in words: not a playlist file, not there, nothing in it.
    let refused = |path: &std::path::Path| {
        let (status, said) = client.send(
            "/api/playlists/file",
            json!({ "path": path.to_string_lossy() }),
        );
        (
            status,
            said["error"]["message"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
        )
    };
    let notes = dir.join("notes.txt");
    std::fs::write(&notes, "alpha.wav\n").unwrap();
    assert_eq!(
        refused(&notes),
        (400, "That is not a playlist file (.m3u or .m3u8)".into())
    );
    assert_eq!(
        refused(&dir.join("gone.m3u")),
        (400, "That playlist file was not found".into())
    );
    let empty = dir.join("empty.m3u");
    std::fs::write(&empty, "#EXTM3U\n# nothing\n").unwrap();
    assert_eq!(
        refused(&empty),
        (400, "That playlist file has no songs in it".into())
    );
    let (status, _) = client.get("/api/playlists/999999/file");
    assert_eq!(status, 404);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_add_on_out_of_reach_while_another_says_no_is_not_the_connection_down() {
    let dir = std::env::temp_dir().join(format!("stash-api-reach-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (first, second, saved) = (dir.join("First"), dir.join("Second"), dir.join("Saved"));
    for (folder, name) in [(&first, "alpha"), (&second, "bravo")] {
        std::fs::create_dir_all(folder).unwrap();
        silence(&folder.join(format!("{name}.wav")));
    }
    // The song is the first add-on's; the second does not have it.
    let gone = DemoAddon::bind_as(&first, 0, Duration::ZERO, true).unwrap();
    let other = DemoAddon::bind(&second, 0, Duration::ZERO).unwrap();
    let (gone_link, other_link, reach) = (gone.link(), other.link(), gone.out_of_reach());
    std::thread::spawn(move || gone.run());
    std::thread::spawn(move || other.run());
    let core = Core::bind(Options {
        db: dir.join("library.db"),
        ui: None,
        port: 0,
        bench_out: None,
        audio: None,
        mpv: None,
        play_counts_between_seconds: None,
    })
    .unwrap();
    let base = format!("http://127.0.0.1:{}", core.port());
    std::thread::spawn(move || core.run());
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into();
    let client = Client { agent, base };
    client.post(
        "/api/downloads/folder",
        json!({ "folder": saved.to_string_lossy() }),
    );
    client.post("/api/addons", json!({ "link": gone_link }));
    client.post("/api/addons", json!({ "link": other_link }));
    let (_, found) = client.get("/api/addons/search?q=alpha&addon=demo.folder.eclipse&limit=1");
    let track = found["groups"][0]["tracks"][0].clone();
    let id = client.post(
        "/api/tracks/keep",
        json!({ "addon": "demo.folder.eclipse", "track": track }),
    )["id"]
        .as_i64()
        .unwrap();

    // Its add-on is out of reach, and the other answers that it does not have the song: the connection is up, so this
    // is not the wait for add-ons out of reach (which never gives a song up), but trouble that may be the song's own:
    // asked again after a wait, and not given up on yet.
    reach.set(true).unwrap();
    client.post("/api/downloads", json!({ "ids": [id] }));
    let deadline = Instant::now() + Duration::from_secs(10);
    let held = loop {
        let (_, now) = client.get("/api/downloads");
        if now["held"]["why"].is_string() {
            break now;
        }
        assert!(Instant::now() < deadline, "saving did not wait: {now}");
        std::thread::sleep(Duration::from_millis(50));
    };
    // In the words of the add-on out of reach (so it was asked), not the words for no add-on reached at all.
    let why = held["held"]["why"].as_str().unwrap();
    assert!(
        why.contains("could not be reached") && !why.contains("no add-on can be reached"),
        "{held}"
    );
    assert_eq!(
        (&held["counts"]["queued"], &held["counts"]["failed"]),
        (&json!(1), &json!(0)),
        "{held}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_add_on_s_new_version_is_shown_and_taken_only_when_the_listener_says_so() {
    let dir = std::env::temp_dir().join(format!(
        "stash-api-addon-version-test-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let served = dir.join("Served");
    std::fs::create_dir_all(&served).unwrap();
    let demo = DemoAddon::bind(&served, 0, Duration::ZERO).unwrap();
    let link = demo.link();
    std::thread::spawn(move || demo.run());
    // As it was when it was added: an older version that could only search, then on the internet.
    let db = dir.join("library.db");
    Library::open(&db)
        .unwrap()
        .save_addon(
            "demo.folder",
            &link,
            r#"{"stash":1,"id":"demo.folder","name":"Demo folder","version":"0.0.0-before","kind":"server","description":"A folder of your own files, served as an add-on on this computer.","resources":["search"],"reach":"internet"}"#,
        )
        .unwrap();
    let core = Core::bind(Options {
        db,
        ui: None,
        port: 0,
        bench_out: None,
        audio: None,
        mpv: None,
        play_counts_between_seconds: None,
    })
    .unwrap();
    let base = format!("http://127.0.0.1:{}", core.port());
    std::thread::spawn(move || core.run());
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into();
    let client = Client { agent, base };

    // Noted on the internet, it cannot be reached on this computer.
    let (_, found) = client.get("/api/addons/search?q=a");
    assert_eq!(
        found["groups"][0]["error"]["code"].as_str(),
        Some("refused"),
        "{found}"
    );

    // Nothing offered yet: nothing to take.
    let (status, _) = client.send("/api/addons/update", json!({ "id": "demo.folder" }));
    assert_eq!(status, 409);

    // Checked: what changed is said, what gives it more is marked, and nothing is taken yet.
    let checked = client.post("/api/addons/check", json!({ "id": "demo.folder" }));
    let said: Vec<(String, bool)> = checked["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                c["words"].as_str().unwrap().to_string(),
                c["more"].as_bool().unwrap(),
            )
        })
        .collect();
    let version = env!("CARGO_PKG_VERSION");
    assert_eq!(
        said,
        [
            (format!("Version {version} (was 0.0.0-before)."), false),
            (
                "It can now be asked for finding your library's songs, playing songs, lyrics and saving songs."
                    .to_string(),
                true
            ),
            (
                "It is on this computer now (was on the internet): it may send Stash to other programs on this computer."
                    .to_string(),
                true
            ),
        ],
        "{checked}"
    );
    assert_eq!(checked["version"].as_str(), Some(version));
    assert_eq!(
        checked["addons"][0]["version"].as_str(),
        Some("0.0.0-before")
    );
    assert_eq!(checked["addons"][0]["reach"].as_str(), Some("internet"));

    // Taken: as it was shown, by the token it was shown with.
    let token = checked["token"].as_str().unwrap().to_string();
    let (status, _) = client.send(
        "/api/addons/update",
        json!({ "id": "demo.folder", "token": "not-it" }),
    );
    assert_eq!(status, 409);
    let updated = client.post(
        "/api/addons/update",
        json!({ "id": "demo.folder", "token": token }),
    );
    let listed = &updated["addons"][0];
    assert_eq!(
        (listed["version"].as_str(), listed["reach"].as_str()),
        (Some(version), Some("here")),
        "{updated}"
    );
    assert_eq!(listed["resources"].as_array().unwrap().len(), 5);
    let (_, found) = client.get("/api/addons/search?q=a");
    assert!(found["groups"][0]["error"].is_null(), "{found}");

    // Taken once; checked again, it is as it is.
    let (status, _) = client.send(
        "/api/addons/update",
        json!({ "id": "demo.folder", "token": token }),
    );
    assert_eq!(status, 409);
    let again = client.post("/api/addons/check", json!({ "id": "demo.folder" }));
    assert_eq!(again["changes"], json!([]), "{again}");

    // One that is not there.
    let (status, _) = client.send("/api/addons/check", json!({ "id": "nobody" }));
    assert_eq!(status, 404);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Library › Artists in each of its orders, and the table's Last played and Liked orders with the liked songs only, over
/// HTTP: every order the window asks for is taken, one it does not know is refused (400), as the table's always was.
#[test]
fn the_artists_and_the_table_take_each_order_and_refuse_others() {
    use stash_core::table::{SortBy, TableAsk};
    let dir = std::env::temp_dir().join(format!("stash-api-sorting-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let db = dir.join("library.db");
    let track = |title: &str, artist: &str, added_at: i64| stash_core::NewTrack {
        title: title.into(),
        artist: artist.into(),
        album_artist: None,
        album: Some(format!("{artist} LP")),
        year: None,
        disc_no: 1,
        track_no: 1,
        duration_ms: 200_000,
        isrc: None,
        origin: stash_core::Origin::File,
        addon_id: None,
        locator: dir.join(format!("{title}.flac")).to_string_lossy().into_owned(),
        codec: Some("flac".into()),
        sample_rate: Some(44_100),
        bit_depth: Some(16),
        added_at,
        file_size: Some(1),
        file_mtime: Some(1),
    };
    {
        let mut library = Library::open(&db).unwrap();
        library
            .add_tracks([track("One", "beta", 10), track("Two", "Alpha", 30), track("Three", "Alpha", 20), track("Four", "Gamma", 40)])
            .unwrap();
        let id = |library: &Library, title: &str| {
            library.table_at(&TableAsk::default(), SortBy::Title, false, 0, 10).unwrap().into_iter().find(|r| r.title == title).unwrap().id
        };
        let (one, two, four) = (id(&library, "One"), id(&library, "Two"), id(&library, "Four"));
        library.record_play(one, 5_000).unwrap();
        library.record_play(two, 1_000).unwrap();
        library.record_play(two, 2_000).unwrap();
        library.set_liked(one, true, 100).unwrap();
        library.set_liked(four, true, 200).unwrap();
    }
    let core = Core::bind(Options {
        db,
        ui: None,
        port: 0,
        bench_out: None,
        audio: None,
        mpv: None,
        play_counts_between_seconds: None,
    })
    .unwrap();
    let base = format!("http://127.0.0.1:{}", core.port());
    std::thread::spawn(move || core.run());
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into();
    let client = Client { agent, base };
    let names = |path: &str| -> Vec<String> {
        let (status, page) = client.get(path);
        assert_eq!(status, 200, "{path}: {page}");
        page["rows"].as_array().unwrap().iter().map(|a| a["name"].as_str().unwrap().to_string()).collect()
    };
    let titles = |path: &str| -> Vec<String> {
        let (status, page) = client.get(path);
        assert_eq!(status, 200, "{path}: {page}");
        page["rows"].as_array().unwrap().iter().map(|r| r["title"].as_str().unwrap().to_string()).collect()
    };

    // No order asked: A to Z, as before. Each order by its name, here or not.
    assert_eq!(names("/api/artists?offset=0&limit=50"), ["Alpha", "beta", "Gamma"]);
    for (sort, wanted) in [
        ("name", ["Alpha", "beta", "Gamma"]),
        ("songs", ["Alpha", "beta", "Gamma"]),
        ("plays", ["Alpha", "beta", "Gamma"]),
        ("played", ["beta", "Alpha", "Gamma"]),
        ("added", ["Gamma", "Alpha", "beta"]),
    ] {
        assert_eq!(names(&format!("/api/artists?offset=0&limit=50&sort={sort}")), wanted, "{sort}");
        assert_eq!(names(&format!("/api/artists?offset=0&limit=50&sort={sort}&here=1")), wanted, "{sort}, here");
        // A page after another: the rest, in the same order.
        assert_eq!(names(&format!("/api/artists?offset=1&limit=50&sort={sort}")), wanted[1..], "{sort}, from the second");
    }
    for bad in ["bogus", "Name", ""] {
        for here in ["", "&here=1"] {
            let (status, said) = client.get(&format!("/api/artists?sort={bad}{here}"));
            assert_eq!(status, 400, "sort={bad}{here}: {said}");
        }
    }

    // The table takes each of its orders, either way.
    for sort in ["title", "artist", "album", "genre", "year", "length", "format", "added", "plays", "played", "liked"] {
        for down in [0, 1] {
            let (status, page) = client.get(&format!("/api/table?sort={sort}&down={down}&offset=0&limit=10"));
            assert_eq!((status, page["count"].as_u64()), (200, Some(4)), "{sort} {down}: {page}");
        }
    }
    assert_eq!(client.get("/api/table?sort=bogus").0, 400);
    assert_eq!(client.get("/api/table/ids?sort=lastplayed").0, 400);
    // Last played: the newest first, never played last.
    assert_eq!(titles("/api/table?sort=played&down=1&offset=0&limit=10"), ["One", "Two", "Three", "Four"]);
    let (_, page) = client.get("/api/table?sort=played&down=1&offset=0&limit=1");
    assert_eq!((page["rows"][0]["plays"].as_u64(), page["rows"][0]["last_played_ms"].as_i64()), (Some(1), Some(5_000)), "{page}");
    // The liked songs: the newest like first, with their plays and when each was liked.
    let (_, liked) = client.get("/api/table?sort=liked&down=1&liked=1&offset=0&limit=10");
    assert_eq!(liked["count"], 2, "{liked}");
    assert_eq!(titles("/api/table?sort=liked&down=1&liked=1&offset=0&limit=10"), ["Four", "One"]);
    assert_eq!(liked["rows"][1]["liked_at_ms"], 100);
    assert_eq!(titles("/api/table?sort=plays&down=1&liked=1&offset=0&limit=10"), ["One", "Four"]);
    let (_, ids) = client.get("/api/table/ids?sort=plays&down=1&liked=1&offset=0&limit=10");
    assert_eq!(ids["ids"].as_array().map(|a| a.len()), Some(2), "{ids}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_discord_switch_is_off_until_switched_on_and_only_where_discord_can_be_told() {
    let dir = std::env::temp_dir().join(format!("stash-api-discord-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let options = |name: &str| Options {
        db: dir.join(name),
        ui: None,
        port: 0,
        bench_out: None,
        audio: None,
        mpv: None,
        play_counts_between_seconds: None,
    };
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into();

    // A core that was given no Discord application: the switch is kept, and the page is told there is nothing to
    // show it with.
    let alone = Core::bind(options("alone.db")).unwrap();
    let base = format!("http://127.0.0.1:{}", alone.port());
    std::thread::spawn(move || alone.run());
    let client = Client { agent: agent.clone(), base };
    assert_eq!(
        client.get("/api/settings/discord"),
        (200, json!({ "available": false, "on": false }))
    );

    // With one, it is still off until the listener switches it on. Nothing plays here, so Discord is never spoken
    // to, whether or not one runs on this computer.
    let db = dir.join("given.db");
    let given = Core::bind(options("given.db"))
        .unwrap()
        .with_discord("123456789012345678".into());
    let base = format!("http://127.0.0.1:{}", given.port());
    std::thread::spawn(move || given.run());
    let client = Client { agent, base };
    assert_eq!(
        client.get("/api/settings/discord").1,
        json!({ "available": true, "on": false })
    );
    assert_eq!(
        client.post("/api/settings/discord", json!({ "on": true })),
        json!({ "available": true, "on": true })
    );
    assert_eq!(
        Library::open(&db).unwrap().setting("discord.status").unwrap().as_deref(),
        Some("1")
    );
    assert_eq!(client.get("/api/settings/discord").1["on"], true);
    // A body that does not say is "off".
    assert_eq!(client.post("/api/settings/discord", json!({})), json!({ "available": true, "on": false }));
}
