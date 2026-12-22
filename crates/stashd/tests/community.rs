//! Community from the window's side: the share service's post routes passed on to a stand-in for it (what goes, what
//! comes back, what is refused here), the switch that turns Community off, and the key routes that share its prefix.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use stashd::serve::{Core, Options};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("stash-community-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A core on the library at `db` (no player), running on a thread of its own; `share` is where its Community goes.
/// Answers its address.
fn core(db: &Path, share: &str) -> String {
    let core = Core::bind(Options {
        db: db.to_path_buf(),
        ui: None,
        port: 0,
        bench_out: None,
        audio: None,
        mpv: None,
        play_counts_between_seconds: None,
    })
    .unwrap()
    .with_share(share);
    let base = format!("http://127.0.0.1:{}", core.port());
    std::thread::spawn(move || core.run());
    base
}

/// An answer, whatever its status.
struct Answer {
    status: u16,
    text: String,
    headers: ureq::http::HeaderMap,
}

impl Answer {
    fn json(&self) -> Value {
        serde_json::from_str(&self.text).unwrap_or(Value::Null)
    }
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).and_then(|v| v.to_str().ok())
    }
}

struct Client {
    agent: ureq::Agent,
    base: String,
}

impl Client {
    fn new(base: &str) -> Client {
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(20)))
            .build()
            .into();
        Client { agent, base: base.to_string() }
    }

    fn ask(&self, method: &str, path: &str, headers: &[(&str, &str)], body: Option<&str>) -> Answer {
        let mut asked = ureq::http::Request::builder()
            .method(method)
            .uri(format!("{}{path}", self.base));
        for (name, value) in headers {
            asked = asked.header(*name, *value);
        }
        let mut answer = match body {
            Some(body) => self.agent.run(asked.body(body.to_string()).unwrap()),
            // `Content-Length: 0`. As `()` it would go out as an empty chunked body: the core answers a write it refuses without
            // reading that, and what was left of it could spoil the next request on the same connection (a bare 400).
            None if matches!(method, "POST" | "PUT" | "PATCH") => self.agent.run(asked.body("").unwrap()),
            None => self.agent.run(asked.body(()).unwrap()),
        }
        .unwrap();
        let status = answer.status().as_u16();
        let headers = answer.headers().clone();
        let text = answer.body_mut().read_to_string().unwrap_or_default();
        Answer { status, text, headers }
    }

    fn get(&self, path: &str) -> Answer {
        self.ask("GET", path, &[], None)
    }

    /// A JSON body sent with `method`, and the window's Community key when there is one.
    fn send(&self, method: &str, path: &str, key: Option<&str>, body: &Value) -> Answer {
        let text = body.to_string();
        let mut headers = vec![("Content-Type", "application/json")];
        if let Some(key) = key {
            headers.push(("X-Stash-Community-Key", key));
        }
        self.ask(method, path, &headers, Some(&text))
    }
}

/// A request the stand-in for the share service took.
#[derive(Clone, Debug)]
struct Seen {
    method: String,
    url: String,
    headers: Vec<(String, String)>,
    body: String,
}

impl Seen {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or(Value::Null)
    }
}

/// What the stand-in answers next.
#[derive(Clone)]
struct Canned {
    status: u16,
    content_type: Option<&'static str>,
    body: String,
    retry_after: Option<&'static str>,
}

/// A stand-in for the share service: it keeps every request and answers each with what it was last told to, one at a
/// time, after `slow`.
struct Upstream {
    url: String,
    seen: Arc<Mutex<Vec<Seen>>>,
    next: Arc<Mutex<Canned>>,
    slow: Arc<Mutex<Duration>>,
}

impl Upstream {
    fn start() -> Upstream {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let url = format!("http://127.0.0.1:{}", server.server_addr().to_ip().unwrap().port());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let next = Arc::new(Mutex::new(Canned {
            status: 200,
            content_type: Some("application/json"),
            body: "{}".into(),
            retry_after: None,
        }));
        let slow = Arc::new(Mutex::new(Duration::ZERO));
        let (kept, told, waits) = (Arc::clone(&seen), Arc::clone(&next), Arc::clone(&slow));
        std::thread::spawn(move || {
            for mut request in server.incoming_requests() {
                let wait = *waits.lock().unwrap();
                std::thread::sleep(wait);
                let mut body = String::new();
                let _ = request.as_reader().read_to_string(&mut body);
                kept.lock().unwrap().push(Seen {
                    method: request.method().as_str().to_string(),
                    url: request.url().to_string(),
                    headers: request
                        .headers()
                        .iter()
                        .map(|h| (h.field.to_string(), h.value.as_str().to_string()))
                        .collect(),
                    body,
                });
                let canned = told.lock().unwrap().clone();
                let mut response =
                    tiny_http::Response::from_data(canned.body.into_bytes()).with_status_code(canned.status);
                if let Some(kind) = canned.content_type {
                    response.add_header(tiny_http::Header::from_bytes("Content-Type", kind).unwrap());
                }
                if let Some(wait) = canned.retry_after {
                    response.add_header(tiny_http::Header::from_bytes("Retry-After", wait).unwrap());
                }
                let _ = request.respond(response);
            }
        });
        Upstream { url, seen, next, slow }
    }

    /// Each answer waits `wait` from now on.
    fn be_slow(&self, wait: Duration) {
        *self.slow.lock().unwrap() = wait;
    }

    fn answer(&self, status: u16, body: Value) {
        self.answer_as(Canned {
            status,
            content_type: Some("application/json"),
            body: if body.is_null() { String::new() } else { body.to_string() },
            retry_after: None,
        });
    }

    fn answer_as(&self, canned: Canned) {
        *self.next.lock().unwrap() = canned;
    }

    fn count(&self) -> usize {
        self.seen.lock().unwrap().len()
    }

    fn last(&self) -> Seen {
        self.seen.lock().unwrap().last().cloned().expect("the share service was asked")
    }
}


const KEY: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA_";
const ID: &str = "abcd1234";

fn keyed(key: &str) -> [(&str, &str); 1] {
    [("X-Stash-Community-Key", key)]
}

fn track() -> Value {
    json!({ "t": "Song", "a": "Artist", "al": "Album", "d": 200, "isrc": "USRC17607839", "yt": "dQw4w9WgXcQ" })
}

#[test]
fn community_routes_go_to_the_share_service_with_the_windows_key_and_nothing_else() {
    let dir = scratch("proxy");
    let share = Upstream::start();
    let client = Client::new(&core(&dir.join("library.db"), &share.url));

    // The status is answered here.
    let status = client.get("/api/community/status");
    assert_eq!(
        (status.status, status.json()),
        (200, json!({ "on": true, "enabled": true, "offline": false }))
    );
    assert_eq!(share.count(), 0, "the status is answered here");
    assert_eq!(client.ask("POST", "/api/community/status", &[], None).status, 405);

    // The feed and a post are read without a key; the window's own headers stay here.
    let feed = r#"{"posts":[{"id":"abcd1234","extra":"kept as it is"}]}"#;
    share.answer_as(Canned { status: 200, content_type: Some("application/json"), body: feed.into(), retry_after: None });
    let answer = client.ask(
        "GET",
        "/api/community/feed",
        &[("Cookie", "session=private"), ("X-Other", "1"), ("Authorization", "Bearer private")],
        None,
    );
    assert_eq!((answer.status, answer.text.as_str()), (200, feed));
    assert_eq!(answer.header("content-type"), Some("application/json"));
    let asked = share.last();
    assert_eq!((asked.method.as_str(), asked.url.as_str()), ("GET", "/v1/community/feed?limit=100"));
    for private in ["Cookie", "X-Other", "Authorization", "X-Stash-Community-Key"] {
        assert_eq!(asked.header(private), None, "{private} went to the share service");
    }
    assert_eq!(asked.header("Accept"), Some("application/json"));
    assert!(asked.header("User-Agent").is_some_and(|ua| ua.starts_with("Stash-desktop/")), "{asked:?}");
    // With a key, it goes on (HEAD is a GET upstream).
    client.ask("HEAD", "/api/community/feed", &keyed(KEY), None);
    let asked = share.last();
    assert_eq!((asked.method.as_str(), asked.header("X-Stash-Community-Key")), ("GET", Some(KEY)));
    client.get(&format!("/api/community/posts/{ID}"));
    let asked = share.last();
    assert_eq!((asked.method.as_str(), asked.url.as_str()), ("GET", "/v1/community/posts/abcd1234"));
    assert_eq!(asked.header("X-Stash-Community-Key"), None);
    client.ask("GET", &format!("/api/community/posts/{ID}"), &keyed(KEY), None);
    assert_eq!(share.last().header("X-Stash-Community-Key"), Some(KEY));

    // Yours, and your limits, need a key: refused here without one, or with one that isn't one.
    let before = share.count();
    for path in ["/api/community/mine", "/api/community/me"] {
        let none = client.get(path);
        assert_eq!((none.status, none.json()), (401, json!({ "error": "bad_key" })), "{path}");
        let bad = client.ask("GET", path, &keyed("short"), None);
        assert_eq!((bad.status, bad.json()), (401, json!({ "error": "bad_key" })), "{path}");
    }
    let bad = client.ask("GET", "/api/community/feed", &keyed("not+a+key"), None);
    assert_eq!(bad.status, 401, "a key that isn't one is refused even where none is needed");
    assert_eq!(share.count(), before, "nothing went to the share service");
    share.answer(200, json!({ "postsLeftToday": 3, "spotsFree": 20, "blocked": false }));
    let me = client.ask("GET", "/api/community/me", &keyed(KEY), None);
    assert_eq!((me.status, me.json()), (200, json!({ "postsLeftToday": 3, "spotsFree": 20, "blocked": false })));
    assert_eq!((share.last().url.as_str(), share.last().header("X-Stash-Community-Key")), ("/v1/community/me", Some(KEY)));
    client.ask("GET", "/api/community/mine", &keyed(KEY), None);
    assert_eq!(share.last().url, "/v1/community/mine");

    // An id that isn't one is no route; a method the route doesn't take; a query the window may not add.
    let before = share.count();
    for wrong in [
        "/api/community/posts/abc",
        "/api/community/posts/abcd-123",
        "/api/community/posts/abcd1234/other",
        "/api/community/posts/abcd1234/vote/x",
        "/api/community/nothing",
        "/api/community/",
    ] {
        let answer = client.get(wrong);
        assert_eq!((answer.status, answer.json()), (404, json!({ "error": "not_found" })), "{wrong}");
    }
    let answer = client.ask("DELETE", "/api/community/feed", &keyed(KEY), None);
    assert_eq!((answer.status, answer.header("allow")), (405, Some("GET, HEAD")));
    let answer = client.ask("PATCH", &format!("/api/community/posts/{ID}"), &keyed(KEY), None);
    assert_eq!((answer.status, answer.header("allow")), (405, Some("GET, HEAD, DELETE")));
    assert_eq!(client.ask("GET", &format!("/api/community/posts/{ID}/vote"), &keyed(KEY), None).status, 405);
    assert_eq!(client.get("/api/community/feed?limit=500").status, 400);
    assert_eq!(client.get("/api/community/feed?sort=new").status, 400);
    assert_eq!(client.ask("GET", &format!("/api/community/posts/{ID}?x=1"), &keyed(KEY), None).status, 400);
    assert_eq!(share.count(), before);
    // The window's own `k` for this core is fine, and is not passed on.
    client.get("/api/community/feed?k=the-windows-key");
    assert_eq!(share.last().url, "/v1/community/feed?limit=100");

    // A post goes as `{ kind, name, title, body }` and nothing else; the service's 201 comes back as it is.
    share.answer(201, json!({ "id": ID }));
    let sent = json!({
        "kind": "mix", "name": "Maya", "title": "Night drive", "extra": "x", "key": KEY,
        "body": { "covers": ["https://i.scdn.co/image/a"], "tracks": [track()], "track": track(), "more": 1 },
    });
    let made = client.send("POST", "/api/community/posts", Some(KEY), &sent);
    assert_eq!((made.status, made.json()), (201, json!({ "id": ID })));
    let asked = share.last();
    assert_eq!((asked.method.as_str(), asked.url.as_str()), ("POST", "/v1/community/posts"));
    assert_eq!(asked.header("Content-Type"), Some("application/json"));
    assert_eq!(asked.header("X-Stash-Community-Key"), Some(KEY));
    assert_eq!(
        asked.json(),
        json!({
            "kind": "mix", "name": "Maya", "title": "Night drive",
            "body": { "covers": ["https://i.scdn.co/image/a"], "tracks": [track()] },
        })
    );
    // A song keeps its track only; a playlist without covers sends none.
    client.send(
        "POST",
        "/api/community/posts",
        Some(KEY),
        &json!({ "kind": "song", "name": "Maya", "title": "x", "body": { "track": track(), "tracks": [track()] } }),
    );
    assert_eq!(
        share.last().json(),
        json!({ "kind": "song", "name": "Maya", "title": "x", "body": { "track": track() } })
    );
    client.send(
        "POST",
        "/api/community/posts",
        Some(KEY),
        &json!({ "kind": "playlist", "name": "Maya", "title": "t", "body": { "tracks": [track()] } }),
    );
    assert_eq!(
        share.last().json(),
        json!({ "kind": "playlist", "name": "Maya", "title": "t", "body": { "tracks": [track()] } })
    );

    // A post that is not one, a write without a key, a body that is not JSON, or too big: refused here.
    let before = share.count();
    let good = json!({ "kind": "playlist", "name": "n", "title": "t", "body": { "tracks": [track()] } });
    let no_key = client.send("POST", "/api/community/posts", None, &good);
    assert_eq!((no_key.status, no_key.json()), (401, json!({ "error": "bad_key" })));
    for bad in [
        json!(["not", "a", "post"]),
        json!({ "kind": "album", "name": "n", "title": "t", "body": { "tracks": [] } }),
        json!({ "kind": "playlist", "name": 7, "title": "t", "body": { "tracks": [] } }),
        json!({ "kind": "playlist", "name": "n", "title": 7, "body": { "tracks": [] } }),
        json!({ "kind": "playlist", "name": "n", "title": "t", "body": { "track": track() } }),
        json!({ "kind": "playlist", "name": "n", "title": "t", "body": { "covers": "c", "tracks": [] } }),
        json!({ "kind": "song", "name": "n", "title": "t", "body": { "tracks": [track()] } }),
        json!({ "kind": "song", "name": "n", "title": "t" }),
    ] {
        let answer = client.send("POST", "/api/community/posts", Some(KEY), &bad);
        assert_eq!((answer.status, answer.json()), (400, json!({ "error": "bad_request" })), "{bad}");
    }
    let answer = client.ask(
        "POST",
        "/api/community/posts",
        &[("Content-Type", "text/plain"), ("X-Stash-Community-Key", KEY)],
        Some("{}"),
    );
    assert_eq!(answer.status, 415);
    let answer = client.ask("POST", "/api/community/posts", &keyed(KEY), Some("{}"));
    assert_eq!(answer.status, 415, "no content type");
    let answer = client.ask(
        "POST",
        "/api/community/posts",
        &[("Content-Type", "application/json"), ("X-Stash-Community-Key", KEY)],
        Some("{not json"),
    );
    assert_eq!(answer.status, 400);
    // 256 KiB is the most; a post just under it goes.
    let big = json!({ "kind": "playlist", "name": "n", "title": "t", "body": { "tracks": [{ "t": "x".repeat(262_144) }] } });
    let answer = client.send("POST", "/api/community/posts", Some(KEY), &big);
    assert_eq!((answer.status, answer.json()), (413, json!({ "error": "too_large" })));
    assert_eq!(share.count(), before, "nothing refused here went to the share service");
    let near = json!({ "kind": "playlist", "name": "n", "title": "t", "body": { "tracks": [{ "t": "x".repeat(260_000) }] } });
    assert!(near.to_string().len() < 262_144);
    assert_eq!(client.send("POST", "/api/community/posts", Some(KEY), &near).status, 201);

    // Refusals pass through as the service said them: the status, and the body.
    for (status, code) in [(403, "blocked"), (429, "daily_limit"), (429, "live_limit"), (413, "too_large")] {
        share.answer(status, json!({ "error": code }));
        let answer = client.send("POST", "/api/community/posts", Some(KEY), &good);
        assert_eq!((answer.status, answer.json()), (status, json!({ "error": code })));
    }
    share.answer_as(Canned {
        status: 429,
        content_type: Some("application/json"),
        body: json!({ "error": "rate_limited" }).to_string(),
        retry_after: Some("30"),
    });
    let slow = client.get("/api/community/feed");
    assert_eq!((slow.status, slow.json(), slow.header("retry-after")), (429, json!({ "error": "rate_limited" }), Some("30")));

    // A vote is rebuilt from its one known field, and checked here first.
    share.answer(200, json!({ "up": 1, "down": 0, "myVote": 1 }));
    let vote = client.send("PUT", &format!("/api/community/posts/{ID}/vote"), Some(KEY), &json!({ "value": -1, "more": "x" }));
    assert_eq!((vote.status, vote.json()), (200, json!({ "up": 1, "down": 0, "myVote": 1 })));
    let asked = share.last();
    assert_eq!((asked.method.as_str(), asked.url.as_str()), ("PUT", "/v1/community/posts/abcd1234/vote"));
    assert_eq!(asked.json(), json!({ "value": -1 }));
    let before = share.count();
    for body in [json!({ "value": 2 }), json!({ "value": 1.5 }), json!({ "value": "1" }), json!({}), json!([1])] {
        let answer = client.send("PUT", &format!("/api/community/posts/{ID}/vote"), Some(KEY), &body);
        assert_eq!((answer.status, answer.json()), (400, json!({ "error": "bad_request" })), "{body}");
    }
    let no_key = client.send("PUT", &format!("/api/community/posts/{ID}/vote"), None, &json!({ "value": 1 }));
    assert_eq!(no_key.status, 401);
    assert_eq!(share.count(), before);

    // A heard mark goes with no body, whatever the window sent; a take-down is a DELETE.
    share.answer(204, Value::Null);
    let heard = client.send("PUT", &format!("/api/community/posts/{ID}/heard"), Some(KEY), &json!({ "junk": 1 }));
    assert_eq!((heard.status, heard.text.as_str()), (204, ""));
    let asked = share.last();
    assert_eq!((asked.method.as_str(), asked.url.as_str(), asked.body.as_str()), ("PUT", "/v1/community/posts/abcd1234/heard", ""));
    assert_eq!(client.ask("PUT", &format!("/api/community/posts/{ID}/heard"), &[], None).status, 401);
    let gone = client.ask("DELETE", &format!("/api/community/posts/{ID}"), &keyed(KEY), None);
    assert_eq!((gone.status, gone.text.as_str()), (204, ""));
    let asked = share.last();
    assert_eq!((asked.method.as_str(), asked.url.as_str(), asked.body.as_str()), ("DELETE", "/v1/community/posts/abcd1234", ""));
    let before = share.count();
    assert_eq!(client.ask("DELETE", &format!("/api/community/posts/{ID}"), &[], None).status, 401);
    assert_eq!(share.count(), before);

    // An answer that isn't JSON, or is a redirect, is not passed on.
    share.answer_as(Canned { status: 200, content_type: Some("text/html"), body: "<html>".into(), retry_after: None });
    let answer = client.get("/api/community/feed");
    assert_eq!((answer.status, answer.json()), (502, json!({ "error": "bad_answer" })));
    share.answer_as(Canned { status: 302, content_type: Some("application/json"), body: "{}".into(), retry_after: None });
    assert_eq!(client.get("/api/community/feed").json(), json!({ "error": "bad_answer" }));

    // The window may ask first for its key header and the methods Community uses.
    let own = client.base.clone();
    let asked_first = client.ask(
        "OPTIONS",
        &format!("/api/community/posts/{ID}/vote"),
        &[("Origin", own.as_str()), ("Access-Control-Request-Method", "PUT")],
        None,
    );
    assert_eq!(asked_first.status, 204);
    assert!(asked_first.header("access-control-allow-headers").is_some_and(|h| h.contains("X-Stash-Community-Key")));
    assert!(asked_first.header("access-control-allow-methods").is_some_and(|m| m.contains("PUT") && m.contains("DELETE")));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_key_routes_still_work_beside_communitys() {
    let dir = scratch("key");
    let share = Upstream::start();
    let client = Client::new(&core(&dir.join("library.db"), &share.url));
    assert_eq!(client.get("/api/community").json(), json!({ "key": null }));
    let joined = client.send("POST", "/api/community/join", None, &json!({}));
    assert_eq!(joined.status, 200);
    let key = joined.json()["key"].as_str().unwrap().to_string();
    assert_eq!(key.len(), 43);
    assert_eq!(client.get("/api/community").json(), json!({ "key": key }));
    assert_eq!(client.get("/api/community/join").status, 405);
    assert_eq!(client.send("DELETE", "/api/community", None, &json!({})).status, 405);
    assert_eq!(share.count(), 0, "the key is made here: nothing went to the share service");
    // Also with Community switched off, and with the share service off.
    client.send("POST", "/api/settings/community", None, &json!({ "on": false }));
    assert_eq!(client.get("/api/community").json(), json!({ "key": key }));
    let off = Client::new(&core(&dir.join("other.db"), "off"));
    assert_eq!(off.send("POST", "/api/community/join", None, &json!({})).status, 200);
    assert_eq!(off.get("/api/community").status, 200);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_switch_off_or_no_share_service_or_offline_say_so_and_ask_nothing() {
    let dir = scratch("off");
    let share = Upstream::start();
    let db = dir.join("library.db");
    let client = Client::new(&core(&db, &share.url));

    // On unless the setting is "0"; it survives a round trip, and the next time Stash opens.
    assert_eq!(client.get("/api/settings/community").json(), json!({ "on": true }));
    let set = client.send("POST", "/api/settings/community", None, &json!({ "on": false }));
    assert_eq!((set.status, set.json()), (200, json!({ "on": false })));
    assert_eq!(client.get("/api/settings/community").json(), json!({ "on": false }));
    assert_eq!(
        client.get("/api/community/status").json(),
        json!({ "on": false, "enabled": false, "offline": false })
    );
    let before = share.count();
    let off = json!({ "error": "off" });
    for (method, path, body) in [
        ("GET", "/api/community/feed".to_string(), None),
        ("GET", "/api/community/mine".to_string(), None),
        ("GET", "/api/community/me".to_string(), None),
        ("GET", format!("/api/community/posts/{ID}"), None),
        ("POST", "/api/community/posts".to_string(), Some(json!({}))),
        ("PUT", format!("/api/community/posts/{ID}/vote"), Some(json!({ "value": 1 }))),
        ("PUT", format!("/api/community/posts/{ID}/heard"), None),
        ("DELETE", format!("/api/community/posts/{ID}"), None),
    ] {
        let answer = match &body {
            Some(body) => client.send(method, &path, Some(KEY), body),
            None => client.ask(method, &path, &keyed(KEY), None),
        };
        assert_eq!((answer.status, answer.json()), (503, off.clone()), "{method} {path}");
    }
    assert_eq!(share.count(), before, "nothing went to the share service while it was off");
    // Sessions are not Community: its switch leaves them alone.
    assert_eq!(client.get("/api/sessions/live").status, 200);
    // The next time Stash opens, it is still off; switched on, the routes pass again.
    let again = Client::new(&core(&db, &share.url));
    assert_eq!(again.get("/api/settings/community").json(), json!({ "on": false }));
    again.send("POST", "/api/settings/community", None, &json!({ "on": true }));
    assert_eq!(again.get("/api/settings/community").json(), json!({ "on": true }));
    assert_eq!(again.get("/api/community/feed").status, 200);
    // A body without `on` is on (as the lyrics switch is).
    again.send("POST", "/api/settings/community", None, &json!({}));
    assert_eq!(again.get("/api/settings/community").json(), json!({ "on": true }));

    // Offline, Community asks nothing of the network.
    let before = share.count();
    assert_eq!(again.send("POST", "/api/offline", None, &json!({ "offline": true })).status, 200);
    assert_eq!(
        again.get("/api/community/status").json(),
        json!({ "on": false, "enabled": true, "offline": true })
    );
    let answer = again.get("/api/community/feed");
    assert_eq!((answer.status, answer.json()), (503, json!({ "error": "offline" })));
    assert_eq!(share.count(), before);
    // But the key is still this computer's own to read, and the setting to change.
    assert_eq!(again.get("/api/community").status, 200);
    assert_eq!(again.get("/api/settings/community").status, 200);

    // No share service on this computer: off, with the switch on.
    let none = Client::new(&core(&dir.join("none.db"), "off"));
    assert_eq!(none.get("/api/community/status").json(), json!({ "on": false, "enabled": true, "offline": false }));
    let answer = none.get("/api/community/feed");
    assert_eq!((answer.status, answer.json()), (503, off));

    // A share service that isn't there: 502 unreachable.
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://127.0.0.1:{}", closed.local_addr().unwrap().port());
    drop(closed);
    let away = Client::new(&core(&dir.join("away.db"), &address));
    let answer = away.get("/api/community/feed");
    assert_eq!((answer.status, answer.json()), (502, json!({ "error": "unreachable" })));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_share_service_that_hangs_holds_only_a_few_calls_and_sessions_are_not_among_them() {
    let dir = scratch("busy");
    let share = Upstream::start();
    share.answer(200, json!({ "posts": [] }));
    share.be_slow(Duration::from_millis(500));
    let client = Client::new(&core(&dir.join("library.db"), &share.url));

    // Six at once: four are passed on, the others are told to come back.
    let asks: Vec<_> = (0..6u64)
        .map(|i| {
            let base = client.base.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(30 * i));
                let answer = Client::new(&base).get("/api/community/feed");
                (answer.status, answer.json(), answer.header("Retry-After").map(str::to_string))
            })
        })
        .collect();
    // While four are held, a Sessions call is not told "busy": it has its own count.
    std::thread::sleep(Duration::from_millis(250));
    let sessions = client.get("/api/sessions/live");
    assert_eq!(sessions.status, 200, "{}", sessions.text);
    let answers: Vec<_> = asks.into_iter().map(|a| a.join().unwrap()).collect();
    let busy = json!({ "error": "busy" });
    let told_to_wait = answers
        .iter()
        .filter(|a| a.0 == 503 && a.1 == busy && a.2.as_deref() == Some("1"))
        .count();
    let passed = answers.iter().filter(|a| a.0 == 200).count();
    assert_eq!((passed, told_to_wait), (4, 2), "{answers:?}");

    // Once they are answered, there is room again.
    share.be_slow(Duration::ZERO);
    assert_eq!(client.get("/api/community/feed").status, 200);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn songs_to_post_are_read_from_the_library_and_nothing_is_asked_of_the_share_service() {
    let dir = scratch("songs");
    let db = dir.join("library.db");
    let ids = {
        let mut library = stash_core::Library::open(&db).unwrap();
        let song = |title: &str| stash_core::import::Song { title: title.into(), artist: "Someone".into(), ..Default::default() };
        let ids = library.adopt_songs(&[song("Alpha"), song("Other")]).unwrap();
        library.set_art_if_none(ids[0], "https://i.scdn.co/image/a").unwrap();
        ids
    };
    let share = Upstream::start();
    let client = Client::new(&core(&db, &share.url));
    let answer = client.send("POST", "/api/community/songs", None, &json!({ "ids": [ids[1], ids[0], 999] }));
    assert_eq!(
        (answer.status, answer.json()),
        (
            200,
            json!({ "songs": [
                { "id": ids[1], "t": "Other", "a": "Someone" },
                { "id": ids[0], "t": "Alpha", "a": "Someone", "art": "https://i.scdn.co/image/a" },
            ] })
        )
    );
    for bad in [json!({}), json!({ "ids": "1" }), json!({ "ids": ["1"] }), json!({ "ids": vec![1; 501] })] {
        assert_eq!(client.send("POST", "/api/community/songs", None, &bad).status, 400);
    }
    assert_eq!(client.get("/api/community/songs").status, 405);
    assert_eq!(share.count(), 0);
}
