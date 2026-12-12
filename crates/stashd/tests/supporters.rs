//! Home's ticker tape: the supporters list from the tip jar (a stand-in here), cleaned and kept, refused offline.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use serde_json::{Value, json};
use stashd::serve::{Core, Options};

/// A stand-in tip jar answering `status` and `body` to every ask, counting them.
fn tip_jar(status: u16, body: &'static str) -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://127.0.0.1:{}/", listener.local_addr().unwrap().port());
    let count = Arc::new(AtomicUsize::new(0));
    let seen = count.clone();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut buf = [0u8; 2048];
            let _ = stream.read(&mut buf);
            seen.fetch_add(1, Ordering::SeqCst);
            let reply = format!(
                "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(reply.as_bytes());
        }
    });
    (url, count)
}

fn start(name: &str, supporters: &str) -> String {
    let dir: PathBuf = std::env::temp_dir().join(format!("stash-supporters-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let core = Core::bind(Options {
        db: dir.join("lib.db"),
        ui: None,
        port: 0,
        bench_out: None,
        audio: None,
        mpv: None,
        play_counts_between_seconds: None,
    })
    .unwrap()
    .with_supporters(supporters);
    let base = format!("http://127.0.0.1:{}", core.port());
    std::thread::spawn(move || core.run());
    base
}

fn send(method: &str, url: String, body: Option<&str>) -> (u16, Value) {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(20)))
        .build()
        .into();
    let asked = ureq::http::Request::builder().method(method).uri(url).header("Content-Type", "application/json");
    let mut answer = match body {
        Some(b) => agent.run(asked.body(b.to_string()).unwrap()),
        None => agent.run(asked.body(()).unwrap()),
    }
    .unwrap();
    let status = answer.status().as_u16();
    (status, serde_json::from_str(&answer.body_mut().read_to_string().unwrap_or_default()).unwrap_or(Value::Null))
}

#[test]
fn the_supporters_route_answers_the_cleaned_list_and_keeps_it() {
    let (jar, count) = tip_jar(200, r#"{"supporters":[{"name":" Robin ","amountUsd":5,"message":"hi"},{"name":"","amountUsd":1}]}"#);
    let base = start("list", &jar);
    for _ in 0..2 {
        let (status, body) = send("GET", format!("{base}/api/supporters"), None);
        assert_eq!(status, 200);
        assert_eq!(body, json!({ "supporters": [{ "name": "Robin", "amountUsd": 5, "message": "hi" }] }));
    }
    assert_eq!(count.load(Ordering::SeqCst), 1, "kept in memory");
}

#[test]
fn a_tip_jar_that_fails_is_a_502_and_one_that_is_off_a_503() {
    let (jar, _) = tip_jar(500, "{}");
    let (status, body) = send("GET", format!("{}/api/supporters", start("fail", &jar)), None);
    assert_eq!(status, 502);
    assert!(body["error"]["message"].is_string());
    let (status, _) = send("GET", format!("{}/api/supporters", start("off", "off")), None);
    assert_eq!(status, 503);
}

#[test]
fn offline_nothing_is_asked() {
    let (jar, count) = tip_jar(200, r#"{"supporters":[]}"#);
    let base = start("offline", &jar);
    assert_eq!(send("POST", format!("{base}/api/offline"), Some(r#"{"mode":"local"}"#)).0, 200);
    assert_eq!(send("GET", format!("{base}/api/supporters"), None).0, 409);
    assert_eq!(count.load(Ordering::SeqCst), 0);
}

#[test]
fn the_support_page_is_only_ever_the_one_page() {
    let base = start("open", "off");
    // No shell here (a page served to a browser): the page is given the address, and no address can be asked for.
    let (status, body) = send("POST", format!("{base}/api/support/open"), Some(r#"{"url":"https://evil.example/"}"#));
    assert_eq!((status, body), (200, json!({ "url": "https://ko-fi.com/rawnald" })));
}

#[test]
fn announcements_and_the_cadence_pass_through_cleaned_and_are_left_out_when_not_sent() {
    let (jar, _) = tip_jar(
        200,
        r#"{"supporters":[],"every":4,"announcements":[{"id":"a","text":" Hello ","until":"2026-12-31","apps":["desktop"]},{"id":"b","text":""},{"id":"c","text":"Bad","from":"soon"}]}"#,
    );
    let (status, body) = send("GET", format!("{}/api/supporters", start("announce", &jar)), None);
    assert_eq!(status, 200);
    assert_eq!(body, json!({ "supporters": [], "every": 4, "announcements": [{ "id": "a", "text": "Hello", "until": "2026-12-31", "apps": ["desktop"] }] }));

    let (jar, _) = tip_jar(200, r#"{"supporters":[]}"#);
    let (_, body) = send("GET", format!("{}/api/supporters", start("announce-absent", &jar)), None);
    assert_eq!(body, json!({ "supporters": [] }), "an older tip jar: no fields, so the window keeps its own lines");

    let (jar, _) = tip_jar(200, r#"{"supporters":[],"announcements":[]}"#);
    let (_, body) = send("GET", format!("{}/api/supporters", start("announce-empty", &jar)), None);
    assert_eq!(body, json!({ "supporters": [], "announcements": [] }));
}
