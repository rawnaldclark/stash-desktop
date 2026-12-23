//! Test-only: a stand-in for the sync service (MP3APK `infra/sync-worker`; modelled on stash-player
//! `src/lib/sync/fake-sync-server.ts`), in memory, with the real crypto on the devices' side. Enough of the server's rules to
//! drive this computer's link through every answer of sync-v1 §3.5: the space routes (devices, labels, keys, rotation, the
//! config slot) and the live socket ([`live`]). The Worker's own tests cover the server.
//!
//! The core calls it in-process, as its [`Transport`]; [`Standin::serve_http`] also puts it behind a real HTTP port, so the
//! core's own HTTP client is driven too. Answers can be queued (`queued`) and lost on the way back (`lost`: the request lands,
//! the caller hears nothing).

#![allow(dead_code)]

pub mod accounts;
pub mod harness;
pub mod live;
pub mod peer;

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, MutexGuard};

use serde_json::{Map, Value, json};
use stash_core::link::crypto::{token_hash, unb64};
use stash_core::link::transport::{SyncAnswer, SyncRequest, Transport, Unreached};

pub use peer::Peer;

/// Envelopes kept per device and the account (the Worker's `KEY_ENVELOPES_KEPT`).
pub const KEY_ENVELOPES_KEPT: i64 = 32;

#[derive(Clone, Debug)]
pub struct Dev {
    pub id: String,
    pub kind: String,
    pub token_hash: String,
    pub public: String,
    pub label_ct: Value,
    pub added_at: i64,
    pub last_seen_at: i64,
}

/// What a space says of its account (sync-v1 §11.4).
#[derive(Clone, Debug)]
pub struct SpaceAccount {
    pub name: String,
    pub key_epoch: i64,
    pub pw_changed_at: i64,
}

#[derive(Clone, Debug, Default)]
pub struct SpaceS {
    pub epoch: i64,
    pub rotation_due: bool,
    pub compact_due: bool,
    /// In the order they were added.
    pub devices: Vec<Dev>,
    /// `(device id or "acct", epoch)` → the envelope.
    pub envelopes: HashMap<(String, i64), Value>,
    /// The config slot: its envelope and `serverAt`.
    pub config: Option<(Value, i64)>,
    pub account: Option<SpaceAccount>,
    /// Old-key data on the server (a log not compacted yet): a rotation without a snapshot then sets `compactDue`.
    pub old_data: bool,
    /// The mirror log (the Worker's `space.js`): seq numbers never go back; compaction deletes rows up to the snapshot's `uptoSeq`.
    pub log: Vec<LogRow>,
    pub head: i64,
    pub snapshot: Option<Snap>,
    /// Playlist covers (sync-v1 §12): cover id → its envelope. The Worker's limits: 300 covers.
    pub covers: BTreeMap<String, Value>,
    /// A snapshot being uploaded in parts.
    pub staged: Option<Snap>,
}

#[derive(Clone, Debug)]
pub struct LogRow {
    pub seq: i64,
    pub device: String,
    pub epoch: i64,
    pub server_at: i64,
    pub env: Value,
}

#[derive(Clone, Debug)]
pub struct Snap {
    pub upto_seq: i64,
    pub epoch: i64,
    pub count: usize,
    /// Part number to envelope.
    pub parts: BTreeMap<usize, Value>,
}

impl SpaceS {
    pub fn device(&self, id: &str) -> Option<&Dev> {
        self.devices.iter().find(|d| d.id == id)
    }
    pub fn ids(&self) -> Vec<String> {
        self.devices.iter().map(|d| d.id.clone()).collect()
    }
}

/// A request the stand-in took.
#[derive(Clone, Debug)]
pub struct Call {
    pub method: String,
    pub path: String,
    pub auth: Option<String>,
    pub space: Option<String>,
    pub body: Value,
}

/// An answer given before the routes are asked: the next request whose method and path match.
#[derive(Clone, Debug)]
pub struct Queued {
    pub method: String,
    /// The path, or its start when it ends with `*`.
    pub path: String,
    pub status: u16,
    pub code: String,
    pub extra: Value,
    pub retry_after: Option<u64>,
}

pub fn matches(pattern: &str, path: &str) -> bool {
    match pattern.strip_suffix('*') {
        Some(prefix) => path.starts_with(prefix),
        None => pattern == path,
    }
}

/// What a route did besides answering: the live sockets hear it.
pub enum Effect {
    Epoch(String, i64),
    Members(String),
    /// The log grew (space, the device that added, the new head): the other sockets hear `changed`.
    Changed(String, String, i64),
}

pub struct World {
    pub time: i64,
    /// Every request moves the clock this much.
    pub tick: i64,
    pub spaces: HashMap<String, SpaceS>,
    pub calls: Vec<Call>,
    pub queued: Vec<Queued>,
    /// `(method, path pattern)`: the next matching request lands, and its answer is lost.
    pub lost: Vec<(String, String)>,
    /// `(method, path pattern, ms)`: matching requests are answered this late (the request lands first).
    pub slow: Vec<(String, String, u64)>,
    /// The account routes (step 5's): their state.
    pub accounts: accounts::Accounts,
    /// Log entries per page (`GET .../log/after`; the Worker's is 200) and batches before `409 compact` (its is 2,000).
    pub log_page: usize,
    pub log_limit: i64,
    /// As the Worker deployed before it checked (`space.js` `setLabel`): `PUT …/devices/me/label` takes a label of any epoch.
    /// Off by default: the stand-in answers one of another epoch `409 epoch`, as the Worker does once it refuses a stale label;
    /// only the tests of a computer against the older Worker turn it on.
    pub label_any_epoch: bool,
}

impl Default for World {
    fn default() -> World {
        World {
            time: 1_760_000_000_000,
            tick: 1,
            spaces: HashMap::new(),
            calls: Vec::new(),
            queued: Vec::new(),
            lost: Vec::new(),
            slow: Vec::new(),
            accounts: accounts::Accounts::default(),
            log_page: 200,
            log_limit: 2000,
            label_any_epoch: false,
        }
    }
}

pub struct Answer {
    pub status: u16,
    pub body: Value,
    pub retry_after: Option<u64>,
}

fn ok(body: Value) -> Answer {
    Answer { status: 200, body, retry_after: None }
}

fn none(status: u16) -> Answer {
    Answer { status, body: Value::Null, retry_after: None }
}

pub fn fail(status: u16, code: &str, extra: Value) -> Answer {
    let mut body = json!({ "error": { "code": code, "message": code } });
    if let Value::Object(more) = extra {
        for (k, v) in more {
            body[k] = v;
        }
    }
    Answer { status, body, retry_after: None }
}

/// `Stash-Device <id>:<token>` → the id and the token's hash.
pub fn presented(auth: Option<&str>) -> Option<(String, String)> {
    let rest = auth?.strip_prefix("Stash-Device ")?;
    let (id, token) = rest.split_once(':')?;
    Some((id.to_string(), token_hash(&unb64(token).ok()?)))
}

#[derive(Default)]
pub struct Standin {
    world: Mutex<World>,
    pub live: live::Live,
}

impl Standin {
    pub fn new() -> Arc<Standin> {
        Arc::new(Standin::default())
    }

    pub fn world(&self) -> MutexGuard<'_, World> {
        self.world.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A copy of a space as the stand-in holds it.
    pub fn space(&self, sid: &str) -> SpaceS {
        self.world().spaces.get(sid).cloned().expect("a space")
    }

    /// The calls taken so far with this method and path pattern.
    pub fn calls(&self, method: &str, pattern: &str) -> Vec<Call> {
        self.world().calls.iter().filter(|c| c.method == method && matches(pattern, &c.path)).cloned().collect()
    }

    pub fn queue(&self, method: &str, path: &str, status: u16, code: &str, extra: Value) {
        self.world().queued.push(Queued {
            method: method.into(),
            path: path.into(),
            status,
            code: code.into(),
            extra,
            retry_after: None,
        });
    }

    pub fn lose(&self, method: &str, path: &str) {
        self.world().lost.push((method.into(), path.into()));
    }

    /// The calls taken so far whose path starts so, in order: `METHOD path`.
    pub fn log(&self) -> Vec<String> {
        self.world().calls.iter().map(|c| format!("{} {}", c.method, c.path)).collect()
    }

    /// One request, as the Worker would answer it (with the server's time), and whether its answer is lost.
    pub fn answer(&self, req: &SyncRequest<'_>) -> (SyncAnswer, bool) {
        let (answer, effects, lost, time, slow) = {
            let mut w = self.world();
            w.time += w.tick;
            let time = w.time;
            w.calls.push(Call {
                method: req.method.into(),
                path: req.path.into(),
                auth: req.auth.map(str::to_string),
                space: req.space.map(str::to_string),
                body: req.body.cloned().unwrap_or(Value::Null),
            });
            let lost = match w.lost.iter().position(|(m, p)| m == req.method && matches(p, req.path)) {
                Some(i) => {
                    w.lost.remove(i);
                    true
                }
                None => false,
            };
            let (answer, effects) = match w.queued.iter().position(|q| q.method == req.method && matches(&q.path, req.path)) {
                Some(i) => {
                    let q = w.queued.remove(i);
                    let mut a = fail(q.status, &q.code, q.extra);
                    a.retry_after = q.retry_after;
                    (a, Vec::new())
                }
                None => route(&mut w, req, time),
            };
            let slow = w.slow.iter().find(|(m, p, _)| m == req.method && matches(p, req.path)).map(|(_, _, ms)| *ms);
            (answer, effects, lost, time, slow)
        };
        if let Some(ms) = slow {
            std::thread::sleep(std::time::Duration::from_millis(ms));
        }
        for effect in effects {
            match effect {
                Effect::Epoch(sid, epoch) => self.live.epoch_changed(&sid, epoch),
                Effect::Changed(sid, from, seq) => self.live.changed(&sid, &from, seq),
                Effect::Members(sid) => {
                    let members = self.world().spaces.get(&sid).map(|s| s.ids()).unwrap_or_default();
                    self.live.sweep_members(&sid, &members);
                }
            }
        }
        (SyncAnswer { status: answer.status, body: answer.body, retry_after: answer.retry_after, server_time: Some(time) }, lost)
    }

    /// The stand-in behind a real HTTP port: its base address (`http://127.0.0.1:<port>`).
    pub fn serve_http(self: &Arc<Self>) -> String {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let base = format!("http://127.0.0.1:{}", server.server_addr().to_ip().unwrap().port());
        let me = Arc::clone(self);
        std::thread::spawn(move || {
            for mut request in server.incoming_requests() {
                let header = |name: &'static str| {
                    request.headers().iter().find(|h| h.field.equiv(name)).map(|h| h.value.as_str().to_string())
                };
                let (auth, space, if_match) = (header("Authorization"), header("X-Stash-Space"), header("If-Match"));
                let mut text = String::new();
                let _ = std::io::Read::read_to_string(request.as_reader(), &mut text);
                let body: Option<Value> = serde_json::from_str(&text).ok();
                let method = request.method().as_str().to_string();
                let url = request.url().to_string();
                let path = url.strip_prefix("/v1").unwrap_or(&url).to_string();
                let req = SyncRequest {
                    method: &method,
                    path: &path,
                    auth: auth.as_deref(),
                    space: space.as_deref(),
                    if_match: if_match.as_deref(),
                    body: body.as_ref(),
                };
                let (answer, lost) = me.answer(&req);
                if lost {
                    // The request landed; the answer never comes.
                    drop(request);
                    continue;
                }
                let bytes = if answer.body.is_null() { Vec::new() } else { answer.body.to_string().into_bytes() };
                let mut response = tiny_http::Response::from_data(bytes)
                    .with_status_code(answer.status)
                    .with_header(tiny_http::Header::from_bytes("Content-Type", "application/json").unwrap())
                    .with_header(
                        tiny_http::Header::from_bytes("X-Stash-Server-Time", answer.server_time.unwrap_or(0).to_string()).unwrap(),
                    );
                if let Some(s) = answer.retry_after {
                    response = response.with_header(tiny_http::Header::from_bytes("Retry-After", s.to_string()).unwrap());
                }
                let _ = request.respond(response);
            }
        });
        base
    }
}

impl Transport for Standin {
    fn send(&self, request: &SyncRequest<'_>) -> Result<SyncAnswer, Unreached> {
        let (answer, lost) = self.answer(request);
        if lost { Err(Unreached("the answer was lost".into())) } else { Ok(answer) }
    }
}

/// A transport that hands every call to the stand-in (so a test keeps its `Arc<Standin>` and gives the core this).
pub struct Via(pub Arc<Standin>);

impl Transport for Via {
    fn send(&self, request: &SyncRequest<'_>) -> Result<SyncAnswer, Unreached> {
        self.0.send(request)
    }
}

// ------------------------------------------------------------------------------------------------ the routes

fn devices_of(sp: &SpaceS) -> Vec<Value> {
    sp.devices
        .iter()
        .map(|d| {
            json!({ "id": d.id, "type": d.kind, "pub": d.public, "labelCt": d.label_ct, "addedAt": d.added_at, "lastSeenAt": d.last_seen_at })
        })
        .collect()
}

fn route(w: &mut World, req: &SyncRequest<'_>, t: i64) -> (Answer, Vec<Effect>) {
    if let Some(answered) = accounts::route(w, req, t) {
        return answered;
    }
    let body = req.body.cloned().unwrap_or(Value::Null);
    let Some(rest) = req.path.strip_prefix("/spaces/") else {
        return (fail(404, "not_found", json!({})), Vec::new());
    };
    let (sid, rest) = match rest.split_once('/') {
        Some((sid, rest)) => (sid.to_string(), format!("/{rest}")),
        None => (rest.to_string(), String::new()),
    };
    let caller = presented(req.auth);
    let (log_page, log_limit, label_any_epoch) = (w.log_page, w.log_limit, w.label_any_epoch);
    let Some(sp) = w.spaces.get_mut(&sid) else { return (fail(401, "revoked", json!({})), Vec::new()) };
    let Some(me) = caller.and_then(|(id, hash)| sp.device(&id).filter(|d| d.token_hash == hash).map(|d| d.id.clone())) else {
        return (fail(401, "revoked", json!({})), Vec::new());
    };
    let m = req.method;
    let sealed_write_due = sp.rotation_due;
    match (m, rest.as_str()) {
        ("GET", "") => {
            let mut info = json!({
                "spaceId": sid,
                "me": me,
                "epoch": sp.epoch,
                "rotationDue": sp.rotation_due,
                "compactDue": sp.compact_due,
                "head": sp.head,
                "snapshot": sp.snapshot.as_ref().map(|s| json!({ "uptoSeq": s.upto_seq, "parts": s.count, "epoch": s.epoch })),
                "devices": devices_of(sp),
                "serverTime": t,
            });
            if let Some(a) = &sp.account {
                info["account"] = json!({ "name": a.name, "keyEpoch": a.key_epoch, "pwChangedAt": a.pw_changed_at });
            }
            (ok(info), Vec::new())
        }
        ("PUT", "/devices/me/label") => {
            if sealed_write_due {
                return (fail(409, "rotation_due", json!({})), Vec::new());
            }
            let label = body["labelCt"].clone();
            if !label_any_epoch && label["e"].as_i64() != Some(sp.epoch) {
                return (fail(409, "epoch", json!({ "epoch": sp.epoch })), Vec::new());
            }
            sp.devices.iter_mut().find(|d| d.id == me).expect("the caller").label_ct = label;
            (none(204), Vec::new())
        }
        ("DELETE", r) if r.starts_with("/devices/") => {
            let target = &r["/devices/".len()..];
            let id = if target == "me" { me.clone() } else { target.to_string() };
            if sp.device(&id).is_none() {
                return (fail(404, "not_found", json!({})), Vec::new());
            }
            sp.devices.retain(|d| d.id != id);
            sp.envelopes.retain(|(d, _), _| *d != id);
            if sp.devices.is_empty() && sp.account.is_none() {
                w.spaces.remove(&sid);
            } else {
                sp.rotation_due = true;
            }
            (none(204), vec![Effect::Members(sid)])
        }
        ("GET", r) if r.starts_with("/key/") => {
            let epoch: i64 = r["/key/".len()..].parse().unwrap_or(-1);
            match sp.envelopes.get(&(me.clone(), epoch)) {
                Some(env) => (ok(json!({ "epoch": epoch, "ct": env })), Vec::new()),
                None => (fail(404, "no_key", json!({})), Vec::new()),
            }
        }
        ("GET", "/slots/config") => match &sp.config {
            Some((env, at)) => (ok(json!({ "device": me, "serverAt": at, "env": env })), Vec::new()),
            None => (none(204), Vec::new()),
        },
        ("PUT", "/slots/config") => {
            if sealed_write_due {
                return (fail(409, "rotation_due", json!({})), Vec::new());
            }
            if body["env"]["e"].as_i64() != Some(sp.epoch) {
                return (fail(409, "epoch", json!({ "epoch": sp.epoch })), Vec::new());
            }
            let want = req.if_match.unwrap_or("0").trim_matches('"').to_string();
            if sp.config.as_ref().map(|(_, at)| *at).unwrap_or(0).to_string() != want {
                return (fail(412, "changed", json!({})), Vec::new());
            }
            if !config_fits(&body["env"]) {
                return (fail(400, "bad_request", json!({ "why": "Not an envelope" })), Vec::new());
            }
            let at = t.max(sp.config.as_ref().map(|(_, at)| at + 1).unwrap_or(0));
            sp.config = Some((body["env"].clone(), at));
            (ok(json!({ "serverAt": at })), Vec::new())
        }
        ("POST", "/rotate") => rotate(sp, &sid, &me, &body, t),
        ("GET", r) if r.starts_with("/log/after/") => {
            let Ok(after) = r["/log/after/".len()..].parse::<i64>() else { return (fail(400, "bad_request", json!({})), Vec::new()) };
            if after < sp.snapshot.as_ref().map(|s| s.upto_seq).unwrap_or(0) {
                return (fail(409, "snapshot", json!({})), Vec::new());
            }
            let rows: Vec<&LogRow> = sp.log.iter().filter(|r| r.seq > after).collect();
            let page: Vec<Value> = rows
                .iter()
                .take(log_page)
                .map(|r| json!({ "seq": r.seq, "device": r.device, "serverAt": r.server_at, "env": r.env }))
                .collect();
            let more = rows.len() > page.len();
            (ok(json!({ "entries": page, "head": sp.head, "more": more })), Vec::new())
        }
        ("POST", "/log") => {
            if sealed_write_due {
                return (fail(409, "rotation_due", json!({})), Vec::new());
            }
            if body["env"]["e"].as_i64() != Some(sp.epoch) {
                return (fail(409, "epoch", json!({ "epoch": sp.epoch })), Vec::new());
            }
            if sp.compact_due || sp.head - sp.snapshot.as_ref().map(|s| s.upto_seq).unwrap_or(0) >= log_limit {
                return (fail(409, "compact", json!({})), Vec::new());
            }
            let seq = sp.head + 1;
            sp.head = seq;
            sp.log.push(LogRow { seq, device: me.clone(), epoch: sp.epoch, server_at: t, env: body["env"].clone() });
            let changed = Effect::Changed(sid.to_string(), me.clone(), seq);
            (Answer { status: 201, body: json!({ "seq": seq, "serverAt": t }), retry_after: None }, vec![changed])
        }
        ("PUT", r) if r.starts_with("/snapshot/") => {
            let nums: Vec<i64> = r["/snapshot/".len()..].split('/').filter_map(|x| x.parse().ok()).collect();
            let [upto, part, count] = nums[..] else { return (fail(400, "bad_request", json!({})), Vec::new()) };
            if sealed_write_due {
                return (fail(409, "rotation_due", json!({})), Vec::new());
            }
            if body["env"]["e"].as_i64() != Some(sp.epoch) {
                return (fail(409, "epoch", json!({ "epoch": sp.epoch })), Vec::new());
            }
            if upto > sp.head {
                return (fail(400, "bad_request", json!({})), Vec::new());
            }
            if upto < sp.snapshot.as_ref().map(|s| s.upto_seq).unwrap_or(0) || (sp.compact_due && upto != sp.head) {
                return (fail(409, "stale", json!({})), Vec::new());
            }
            let (part, count) = (part as usize, count as usize);
            let fresh = sp.staged.as_ref().is_none_or(|s| s.upto_seq != upto || s.count != count || s.epoch != sp.epoch);
            if fresh {
                sp.staged = Some(Snap { upto_seq: upto, epoch: sp.epoch, count, parts: BTreeMap::new() });
            }
            let staged = sp.staged.as_mut().expect("staged");
            staged.parts.insert(part, body["env"].clone());
            if staged.parts.len() < count {
                return (ok(json!({ "complete": false })), Vec::new());
            }
            sp.snapshot = sp.staged.take();
            sp.log.retain(|r| r.seq > upto);
            sp.compact_due = false;
            sp.old_data = false;
            (ok(json!({ "complete": true })), Vec::new())
        }
        ("GET", "/covers") => {
            let list: Vec<Value> = sp.covers.iter().map(|(cid, env)| json!({ "cid": cid, "size": env.to_string().len(), "uploadedAt": t })).collect();
            let bytes: usize = sp.covers.values().map(|e| e.to_string().len()).sum();
            (ok(json!({ "covers": list, "count": sp.covers.len(), "bytes": bytes, "serverTime": t })), Vec::new())
        }
        ("PUT", r) if r.starts_with("/covers/") => {
            let cid = r["/covers/".len()..].to_string();
            let env = body["env"].clone();
            if env["e"].as_i64() != Some(0) || !env["p"].is_null() || !is_box(&env, 0, false) {
                return (fail(400, "bad_request", json!({})), Vec::new());
            }
            match sp.covers.get(&cid) {
                Some(have) if *have == env => (ok(json!({ "cid": cid, "size": env.to_string().len(), "uploadedAt": t })), Vec::new()),
                Some(_) => (fail(409, "exists", json!({})), Vec::new()),
                None if sp.covers.len() >= 300 => (fail(413, "covers_full", json!({})), Vec::new()),
                None => {
                    let size = env.to_string().len();
                    sp.covers.insert(cid.clone(), env);
                    (Answer { status: 201, body: json!({ "cid": cid, "size": size, "uploadedAt": t }), retry_after: None }, Vec::new())
                }
            }
        }
        ("GET", r) if r.starts_with("/covers/") => match sp.covers.get(&r["/covers/".len()..]) {
            Some(env) => (ok(json!({ "cid": &r["/covers/".len()..], "uploadedAt": t, "env": env })), Vec::new()),
            None => (fail(404, "not_found", json!({})), Vec::new()),
        },
        ("DELETE", r) if r.starts_with("/covers/") => {
            sp.covers.remove(&r["/covers/".len()..]);
            (none(204), Vec::new())
        }
        ("GET", r) if r.starts_with("/snapshot/") => {
            let part: usize = r["/snapshot/".len()..].parse().unwrap_or(usize::MAX);
            match sp.snapshot.as_ref().and_then(|s| s.parts.get(&part).map(|env| (s, env))) {
                Some((s, env)) => (
                    ok(json!({ "uptoSeq": s.upto_seq, "part": part, "count": s.count, "epoch": s.epoch, "env": env })),
                    Vec::new(),
                ),
                None => (fail(404, "not_found", json!({})), Vec::new()),
            }
        }
        _ => (fail(404, "not_found", json!({})), Vec::new()),
    }
}

fn is_box(b: &Value, epoch: i64, with_pub: bool) -> bool {
    b["e"].as_i64() == Some(epoch) && b["n"].is_string() && b["c"].is_string() && (!with_pub || b["p"].is_string())
}

/// `POST /spaces/{sid}/rotate`, as the Worker's `rotate`.
fn rotate(sp: &mut SpaceS, sid: &str, me: &str, body: &Value, t: i64) -> (Answer, Vec<Effect>) {
    let Some(epoch) = body["epoch"].as_i64() else { return (fail(400, "bad_request", json!({})), Vec::new()) };
    if epoch != sp.epoch + 1 {
        return (fail(409, "epoch", json!({ "epoch": sp.epoch })), Vec::new());
    }
    let ids = sp.ids();
    let Some(env) = body["envelopes"].as_object() else { return (fail(400, "bad_request", json!({})), Vec::new()) };
    let for_account = sp.account.is_some() && env.contains_key("acct");
    let got: Vec<&String> = env.keys().filter(|k| !(for_account && k.as_str() == "acct")).collect();
    if got.len() != ids.len() || !ids.iter().all(|id| env.contains_key(id)) {
        let devices: Vec<Value> = sp.devices.iter().map(|d| json!({ "id": d.id, "type": d.kind, "pub": d.public })).collect();
        let mut extra = json!({ "epoch": sp.epoch, "devices": devices });
        if let Some(a) = &sp.account {
            extra["account"] = json!({ "keyEpoch": a.key_epoch });
        }
        return (fail(409, "devices_changed", extra), Vec::new());
    }
    if let Some(a) = &sp.account
        && (!for_account || body["accountEpoch"].as_i64() != Some(a.key_epoch))
    {
        return (fail(409, "account_envelope", json!({ "epoch": sp.epoch, "account": { "keyEpoch": a.key_epoch } })), Vec::new());
    }
    if env.values().any(|b| !is_box(b, epoch, true)) {
        return (fail(400, "bad_request", json!({})), Vec::new());
    }
    let labels = body["labels"].as_object().cloned().unwrap_or_default();
    if labels.iter().any(|(id, b)| !ids.contains(id) || b["n"].as_str().is_none()) {
        return (fail(400, "bad_request", json!({})), Vec::new());
    }
    let config = body.get("config").filter(|c| !c.is_null());
    if let Some(c) = config
        && (!is_box(c, epoch, false) || !config_fits(c))
    {
        return (fail(400, "bad_request", json!({})), Vec::new());
    }
    if config.is_none() && sp.config.is_some() {
        return (fail(400, "bad_request", json!({ "why": "The config must be re-encrypted with the new key" })), Vec::new());
    }
    sp.epoch = epoch;
    sp.rotation_due = false;
    // The old-key log and snapshot stay until a snapshot under the new key lands (inline here, or uploaded: compactDue).
    let old_data = sp.old_data || !sp.log.is_empty() || sp.snapshot.is_some();
    match body.get("snapshot").filter(|s| !s.is_null()) {
        Some(snap) => {
            let upto = snap["uptoSeq"].as_i64().unwrap_or(0);
            let parts: BTreeMap<usize, Value> = snap["parts"].as_array().cloned().unwrap_or_default().into_iter().enumerate().collect();
            sp.snapshot = Some(Snap { upto_seq: upto, epoch, count: parts.len(), parts });
            sp.log.retain(|r| r.seq > upto);
            sp.compact_due = false;
        }
        None => sp.compact_due = old_data,
    }
    for (id, b) in env {
        sp.envelopes.insert((id.clone(), epoch), b.clone());
    }
    sp.envelopes.retain(|(_, e), _| *e > epoch - KEY_ENVELOPES_KEPT);
    for (id, b) in &labels {
        if let Some(d) = sp.devices.iter_mut().find(|d| &d.id == id) {
            d.label_ct = b.clone();
        }
    }
    if let Some(c) = config {
        let at = t.max(sp.config.as_ref().map(|(_, at)| at + 1).unwrap_or(0));
        sp.config = Some((c.clone(), at));
    }
    let _ = me;
    (ok(json!({ "epoch": epoch })), vec![Effect::Epoch(sid.to_string(), epoch)])
}

/// The sealed settings are no longer than the service takes (its `validate.js`: `configChars`, 64 KiB).
fn config_fits(env: &Value) -> bool {
    env["c"].as_str().is_some_and(|c| c.len() <= 64 * 1024)
}

/// A space as a test seeds it: these devices (labels sealed under `k` of `epoch`), envelopes none yet.
pub fn seed_space(standin: &Standin, sid: &str, epoch: i64, k: &[u8], members: &[&Peer]) {
    let mut w = standin.world();
    let t = w.time;
    let devices = members.iter().enumerate().map(|(i, p)| p.dev(sid, epoch, k, t + i as i64)).collect();
    w.spaces.insert(sid.to_string(), SpaceS { epoch, devices, ..SpaceS::default() });
}

/// The JSON a map of labels becomes (for a test that builds a body by hand).
pub fn object(pairs: BTreeMap<String, Value>) -> Value {
    Value::Object(pairs.into_iter().collect::<Map<String, Value>>())
}
