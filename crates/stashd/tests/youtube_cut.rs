//! A stream YouTube cuts after its first megabyte. It does that to some visitors, by the app that asks: every byte past
//! the first megabyte is refused (HTTP 403), or is never sent, with the connection left open. Stash took a file whose end
//! was not refused outright, played its first minute and then waited for the rest without end (issue 93). YouTube is a
//! small server of the test's own.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use stash_core::audio::Output;
use stash_core::reach::Reach;
use stash_core::youtube::YouTube;
use stashd::serve::{Core, Options};

/// What YouTube gives of a cut file.
const MEGABYTE: usize = 1024 * 1024;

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

/// Silence, as a WAV: its first megabyte is six seconds.
fn wav(seconds: u32) -> Vec<u8> {
    let data = 44_100 * 4 * seconds;
    let mut b = Vec::with_capacity(44 + data as usize);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&44_100u32.to_le_bytes());
    b.extend_from_slice(&(44_100u32 * 4).to_le_bytes());
    b.extend_from_slice(&4u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data.to_le_bytes());
    b.resize(44 + data as usize, 0);
    b
}

/// How a file is served.
#[derive(Clone, Copy)]
enum Served {
    Whole,
    /// Past the first megabyte: 403.
    Refused,
    /// Past the first megabyte: nothing, and the connection stays open.
    Silent,
    /// The same, but its last byte is given when it is asked for.
    SilentButItsEnd,
    /// Whole, but every answer takes five seconds.
    Slow,
    /// Any part of it, a megabyte to an answer: then nothing, and the connection stays open.
    Pieces,
}

/// One thing YouTube was asked: the app that asked (for a player's answer) or the file and the range, and the visitor.
type Asked = Arc<Mutex<Vec<String>>>;

/// YouTube with one song, "Test Tone" by Stash Tester. `serves` says how the file it names to an app is served, by the
/// app and the visitor id sent with the question ("" for none); nothing: the app asks whether the listener is a bot.
fn youtube(serves: impl Fn(&str, &str) -> Option<Served> + Send + Sync + 'static) -> (String, Asked) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let asked: Asked = Arc::default();
    let (noted, here, serves) = (Arc::clone(&asked), base.clone(), Arc::new(serves));
    let tone = Arc::new(wav(15));
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (noted, here, serves, tone) =
                (Arc::clone(&noted), here.clone(), Arc::clone(&serves), Arc::clone(&tone));
            std::thread::spawn(move || answer(stream, &noted, &here, &*serves, &tone));
        }
    });
    (base, asked)
}

fn answer(
    stream: TcpStream,
    noted: &Asked,
    here: &str,
    serves: &(dyn Fn(&str, &str) -> Option<Served> + Send + Sync),
    tone: &[u8],
) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut first = String::new();
    if reader.read_line(&mut first).is_err() {
        return;
    }
    let path = first.split_whitespace().nth(1).unwrap_or("/").to_string();
    let (mut length, mut visitor, mut range) = (0usize, String::new(), String::new());
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            match name.trim().to_lowercase().as_str() {
                "content-length" => length = value.trim().parse().unwrap_or(0),
                "x-goog-visitor-id" => visitor = value.trim().to_string(),
                "range" => range = value.trim().to_string(),
                _ => {}
            }
        }
    }
    let mut body = vec![0u8; length];
    let _ = reader.read_exact(&mut body);
    let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let mut out = stream;
    let mut say = |status: u16, body: Value| {
        let body = body.to_string();
        let _ = write!(
            out,
            "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
    };
    if path.starts_with("/youtubei/v1/search") {
        let row = json!({ "musicResponsiveListItemRenderer": {
            "playlistItemData": { "videoId": "tonetonetone"[..11].to_string() },
            "flexColumns": [
                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Test Tone" }] } } },
                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [
                    { "text": "Stash Tester", "navigationEndpoint": { "browseEndpoint": { "browseId": "UCx" } } },
                    { "text": " • " }, { "text": "0:15" }
                ] } } }
            ]
        } });
        say(
            200,
            json!({
                "responseContext": { "visitorData": "FIRST" },
                "contents": { "tabbedSearchResultsRenderer": { "tabs": [{ "tabRenderer": { "content": {
                    "sectionListRenderer": { "contents": [{ "musicShelfRenderer": { "contents": [row] } }] }
                } } }] } }
            }),
        );
    } else if path.starts_with("/youtubei/v1/player") {
        let app = body["context"]["client"]["clientName"].as_str().unwrap_or_default();
        noted.lock().unwrap().push(format!("{app} as {visitor:?}"));
        let status = match serves(app, &visitor) {
            None => json!({ "status": "LOGIN_REQUIRED", "reason": "Sign in to confirm you’re not a bot" }),
            Some(_) => json!({ "status": "OK" }),
        };
        let name = match serves(app, &visitor) {
            Some(Served::Refused) => "refused",
            Some(Served::Silent) => "silent",
            Some(Served::SilentButItsEnd) => "ended",
            Some(Served::Pieces) => "pieces",
            Some(Served::Slow) => "slow",
            _ => "whole",
        };
        let mime = if app == "IOS_PRODUCER" { "audio/mp4; codecs=\"mp4a.40.2\"" } else { "audio/webm; codecs=\"opus\"" };
        say(
            200,
            json!({
                "responseContext": { "visitorData": "ANOTHER" },
                "playabilityStatus": status,
                "streamingData": { "adaptiveFormats": [{
                    "mimeType": mime, "bitrate": 130_000, "contentLength": tone.len().to_string(),
                    "approxDurationMs": "15000", "url": format!("{here}/file/{name}")
                }] }
            }),
        );
    } else if let Some(name) = path.strip_prefix("/file/") {
        noted.lock().unwrap().push(format!("{name} {range}"));
        let (from, to) = range
            .strip_prefix("bytes=")
            .and_then(|r| r.split_once('-'))
            .map(|(from, to)| (from.parse().unwrap_or(0), to.parse::<usize>().map_or(tone.len(), |to| to + 1)))
            .unwrap_or((0, tone.len()));
        let cut = !matches!(name, "whole" | "slow");
        if name == "slow" {
            std::thread::sleep(Duration::from_secs(5));
        }
        if cut && from >= MEGABYTE && name != "pieces" && !(name == "ended" && from == tone.len() - 1) {
            if name == "refused" {
                say(403, json!({}));
            } else {
                // Taken, and never answered: until the listener's side lets go.
                let _ = reader.read(&mut [0u8; 1]);
            }
            return;
        }
        let _ = write!(
            out,
            "HTTP/1.1 206 Partial Content\r\nContent-Type: audio/webm\r\nAccept-Ranges: bytes\r\nContent-Length: {}\r\nContent-Range: bytes {from}-{}/{}\r\nConnection: close\r\n\r\n",
            to - from,
            to - 1,
            tone.len()
        );
        let given = match name {
            "whole" | "slow" => to,
            "pieces" => to.min(from + MEGABYTE),
            _ if from >= MEGABYTE => to,
            _ => to.min(MEGABYTE),
        };
        if out.write_all(&tone[from..given]).is_ok() && name != "refused" && given < to {
            let _ = reader.read(&mut [0u8; 1]);
        }
    } else {
        say(404, json!({}));
    }
}

struct Client {
    agent: ureq::Agent,
    base: String,
    dir: PathBuf,
}

impl Client {
    fn get(&self, path: &str) -> Value {
        let mut response = self.agent.get(&format!("{}{path}", self.base)).call().unwrap();
        response.body_mut().read_json().unwrap_or(Value::Null)
    }

    fn post(&self, path: &str, body: Value) -> Value {
        let mut response = self.agent.post(&format!("{}{path}", self.base)).send_json(body).unwrap();
        response.body_mut().read_json().unwrap_or(Value::Null)
    }
}

/// A core on a library of its own, with "Test Tone" liked, playing it.
fn playing(name: &str, api: &str, engine: PathBuf) -> Client {
    let dir = std::env::temp_dir().join(format!("stash-cut-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let core = Core::bind(Options {
        db: dir.join("library.db"),
        ui: None,
        port: 0,
        bench_out: None,
        audio: Some(Output::Silent),
        mpv: Some(engine),
        play_counts_between_seconds: None,
    })
    .unwrap()
    .with_youtube(YouTube::at(&format!("{api}/youtubei/v1"), &format!("{api}/youtubei/v1")), Reach::Here);
    let base = format!("http://127.0.0.1:{}", core.port());
    std::thread::spawn(move || core.run());
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(30)))
        .build()
        .into();
    let client = Client { agent, base, dir };
    let file = json!({ "kind": "stash-web-library", "v": 1, "likes": [
        { "item": { "title": "Test Tone", "artist": "Stash Tester", "durationMs": 15000 }, "likedAt": 5 }
    ] });
    client
        .agent
        .post(&format!("{}/api/import", client.base))
        .header("Content-Type", "application/octet-stream")
        .send(file.to_string().as_bytes())
        .unwrap();
    client.post("/api/player/volume", json!({ "percent": 0 }));
    client.post("/api/player/play", json!({ "liked": true }));
    client
}

/// The player's state once `done` says so, looked at for at most `most` seconds.
fn until(client: &Client, what: &str, most: u64, done: impl Fn(&Value) -> bool) -> Value {
    let deadline = Instant::now() + Duration::from_secs(most);
    loop {
        let state = client.get("/api/player");
        if deadline.saturating_duration_since(Instant::now()).as_millis() % 2000 < 100 {
            eprintln!("{what}: {} at {} paused {} error {}", state["status"], state["position_ms"], state["paused"], state["error"]);
        }
        if done(&state) {
            return state;
        }
        assert!(Instant::now() < deadline, "never happened: {what}; the player says {state}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn at(state: &Value) -> i64 {
    state["position_ms"].as_i64().unwrap_or(0)
}

/// Parts of songs left in the folder of played songs.
fn parts(client: &Client) -> usize {
    std::fs::read_dir(client.dir.join("Played"))
        .map(|files| {
            files
                .flatten()
                .filter(|f| f.path().extension().is_some_and(|e| e == "part"))
                .count()
        })
        .unwrap_or(0)
}

/// Where the first megabyte ends, in milliseconds.
const THE_CUT: i64 = 5_943;

#[test]
fn a_visitor_whose_files_are_cut_is_asked_for_as_someone_new() {
    let Some(engine) = engine() else { return };
    let (api, asked) = youtube(|app, visitor| match (app, visitor) {
        ("VISIONOS", "FIRST") => Some(Served::Refused),
        ("VISIONOS", _) => Some(Served::Whole),
        _ => Some(Served::Silent),
    });
    let client = playing("new", &api, engine);
    let state = until(&client, "the song past its first megabyte", 20, |s| at(s) > THE_CUT + 1_500);
    assert_eq!((state["served_by"].as_str(), state["error"].is_null()), (Some("youtube"), true), "{state}");
    let asked = asked.lock().unwrap();
    assert_eq!(asked[0], "VISIONOS as \"FIRST\"", "{asked:?}");
    assert!(asked[1].starts_with("refused bytes="), "{asked:?}");
    assert_eq!(asked[2], "VISIONOS as \"\"", "{asked:?}");
    assert!(asked[3..].iter().all(|a| a.starts_with("whole bytes=")), "{asked:?}");
}

#[test]
fn a_file_whose_end_never_comes_is_not_taken() {
    let Some(engine) = engine() else { return };
    let (api, asked) = youtube(|app, _| match app {
        "ANDROID_VR" => None,
        "IOS_PRODUCER" => Some(Served::Silent),
        _ => Some(Served::Refused),
    });
    let client = playing("silent", &api, engine);
    let state = until(&client, "the listener told", 20, |s| !s["error"].is_null());
    assert!(
        state["error"].as_str().unwrap().contains("only the first minute of this song"),
        "{state}"
    );
    // Its first byte came at once, so its end is kept back, and not slow: the song is never read.
    let said = asked.lock().unwrap().clone();
    assert!(said.contains(&"silent bytes=0-0".to_string()), "{said:?}");
    assert!(!said.contains(&"silent bytes=0-".to_string()), "{said:?}");
    // The next song is not asked for as someone new again: a new visitor each time would change nothing.
    asked.lock().unwrap().clear();
    client.post("/api/player/play", json!({ "liked": true }));
    until(&client, "every app asked again", 20, |_| {
        asked.lock().unwrap().iter().any(|a| a.starts_with("IOS as"))
    });
    let said = asked.lock().unwrap().clone();
    let apps: Vec<&String> = said.iter().filter(|a| a.contains(" as ")).take(4).collect();
    assert_eq!(
        apps,
        [
            "VISIONOS as \"ANOTHER\"",
            "IOS_PRODUCER as \"ANOTHER\"",
            "ANDROID_VR as \"ANOTHER\"",
            "IOS as \"ANOTHER\""
        ]
    );
}

#[test]
fn a_slow_line_is_not_taken_for_a_cut_file() {
    let Some(engine) = engine() else { return };
    let (api, _) = youtube(|app, _| (app == "VISIONOS").then_some(Served::Slow));
    let client = playing("slow", &api, engine);
    until(&client, "the song playing", 30, |s| s["status"] == "playing" && at(s) > 500);
}

/// A file cut after it was believed: the song used to stand still there for hours, with its part left on the disk.
#[test]
fn a_song_ends_where_its_stream_does() {
    let Some(engine) = engine() else { return };
    let (api, _) = youtube(|app, _| (app == "VISIONOS").then_some(Served::SilentButItsEnd));
    let client = playing("ends", &api, engine);
    until(&client, "the song at its cut", 20, |s| (THE_CUT - 200..THE_CUT + 200).contains(&at(s)));
    until(&client, "the song over", 240, |s| s["status"] != "playing" && s["track"].is_null() || at(s) == 0);
    assert_eq!(parts(&client), 0);
}

#[test]
fn a_stream_that_stops_after_every_megabyte_plays_to_its_end() {
    let Some(engine) = engine() else { return };
    let (api, asked) = youtube(|app, _| (app == "VISIONOS").then_some(Served::Pieces));
    let client = playing("pieces", &api, engine);
    until(&client, "the song near its end", 60, |s| at(s) > 13_000);
    let asked = asked.lock().unwrap();
    // Where the third megabyte begins (the engine may leave out the file's first bytes, which it has read already).
    assert!(asked.iter().any(|a| a.starts_with("pieces bytes=2097")), "{asked:?}");
}
