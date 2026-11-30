//! The stand-in's account routes (sync-v1 §11; MP3APK `infra/sync-worker` `src/account.js` and the account part of
//! `src/index.js`; modelled on the web's `fake-sync-server.ts`): start, login, sign-up (a new space, or the caller's), the
//! account's view, a new password, a recovery code, the listening choice, sign out everywhere, delete, and the join with a
//! sign-in's ticket. Hashes and sealed keys only, as the server keeps them. Also: the guessing limit (five wrong tries, then a
//! wait that doubles from a minute), a half-done reset (`half_reset`), and an older server's answers (`older_answers`).

use std::collections::HashMap;

use serde_json::{Value, json};
use stash_core::link::crypto::{b64u, sha256, token_hash, unb64};
use stash_core::link::transport::SyncRequest;

use super::{Answer, Dev, Effect, SpaceAccount, SpaceS, World, fail, presented};

const DAY: i64 = 86_400_000;
const RESERVED: [&str; 15] =
    ["stash", "admin", "support", "official", "staff", "help", "moderator", "mod", "root", "system", "security", "null", "undefined", "me", "you"];

#[derive(Clone, Debug)]
pub struct Ticket {
    pub h: String,
    pub device: Value,
    pub exp: i64,
    pub used: bool,
    pub key_epoch: i64,
}

/// An account as the service keeps it: hashes, sealed keys, no secrets.
#[derive(Clone, Debug)]
pub struct Acct {
    pub name: String,
    pub kdf: Value,
    pub auth_hash: String,
    pub rec_hash: Option<String>,
    pub vault_pw: Value,
    pub vault_rc: Option<Value>,
    pub public: String,
    pub key_epoch: i64,
    pub space_id: String,
    pub record: Option<Value>,
    pub created_at: i64,
    pub last_seen_at: i64,
    pub pw_changed_at: i64,
    pub tickets: Vec<Ticket>,
}

pub struct Accounts {
    pub by_name: HashMap<String, Acct>,
    /// Names held after a deletion, until then.
    pub held: HashMap<String, i64>,
    /// Wrong tries per name: `(count, until)`.
    pub guesses: HashMap<String, (u32, i64)>,
    /// What `start` answers for a name with no account (the Worker's default: 64 MiB, 3 passes).
    pub kdf_default: (u32, u32, u32),
    pub account_browsers: usize,
    pub account_phones: usize,
    /// An older Worker: `login` says no `keyEpoch` and no `pwChangedAt`, `reset` no `pwChangedAt`.
    pub older_answers: bool,
    /// The next reset stops half way: the account takes the new key, the space keeps every device, the answer is a 503.
    pub half_reset: bool,
    /// The next `DELETE /account` stops half way, as the Worker's can (it removes the account, then the space): the account is
    /// gone and its name held, the space still names it and answers its devices as members, and the answer is a 503.
    pub half_delete: bool,
}

impl Default for Accounts {
    fn default() -> Accounts {
        Accounts {
            by_name: HashMap::new(),
            held: HashMap::new(),
            guesses: HashMap::new(),
            kdf_default: (65_536, 3, 1),
            account_browsers: 7,
            account_phones: 3,
            older_answers: false,
            half_reset: false,
            half_delete: false,
        }
    }
}

fn is_name(s: &str) -> bool {
    (3..=24).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// The hash of a 32-byte key sent as base64url, as the server keeps a proof.
fn hash_key(v: &Value) -> Option<String> {
    let s = v.as_str().filter(|s| s.len() == 43)?;
    Some(token_hash(&unb64(s).ok()?))
}

fn kdf_ok(k: &Value) -> bool {
    let int = |x: &Value, lo: u64, hi: u64| x.as_u64().is_some_and(|n| (lo..=hi).contains(&n));
    k["alg"] == "argon2id"
        && int(&k["m"], 32 * 1024, 256 * 1024)
        && int(&k["t"], 2, 10)
        && int(&k["p"], 1, 4)
        && k["salt"].as_str().is_some_and(|s| unb64(s).is_ok_and(|b| b.len() == 16))
}

fn vault_ok(v: &Value) -> bool {
    v["n"].is_string() && v["c"].is_string()
}

fn wording_ok(w: &Value) -> bool {
    w.as_str().is_some_and(|w| (1..=32).contains(&w.len()) && w.bytes().all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b)))
}

fn created(status: u16, body: Value) -> Answer {
    Answer { status, body, retry_after: None }
}

fn ok(body: Value) -> Answer {
    created(200, body)
}

fn none() -> Answer {
    created(204, Value::Null)
}

fn bad() -> Answer {
    fail(400, "bad_request", json!({}))
}

/// The account routes and the join: None for any other path.
pub fn route(w: &mut World, req: &SyncRequest<'_>, t: i64) -> Option<(Answer, Vec<Effect>)> {
    let body = req.body.cloned().unwrap_or(json!({}));
    if let Some(sid) = req.path.strip_prefix("/spaces/").and_then(|p| p.strip_suffix("/join"))
        && req.method == "POST"
    {
        return Some((join(w, sid, &body, req.auth, t), Vec::new()));
    }
    if req.path != "/account" && !req.path.starts_with("/account/") {
        return None;
    }
    let route = format!("{} {}", req.method, req.path);
    let mut effects = Vec::new();
    let answer = match route.as_str() {
        "POST /account/start" => start(w, &body),
        "POST /account/login" => login(w, &body, t),
        _ => match presented(req.auth) {
            None => fail(401, "unauthorized", json!({})),
            Some(who) if route == "POST /account" => sign_up(w, &body, &who, t),
            Some(who) => member(w, &route, &body, &who, req.space, t, &mut effects),
        },
    };
    Some((answer, effects))
}

fn start(w: &World, body: &Value) -> Answer {
    let Some(name) = body["name"].as_str().filter(|n| is_name(n)) else { return bad() };
    match w.accounts.by_name.get(name) {
        Some(a) => ok(json!({ "kdf": a.kdf })),
        None => {
            // Stable per name, so `start` doesn't say which names exist.
            let salt = b64u(&sha256(format!("fake salt|{name}").as_bytes())[..16]);
            let (m, t, p) = w.accounts.kdf_default;
            ok(json!({ "kdf": { "alg": "argon2id", "m": m, "t": t, "p": p, "salt": salt } }))
        }
    }
}

/// One try at a proof: None when it is right, else the refusal (`401 denied`, or `429 wait` once five were wrong).
fn try_proof(w: &mut World, name: &str, given: &str, stored: Option<&str>, t: i64) -> Option<Answer> {
    let f = w.accounts.guesses.get(name).copied();
    if let Some((_, until)) = f
        && t < until
    {
        let s = ((until - t) as u64).div_ceil(1000);
        let mut a = fail(429, "wait", json!({ "retryAfter": s }));
        a.retry_after = Some(s);
        return Some(a);
    }
    if stored == Some(given) {
        w.accounts.guesses.remove(name);
        return None;
    }
    let n = f.map(|(n, _)| n).unwrap_or(0) + 1;
    let until = if n >= 5 { t + (60_000i64 << (n - 5).min(6)).min(3_600_000) } else { 0 };
    w.accounts.guesses.insert(name.to_string(), (n, until));
    Some(fail(401, "denied", json!({})))
}

fn login(w: &mut World, body: &Value, t: i64) -> Answer {
    let by_password = !body["authKey"].is_null();
    let proof = hash_key(if by_password { &body["authKey"] } else { &body["recAuth"] });
    let dev = &body["device"];
    let name = body["name"].as_str().unwrap_or_default().to_string();
    let kind_ok = matches!(dev["type"].as_str(), Some("phone" | "web" | "desktop"));
    if !is_name(&name)
        || proof.is_none()
        || by_password == !body["recAuth"].is_null()
        || !dev["id"].is_string()
        || !dev["tokenHash"].is_string()
        || !dev["pub"].is_string()
        || !kind_ok
    {
        return bad();
    }
    let stored = w.accounts.by_name.get(&name).and_then(|a| if by_password { Some(a.auth_hash.clone()) } else { a.rec_hash.clone() });
    if let Some(refused) = try_proof(w, &name, &proof.unwrap(), stored.as_deref(), t) {
        return refused;
    }
    let ticket = stash_core::link::crypto::random_bytes(32);
    let older_answers = w.accounts.older_answers;
    let a = w.accounts.by_name.get_mut(&name).expect("a right proof is an account's");
    let device = json!({ "id": dev["id"], "type": dev["type"], "pub": dev["pub"], "tokenHash": dev["tokenHash"] });
    a.tickets.retain(|k| t < k.exp && k.device["id"] != dev["id"]);
    a.tickets.push(Ticket { h: token_hash(&ticket), device, exp: t + 5 * 60_000, used: false, key_epoch: a.key_epoch });
    if a.tickets.len() > 8 {
        a.tickets.remove(0);
    }
    a.last_seen_at = t;
    let a = a.clone();
    let sp = w.spaces.get(&a.space_id);
    // No envelope (and no ticket) while a "sign out everywhere" reached the account and not yet its space.
    let envelope = sp
        .filter(|sp| sp.account.as_ref().is_some_and(|x| x.key_epoch == a.key_epoch))
        .and_then(|sp| sp.envelopes.get(&("acct".to_string(), sp.epoch)).cloned());
    // Earlier epochs that still seal stored data (old_data: from the epoch before the current one).
    let older: Vec<Value> = match (sp, &envelope) {
        (Some(sp), Some(_)) if sp.old_data => {
            (1..sp.epoch).filter_map(|e| sp.envelopes.get(&("acct".to_string(), e)).cloned()).collect()
        }
        _ => Vec::new(),
    };
    let mut out = json!({
        "vault": if by_password { a.vault_pw.clone() } else { a.vault_rc.clone().unwrap_or(Value::Null) },
        "envelope": envelope.clone().unwrap_or(Value::Null),
        "older": older,
        "epoch": sp.map(|s| json!(s.epoch)).unwrap_or(Value::Null),
        "spaceId": a.space_id,
        "pub": a.public,
        "ticket": if envelope.is_some() { json!(b64u(&ticket)) } else { Value::Null },
        "record": a.record.clone().unwrap_or(Value::Null),
        "recovery": a.rec_hash.is_some(),
    });
    if !older_answers {
        out["keyEpoch"] = json!(a.key_epoch);
        out["pwChangedAt"] = json!(a.pw_changed_at);
    }
    ok(out)
}

fn sign_up(w: &mut World, body: &Value, who: &(String, String), t: i64) -> Answer {
    let name = body["name"].as_str().unwrap_or_default().to_string();
    let auth_hash = hash_key(&body["authKey"]);
    let rec_hash = if body["recAuth"].is_null() { None } else { hash_key(&body["recAuth"]) };
    if !is_name(&name) || !kdf_ok(&body["kdf"]) || auth_hash.is_none() || !vault_ok(&body["vaultPw"]) || !body["pub"].is_string() || !body["envelope"]["p"].is_string() {
        return bad();
    }
    if (!body["recAuth"].is_null() || !body["vaultRc"].is_null()) && (rec_hash.is_none() || !vault_ok(&body["vaultRc"]) || body["recAuth"] == body["authKey"]) {
        return bad();
    }
    if !body["record"].is_null() && (!body["record"]["on"].is_boolean() || !wording_ok(&body["record"]["wording"])) {
        return bad();
    }
    let auth_hash = auth_hash.unwrap();
    let make = &body["space"]["create"];
    let space_id = if make.is_null() { body["space"]["id"].as_str() } else { make["id"].as_str() }.unwrap_or_default().to_string();
    if !make.is_null() {
        let fresh_id = space_id.len() == 24 && space_id.starts_with("s_");
        if !fresh_id || make["device"]["labelCt"]["e"] != 1 || body["envelope"]["e"] != 1 {
            return bad();
        }
        if make["device"]["id"].as_str() != Some(who.0.as_str()) || make["device"]["tokenHash"].as_str() != Some(who.1.as_str()) {
            return fail(403, "forbidden", json!({}));
        }
    } else if space_id.is_empty() {
        return bad();
    }
    if RESERVED.contains(&name.as_str()) {
        return fail(409, "taken", json!({}));
    }
    if let Some(existing) = w.accounts.by_name.get(&name) {
        // The same request again (its answer was lost): answered as the first time.
        let same = existing.space_id == space_id
            && existing.public == body["pub"].as_str().unwrap_or_default()
            && existing.vault_pw == body["vaultPw"]
            && existing.auth_hash == auth_hash;
        if !same {
            return fail(409, "taken", json!({}));
        }
        let epoch = w.spaces.get(&space_id).map(|s| s.epoch).unwrap_or(1);
        return created(201, json!({ "name": name, "spaceId": space_id, "epoch": epoch, "keyEpoch": existing.key_epoch, "createdAt": existing.created_at, "expiresAt": existing.last_seen_at + 122 * DAY }));
    }
    if w.accounts.held.get(&name).is_some_and(|until| *until > t) {
        return fail(409, "taken", json!({}));
    }
    if !make.is_null() {
        if w.spaces.contains_key(&space_id) {
            return fail(409, "exists", json!({}));
        }
        let d = &make["device"];
        let dev = Dev {
            id: who.0.clone(),
            kind: d["type"].as_str().unwrap_or("desktop").into(),
            token_hash: who.1.clone(),
            public: d["pub"].as_str().unwrap_or_default().into(),
            label_ct: d["labelCt"].clone(),
            added_at: t,
            last_seen_at: t,
        };
        w.spaces.insert(space_id.clone(), SpaceS { epoch: 1, devices: vec![dev], ..SpaceS::default() });
    } else {
        let Some(sp) = w.spaces.get(&space_id) else { return fail(401, "revoked", json!({})) };
        if !sp.device(&who.0).is_some_and(|d| d.token_hash == who.1) {
            return fail(401, "revoked", json!({}));
        }
        if sp.account.is_some() {
            return fail(409, "has_account", json!({}));
        }
        if sp.rotation_due {
            return fail(409, "rotation_due", json!({}));
        }
        if body["envelope"]["e"].as_i64() != Some(sp.epoch) {
            return fail(409, "epoch", json!({ "epoch": sp.epoch }));
        }
    }
    let sp = w.spaces.get_mut(&space_id).expect("made or checked above");
    sp.account = Some(SpaceAccount { name: name.clone(), key_epoch: 1, pw_changed_at: t });
    sp.envelopes.insert(("acct".into(), sp.epoch), body["envelope"].clone());
    let epoch = sp.epoch;
    let record = (!body["record"].is_null()).then(|| json!({ "on": body["record"]["on"], "at": t, "wording": body["record"]["wording"] }));
    w.accounts.by_name.insert(
        name.clone(),
        Acct {
            name: name.clone(),
            kdf: body["kdf"].clone(),
            auth_hash,
            rec_hash,
            vault_pw: body["vaultPw"].clone(),
            vault_rc: (!body["vaultRc"].is_null()).then(|| body["vaultRc"].clone()),
            public: body["pub"].as_str().unwrap_or_default().into(),
            key_epoch: 1,
            space_id: space_id.clone(),
            record,
            created_at: t,
            last_seen_at: t,
            pw_changed_at: t,
            tickets: Vec::new(),
        },
    );
    created(201, json!({ "name": name, "spaceId": space_id, "epoch": epoch, "keyEpoch": 1, "createdAt": t, "expiresAt": t + 122 * DAY }))
}

/// A member device of the account's space, which it names in `X-Stash-Space`; the space says which account it is.
fn member(w: &mut World, route: &str, body: &Value, who: &(String, String), space: Option<&str>, t: i64, effects: &mut Vec<Effect>) -> Answer {
    let Some(sid) = space else { return bad() };
    let Some(sp) = w.spaces.get(sid) else { return fail(401, "revoked", json!({})) };
    if !sp.device(&who.0).is_some_and(|d| d.token_hash == who.1) {
        return fail(401, "revoked", json!({}));
    }
    let Some(name) = sp.account.as_ref().map(|a| a.name.clone()).filter(|n| w.accounts.by_name.contains_key(n)) else {
        return fail(404, "no_account", json!({}));
    };
    let devices: Vec<Value> = sp
        .devices
        .iter()
        .map(|d| json!({ "id": d.id, "type": d.kind, "pub": d.public, "labelCt": d.label_ct, "addedAt": d.added_at, "lastSeenAt": d.last_seen_at }))
        .collect();
    let epoch = sp.epoch;
    match route {
        "GET /account" => {
            let a = &w.accounts.by_name[&name];
            ok(json!({
                "name": a.name, "createdAt": a.created_at, "expiresAt": a.last_seen_at + 122 * DAY,
                "record": a.record.clone().unwrap_or(Value::Null), "recovery": a.rec_hash.is_some(),
                "keyEpoch": a.key_epoch, "pwChangedAt": a.pw_changed_at, "spaceId": sid, "devices": devices,
            }))
        }
        "DELETE /account" => {
            let Some(proof) = hash_key(&body["authKey"]) else { return bad() };
            let stored = w.accounts.by_name[&name].auth_hash.clone();
            if let Some(refused) = try_proof(w, &name, &proof, Some(&stored), t) {
                return refused;
            }
            w.accounts.by_name.remove(&name);
            w.accounts.held.insert(name, t + 30 * DAY);
            if w.accounts.half_delete {
                w.accounts.half_delete = false;
                return fail(503, "unavailable", json!({}));
            }
            w.spaces.remove(sid);
            effects.push(Effect::Members(sid.to_string()));
            none()
        }
        "PUT /account/password" => {
            let Some(auth_hash) = hash_key(&body["authKey"]) else { return bad() };
            if !kdf_ok(&body["kdf"]) || !vault_ok(&body["vaultPw"]) {
                return bad();
            }
            let a = w.accounts.by_name.get_mut(&name).unwrap();
            if a.rec_hash.is_some() && body["kdf"]["salt"] != a.kdf["salt"] {
                return fail(409, "salt", json!({}));
            }
            a.kdf = body["kdf"].clone();
            a.auth_hash = auth_hash;
            a.vault_pw = body["vaultPw"].clone();
            a.pw_changed_at = t;
            a.tickets.clear();
            w.spaces.get_mut(sid).unwrap().account.as_mut().unwrap().pw_changed_at = t;
            ok(json!({ "pwChangedAt": t }))
        }
        "PUT /account/recovery" => {
            let Some(rec_hash) = hash_key(&body["recAuth"]) else { return bad() };
            if !vault_ok(&body["vaultRc"]) {
                return bad();
            }
            let a = w.accounts.by_name.get_mut(&name).unwrap();
            a.rec_hash = Some(rec_hash);
            a.vault_rc = Some(body["vaultRc"].clone());
            none()
        }
        "PUT /account/record" => {
            if !body["on"].is_boolean() || !wording_ok(&body["wording"]) {
                return bad();
            }
            let a = w.accounts.by_name.get_mut(&name).unwrap();
            let record = json!({ "on": body["on"], "at": t, "wording": body["wording"] });
            a.record = Some(record.clone());
            ok(json!({ "record": record }))
        }
        "POST /account/reset" => {
            let Some(auth_hash) = hash_key(&body["authKey"]) else { return bad() };
            let rec_hash = if body["recAuth"].is_null() { None } else { hash_key(&body["recAuth"]) };
            if !kdf_ok(&body["kdf"]) || !vault_ok(&body["vaultPw"]) || !body["pub"].is_string() || !body["envelope"]["p"].is_string() || body["keep"].as_str() != Some(who.0.as_str()) {
                return bad();
            }
            if body["envelope"]["e"].as_i64() != Some(epoch) {
                return fail(409, "epoch", json!({ "epoch": epoch }));
            }
            let older_answers = w.accounts.older_answers;
            let a = w.accounts.by_name.get_mut(&name).unwrap();
            a.public = body["pub"].as_str().unwrap().into();
            a.kdf = body["kdf"].clone();
            a.auth_hash = auth_hash;
            a.vault_pw = body["vaultPw"].clone();
            a.rec_hash = rec_hash;
            a.vault_rc = (!body["vaultRc"].is_null()).then(|| body["vaultRc"].clone());
            a.key_epoch += 1;
            a.pw_changed_at = t;
            a.last_seen_at = t;
            a.tickets.clear();
            let key_epoch = a.key_epoch;
            if w.accounts.half_reset {
                w.accounts.half_reset = false;
                return fail(503, "unavailable", json!({}));
            }
            let sp = w.spaces.get_mut(sid).unwrap();
            let others: Vec<String> = sp.ids().into_iter().filter(|id| *id != who.0).collect();
            sp.devices.retain(|d| d.id == who.0);
            sp.envelopes.retain(|(id, _), _| id != "acct" && !others.contains(id));
            sp.envelopes.insert(("acct".into(), sp.epoch), body["envelope"].clone());
            sp.account = Some(SpaceAccount { name: name.clone(), key_epoch, pw_changed_at: t });
            sp.rotation_due = true;
            effects.push(Effect::Members(sid.to_string()));
            let mut out = json!({ "keyEpoch": key_epoch, "removed": others.len() });
            if !older_answers {
                out["pwChangedAt"] = json!(t);
            }
            ok(out)
        }
        _ => fail(404, "not_found", json!({})),
    }
}

/// `POST /spaces/{sid}/join`: the device a sign-in named adds itself with that sign-in's ticket, once.
fn join(w: &mut World, sid: &str, body: &Value, auth: Option<&str>, t: i64) -> Answer {
    let Some(ticket_hash) = hash_key(&body["ticket"]) else { return bad() };
    if !body["labelCt"]["c"].is_string() {
        return bad();
    }
    let who = presented(auth);
    let (browsers, phones) = (w.accounts.account_browsers, w.accounts.account_phones);
    let Some(sp) = w.spaces.get_mut(sid) else { return fail(401, "denied", json!({})) };
    let Some(space_account) = sp.account.clone() else { return fail(401, "denied", json!({})) };
    let Some(a) = w.accounts.by_name.get_mut(&space_account.name) else { return fail(401, "denied", json!({})) };
    let Some(k) = a.tickets.iter_mut().find(|k| k.h == ticket_hash) else { return fail(401, "denied", json!({})) };
    let Some(who) = who else { return fail(401, "denied", json!({})) };
    if k.used || t >= k.exp || k.device["id"].as_str() != Some(who.0.as_str()) || k.device["tokenHash"].as_str() != Some(who.1.as_str()) || k.key_epoch != space_account.key_epoch {
        return fail(401, "denied", json!({}));
    }
    k.used = true;
    let id = k.device["id"].as_str().unwrap().to_string();
    let kind = k.device["type"].as_str().unwrap_or("desktop").to_string();
    if sp.device(&id).is_some() {
        return fail(409, "member", json!({}));
    }
    if body["labelCt"]["e"].as_i64() != Some(sp.epoch) {
        return fail(409, "epoch", json!({ "epoch": sp.epoch }));
    }
    let same = sp.devices.iter().filter(|d| (kind == "phone") == (d.kind == "phone")).count();
    if same >= if kind == "phone" { phones } else { browsers } {
        k.used = false; // a full space gives the ticket back
        return fail(409, "full", json!({}));
    }
    let dev = Dev {
        id: id.clone(),
        kind: kind.clone(),
        token_hash: who.1,
        public: k.device["pub"].as_str().unwrap_or_default().into(),
        label_ct: body["labelCt"].clone(),
        added_at: t,
        last_seen_at: t,
    };
    sp.devices.push(dev);
    created(201, json!({ "device": id, "type": kind, "epoch": sp.epoch }))
}
