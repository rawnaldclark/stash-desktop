//! Tuning is not available in this build: a Tuning kept from an earlier run does not act, the API says it is not
//! available, and what is kept stays kept (it comes back when Tuning does). Needs libmpv for the player parts.

use std::path::PathBuf;
use std::time::Duration;

use serde_json::{Value, json};
use stash_core::Library;
use stash_core::audio::Output;
use stashd::serve::{Core, Options};

fn engine() -> Option<PathBuf> {
    stash_core::audio::find_library().or_else(|| {
        let name = if cfg!(windows) { "libmpv-2.dll" } else { "libmpv.so.2" };
        let bundled = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../third_party/mpv")
            .join(name);
        bundled.is_file().then_some(bundled)
    })
}

#[test]
fn a_kept_tuning_does_not_act_and_the_api_refuses_a_new_one() {
    let Some(engine) = engine() else {
        eprintln!("SKIPPED: no libmpv found");
        return;
    };
    let dir = std::env::temp_dir().join(format!("stash-tuning-hidden-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let db = dir.join("library.db");
    // A 432 kept by an earlier run.
    Library::open(&db).unwrap().set_setting("tuning", "432").unwrap();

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

    let mut state = agent.get(&format!("{base}/api/player")).call().unwrap();
    let state: Value = state.body_mut().read_json().unwrap();
    // `tuning` is read from mpv's own pitch, so a stored 432 that leaked into the engine at startup would show here.
    assert_eq!(state["tuning"], 440.0);
    assert_eq!(state["tuning_available"], false);

    let mut answer = agent
        .post(&format!("{base}/api/player/tuning"))
        .send_json(json!({ "hz": 444 }))
        .unwrap();
    assert_eq!(answer.status().as_u16(), 409);
    let answer: Value = answer.body_mut().read_json().unwrap();
    assert_eq!(answer["error"]["message"], "Tuning is not available yet");

    // Speed still works.
    let mut sped = agent
        .post(&format!("{base}/api/player/speed"))
        .send_json(json!({ "speed": 1.25 }))
        .unwrap();
    assert_eq!(sped.status().as_u16(), 200);
    let sped: Value = sped.body_mut().read_json().unwrap();
    assert_eq!((sped["speed"].as_f64(), sped["tuning"].as_f64()), (Some(1.25), Some(440.0)));

    // The kept value is untouched.
    assert_eq!(
        Library::open(&db).unwrap().setting("tuning").unwrap().as_deref(),
        Some("432")
    );
    let _ = std::fs::remove_dir_all(&dir);
}
