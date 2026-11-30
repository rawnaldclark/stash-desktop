//! One call to the sync service, behind a trait (stash-player `docs/sync-v1.md` §3.5 "Server answers every device must
//! handle", §4 "Clocks"), so what calls it (the link, the account, the mirror) is tested without a network: [`Transport`] sends
//! one request and hands back the answer whatever its status; [`SyncClient`] sorts answers into what the caller acts on and
//! keeps the server-time samples the clock offset is made of.
//!
//! - A 2xx: `(status, body)`.
//! - [`Refused`]: any other status, with the service's `error.code` (`revoked`, `epoch`, `devices_changed`, `rotation_due`,
//!   `taken`, `wait`, …), its body (which carries `epoch`, `devices`, `account`, `retryAfter`) and `Retry-After`.
//! - [`Unreached`]: no answer at all.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use serde_json::Value;

use super::mirror::clock::{ClockSample, OFFSET_SAMPLES, clock_offset};

/// One request: the path is the service's after `/v1` (`/spaces/{sid}`). `space`: the space a member names for an account
/// route (`X-Stash-Space`, sync-v1 §11.3).
#[derive(Debug, Clone, Copy)]
pub struct SyncRequest<'a> {
    pub method: &'a str,
    pub path: &'a str,
    /// `Stash-Device <id>:<token>`.
    pub auth: Option<&'a str>,
    pub space: Option<&'a str>,
    /// The config's `serverAt` read (`If-Match`).
    pub if_match: Option<&'a str>,
    pub body: Option<&'a Value>,
}

impl<'a> SyncRequest<'a> {
    pub fn new(method: &'a str, path: &'a str) -> Self {
        SyncRequest { method, path, auth: None, space: None, if_match: None, body: None }
    }
    pub fn auth(mut self, auth: &'a str) -> Self {
        self.auth = Some(auth);
        self
    }
    pub fn auth_opt(mut self, auth: Option<&'a str>) -> Self {
        self.auth = auth;
        self
    }
    pub fn in_space(mut self, space: &'a str) -> Self {
        self.space = Some(space);
        self
    }
    pub fn if_match(mut self, at: &'a str) -> Self {
        self.if_match = Some(at);
        self
    }
    pub fn body(mut self, body: &'a Value) -> Self {
        self.body = Some(body);
        self
    }
}

/// What came back, whatever its status.
#[derive(Debug, Clone)]
pub struct SyncAnswer {
    pub status: u16,
    /// The JSON body, or null.
    pub body: Value,
    /// `Retry-After` in seconds, when the answer has one.
    pub retry_after: Option<u64>,
    /// `X-Stash-Server-Time` (ms), when the answer has one.
    pub server_time: Option<i64>,
}

/// No answer: the service wasn't reached, or the connection dropped before the answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unreached(pub String);

impl std::fmt::Display for Unreached {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "the sync service wasn't reached: {}", self.0)
    }
}
impl std::error::Error for Unreached {}

/// Sends one request to the sync service.
pub trait Transport: Send + Sync {
    fn send(&self, request: &SyncRequest<'_>) -> Result<SyncAnswer, Unreached>;
}

/// A refusal from the sync service: its status, `error.code`, `error.message`, the body, and how long it asks to wait.
#[derive(Debug, Clone)]
pub struct Refused {
    pub status: u16,
    pub code: String,
    pub message: String,
    pub body: Value,
    /// Seconds: the body's `retryAfter` (a `429 wait`), else `Retry-After`.
    pub retry_after: Option<u64>,
}

impl Refused {
    /// An answer to the request (a 4xx): nothing was done. A 5xx may have been done, as a lost answer may.
    pub fn is_answer(&self) -> bool {
        (400..500).contains(&self.status)
    }
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}: {}", self.status, self.code, self.message)
    }
}
impl std::error::Error for Refused {}

#[derive(Debug, Clone)]
pub enum SyncError {
    Refused(Refused),
    Unreached(Unreached),
}

impl std::fmt::Display for SyncError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SyncError::Refused(r) => r.fmt(f),
            SyncError::Unreached(u) => u.fmt(f),
        }
    }
}
impl std::error::Error for SyncError {}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// The calls to the sync service over one [`Transport`], with the newest clock samples.
pub struct SyncClient {
    transport: Arc<dyn Transport>,
    samples: Mutex<VecDeque<ClockSample>>,
    clock: fn() -> i64,
}

impl SyncClient {
    pub fn new(transport: Arc<dyn Transport>) -> SyncClient {
        SyncClient::with_clock(transport, now_ms)
    }

    /// With this computer's clock read by `clock` (ms): the tests' entry.
    pub fn with_clock(transport: Arc<dyn Transport>, clock: fn() -> i64) -> SyncClient {
        SyncClient { transport, samples: Mutex::new(VecDeque::new()), clock }
    }

    /// One call: `(status, body)` for a 2xx, else [`SyncError::Refused`]; no answer is [`SyncError::Unreached`].
    pub fn call(&self, request: &SyncRequest<'_>) -> Result<(u16, Value), SyncError> {
        let sent = (self.clock)();
        let answer = self.transport.send(request).map_err(SyncError::Unreached)?;
        let received = (self.clock)();
        if let Some(server_time) = answer.server_time.filter(|t| *t > 0) {
            let mut samples = self.samples.lock().unwrap();
            samples.push_back(ClockSample { sent, received, server_time });
            while samples.len() > OFFSET_SAMPLES {
                samples.pop_front();
            }
        }
        if (200..300).contains(&answer.status) {
            return Ok((answer.status, answer.body));
        }
        let error = &answer.body["error"];
        let retry_after = answer.body["retryAfter"].as_u64().filter(|s| *s > 0).or(answer.retry_after);
        Err(SyncError::Refused(Refused {
            status: answer.status,
            code: error["code"].as_str().unwrap_or("unavailable").to_string(),
            message: error["message"].as_str().unwrap_or("").to_string(),
            body: answer.body,
            retry_after,
        }))
    }

    /// The newest clock samples, newest last.
    pub fn samples(&self) -> Vec<ClockSample> {
        self.samples.lock().unwrap().iter().copied().collect()
    }

    /// Server time minus this computer's (ms): `wall = local + offset`.
    pub fn offset(&self) -> i64 {
        clock_offset(&self.samples())
    }

    /// The server's time now, as well as this computer can tell.
    pub fn server_now(&self) -> i64 {
        (self.clock)() + self.offset()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::{AtomicI64, Ordering};

    static CLOCK: AtomicI64 = AtomicI64::new(1_000);

    fn clock() -> i64 {
        CLOCK.fetch_add(100, Ordering::SeqCst)
    }

    struct Canned(Mutex<Vec<Result<SyncAnswer, Unreached>>>, Mutex<Vec<String>>);

    impl Transport for Canned {
        fn send(&self, request: &SyncRequest<'_>) -> Result<SyncAnswer, Unreached> {
            self.1.lock().unwrap().push(format!("{} {} {:?}", request.method, request.path, request.space));
            self.0.lock().unwrap().remove(0)
        }
    }

    fn answer(status: u16, body: Value, retry_after: Option<u64>, server_time: Option<i64>) -> Result<SyncAnswer, Unreached> {
        Ok(SyncAnswer { status, body, retry_after, server_time })
    }

    #[test]
    fn answers_are_sorted_and_the_server_s_time_is_sampled() {
        let canned = Arc::new(Canned(
            Mutex::new(vec![
                answer(200, json!({ "ok": true }), None, Some(500_000)),
                answer(429, json!({ "error": { "code": "wait", "message": "wait" }, "retryAfter": 120 }), Some(60), Some(500_400)),
                answer(429, json!({ "error": { "code": "rate_limited" } }), Some(30), None),
                answer(503, Value::Null, None, None),
                Err(Unreached("refused".into())),
            ]),
            Mutex::new(Vec::new()),
        ));
        let client = SyncClient::with_clock(canned.clone(), clock);
        let req = SyncRequest::new("GET", "/account").auth("Stash-Device d_x:t").in_space("s_x");
        assert_eq!(client.call(&req).unwrap(), (200, json!({ "ok": true })));
        match client.call(&req) {
            Err(SyncError::Refused(r)) => {
                assert_eq!((r.status, r.code.as_str(), r.retry_after, r.is_answer()), (429, "wait", Some(120), true));
            }
            other => panic!("{other:?}"),
        }
        match client.call(&req) {
            Err(SyncError::Refused(r)) => assert_eq!((r.code.as_str(), r.retry_after), ("rate_limited", Some(30))),
            other => panic!("{other:?}"),
        }
        match client.call(&req) {
            Err(SyncError::Refused(r)) => assert_eq!((r.status, r.code.as_str(), r.is_answer()), (503, "unavailable", false)),
            other => panic!("{other:?}"),
        }
        assert!(matches!(client.call(&req), Err(SyncError::Unreached(_))));
        // Two answers named the server's time: two samples, and the offset is their lower median.
        let samples = client.samples();
        assert_eq!(samples.iter().map(|s| s.server_time).collect::<Vec<_>>(), vec![500_000, 500_400]);
        assert!(samples.iter().all(|s| s.received > s.sent));
        assert_eq!(client.offset(), clock_offset(&samples));
        assert_eq!(canned.1.lock().unwrap()[0], "GET /account Some(\"s_x\")");
    }

    #[test]
    fn only_the_newest_five_samples_are_kept() {
        let answers = (0..7).map(|i| answer(200, Value::Null, None, Some(10_000 + i))).collect();
        let client = SyncClient::with_clock(Arc::new(Canned(Mutex::new(answers), Mutex::new(Vec::new()))), clock);
        for _ in 0..7 {
            client.call(&SyncRequest::new("GET", "/x")).unwrap();
        }
        let samples = client.samples();
        assert_eq!(samples.len(), 5);
        assert_eq!(samples[0].server_time, 10_002);
    }
}
