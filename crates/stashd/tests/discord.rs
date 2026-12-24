//! The Discord status of a running core on a Mac and on Linux, told to a stand-in for Discord: a song that plays is shown, and
//! read another way when the listener asks for that while it plays, and "My own music files", chosen while it plays, takes it
//! off and keeps it off, whatever the switch says. A program of its own, with one test: where Discord is looked for is read from
//! the environment. On Windows Discord's pipe has one name for the whole computer, so a stand-in could meet the real one; the
//! rule itself is tested in `src/discord.rs`. Needs libmpv.

#![cfg(unix)]

use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use stash_core::Library;
use stash_core::audio::Output;
use stash_core::scan::scan_folder;
use stashd::serve::{Core, Options};

fn engine() -> Option<PathBuf> {
    if let Some(path) = stash_core::audio::find_library() {
        return Some(path);
    }
    let name = if cfg!(target_os = "macos") { "libmpv.2.dylib" } else { "libmpv.so.2" };
    let bundled = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../third_party/mpv").join(name);
    bundled.is_file().then_some(bundled)
}

/// A WAV of `seconds` of silence, 16-bit stereo at 44.1 kHz.
fn silence(path: &Path, seconds: u32) {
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
    std::fs::write(path, b).unwrap();
}

/// The song's title and the card's top line, as the profile shows them.
type Shown = Arc<Mutex<Option<(String, String)>>>;

/// Discord, as far as Stash speaks to it: it takes every song, and a program that hangs up is taken off the profile.
fn discord(folder: &Path) -> Shown {
    let listener = UnixListener::bind(folder.join("discord-ipc-0")).unwrap();
    let shown = Shown::default();
    let profile = Arc::clone(&shown);
    std::thread::spawn(move || {
        for mut stash in listener.incoming().flatten() {
            while let Some((op, said)) = told(&mut stash) {
                let answer = if op == 0 {
                    json!({ "cmd": "DISPATCH", "evt": "READY" })
                } else {
                    let line = |name: &str| said["args"]["activity"][name].as_str().map(str::to_string);
                    *profile.lock().unwrap() = line("details").zip(line("name"));
                    json!({ "cmd": "SET_ACTIVITY", "evt": null, "nonce": said["nonce"] })
                };
                let answer = answer.to_string().into_bytes();
                let head = [1u32.to_le_bytes(), (answer.len() as u32).to_le_bytes()].concat();
                let _ = stash.write_all(&[head, answer].concat());
            }
            *profile.lock().unwrap() = None;
        }
    });
    shown
}

/// The next message: what it is, and its JSON. None once Stash hung up.
fn told(stash: &mut UnixStream) -> Option<(u32, Value)> {
    let mut head = [0u8; 8];
    stash.read_exact(&mut head).ok()?;
    let [op, len] = [0, 4].map(|at| u32::from_le_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]));
    let mut body = vec![0u8; len as usize];
    stash.read_exact(&mut body).ok()?;
    Some((op, serde_json::from_slice(&body).ok()?))
}

#[test]
fn my_own_music_files_takes_the_song_off_the_profile_and_keeps_it_off() {
    let Some(engine) = engine() else {
        eprintln!("SKIPPED: no libmpv found");
        return;
    };
    let dir = std::env::temp_dir().join(format!("stash-discord-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let music = dir.join("music");
    std::fs::create_dir_all(&music).unwrap();
    // SAFETY: the only test of this program, before anything else reads the environment.
    unsafe {
        std::env::set_var("XDG_RUNTIME_DIR", &dir);
        std::env::set_var("STASH_NO_PHONE", "1");
        std::env::set_var("STASH_SEAL_STORE", "file");
    }
    let shown = discord(&dir);
    silence(&music.join("Santeria.wav"), 120);
    let db = dir.join("library.db");
    let id = {
        let mut library = Library::open(&db).unwrap();
        library.set_setting("discord.status", "1").unwrap();
        scan_folder(&mut library, &music, |_| {}).unwrap();
        library.track_ids_at(0, 10).unwrap()[0]
    };
    let options = Options {
        db,
        ui: None,
        port: 0,
        bench_out: None,
        audio: Some(Output::Silent),
        mpv: Some(engine),
        play_counts_between_seconds: None,
    };
    let core = Core::bind(options).unwrap().with_discord("123456789012345678".into());
    let base = format!("http://127.0.0.1:{}", core.port());
    let stop = core.stopper();
    std::thread::spawn(move || core.run());
    let agent: ureq::Agent =
        ureq::Agent::config_builder().http_status_as_error(false).timeout_global(Some(Duration::from_secs(10))).build().into();
    let get = |path: &str| -> Value { agent.get(&format!("{base}{path}")).call().unwrap().body_mut().read_json().unwrap() };
    let post = |path: &str, body: Value| -> Value {
        agent.post(&format!("{base}{path}")).send_json(body).unwrap().body_mut().read_json().unwrap()
    };
    let wait_for = |lines: Option<(&str, &str)>, when: &str| {
        let lines = lines.map(|(title, top)| (title.to_string(), top.to_string()));
        let until = Instant::now() + Duration::from_secs(30);
        while *shown.lock().unwrap() != lines {
            assert!(Instant::now() < until, "{when}: the profile shows {:?}, not {lines:?}", shown.lock().unwrap());
            std::thread::sleep(Duration::from_millis(50));
        }
    };

    post("/api/player/play", json!({ "ids": [id] }));
    wait_for(Some(("Santeria", "Santeria")), "a song plays");
    // The same song, read another way at once.
    post("/api/settings/discord/words", json!({ "shows": "title", "title": "my records" }));
    wait_for(Some(("Santeria", "my records")), "a title of the listener's own");
    post("/api/offline", json!({ "mode": "local" }));
    wait_for(None, "my own music files");
    // The song plays on, and stays off the profile. The switch isn't touched.
    std::thread::sleep(Duration::from_secs(6));
    assert_eq!(get("/api/player")["status"], "playing");
    assert_eq!(*shown.lock().unwrap(), None);
    assert_eq!(get("/api/settings/discord")["on"], true);
    post("/api/offline", json!({ "mode": "everything" }));
    wait_for(Some(("Santeria", "my records")), "streaming again");
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let _ = std::fs::remove_dir_all(&dir);
}
