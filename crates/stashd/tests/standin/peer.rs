//! A device of the space other than the computer under test (a phone, a browser, another computer), with its own key and
//! token: it opens what the computer sealed for it, and seals what it would send. Also the computer's own device, as a test
//! seeds what the computer keeps.

use std::path::Path;

use serde_json::{Value, json};
use stash_core::link::crypto::{Envelope, b64u, data_key, open, place, random_bytes, seal, token_hash};
use stash_core::link::keys::{KeyPair, Label, label_doc, open_key_envelope, read_label, seal_key_envelope, sorted_ids};

use super::{Dev, Standin};

pub struct Peer {
    pub id: String,
    pub token: String,
    pub key: KeyPair,
    pub kind: String,
    pub name: String,
}

impl Peer {
    pub fn new(kind: &str, name: &str) -> Peer {
        let raw = random_bytes(12);
        Peer {
            id: format!("d_{}", b64u(&raw)),
            token: b64u(&random_bytes(32)),
            key: KeyPair::generate(),
            kind: kind.into(),
            name: name.into(),
        }
    }

    pub fn auth(&self) -> String {
        format!("Stash-Device {}:{}", self.id, self.token)
    }

    pub fn token_hash(&self) -> String {
        token_hash(&stash_core::link::crypto::unb64(&self.token).unwrap())
    }

    pub fn public(&self) -> String {
        b64u(&self.key.public)
    }

    pub fn label(&self) -> Label {
        Label { name: self.name.clone(), kind: self.kind.clone(), device_id: self.id.clone(), public: self.key.public.clone() }
    }

    /// This device's label sealed under the space key `k` of `epoch`.
    pub fn label_ct(&self, sid: &str, epoch: i64, k: &[u8]) -> Value {
        serde_json::to_value(seal(&data_key(k, sid), sid, epoch, &place::label(&self.id), &label_doc(&self.label())).unwrap()).unwrap()
    }

    /// This device as the space lists it.
    pub fn dev(&self, sid: &str, epoch: i64, k: &[u8], at: i64) -> Dev {
        Dev {
            id: self.id.clone(),
            kind: self.kind.clone(),
            token_hash: self.token_hash(),
            public: self.public(),
            label_ct: self.label_ct(sid, epoch, k),
            added_at: at,
            last_seen_at: at,
        }
    }

    /// The next space key from this device's envelope of `prev_epoch + 1`: `(k, epoch, members)`.
    pub fn open_key(&self, env: &Value, sid: &str, prev_k: &[u8], prev_epoch: i64) -> Result<(Vec<u8>, i64, Vec<String>), String> {
        let env: Envelope = serde_json::from_value(env.clone()).map_err(|e| e.to_string())?;
        open_key_envelope(&env, sid, &self.id, &self.key, prev_k, prev_epoch).map(|(k, e, m)| (k.to_vec(), e, m)).map_err(|e| e.to_string())
    }

    /// The envelope of `epoch` the stand-in holds for this device, opened.
    pub fn take_key(&self, standin: &Standin, sid: &str, prev_k: &[u8], epoch: i64) -> Result<(Vec<u8>, i64, Vec<String>), String> {
        let env = standin.space(sid).envelopes.get(&(self.id.clone(), epoch)).cloned().ok_or("no envelope")?;
        self.open_key(&env, sid, prev_k, epoch - 1)
    }

    /// A device's label as the stand-in lists it, opened under `k` of its epoch.
    pub fn read_label_of(standin: &Standin, sid: &str, id: &str, k: &[u8]) -> Result<Label, String> {
        let sp = standin.space(sid);
        let d = sp.device(id).ok_or("no such device")?;
        let env: Envelope = serde_json::from_value(d.label_ct.clone()).map_err(|e| e.to_string())?;
        let doc = open(&data_key(k, sid), sid, &place::label(id), &env).map_err(|e| e.to_string())?;
        read_label(&doc, id).map_err(|e| e.to_string())
    }

    /// This device rotates the key itself, as the phone does: a new key for `epoch + 1` sealed to every member's listed key,
    /// the labels and the config sealed again. The new key.
    pub fn rotate(&self, standin: &Standin, sid: &str, prev_k: &[u8]) -> Vec<u8> {
        let sp = standin.space(sid);
        let epoch = sp.epoch + 1;
        let k = random_bytes(32);
        let members = sorted_ids(&sp.ids());
        let mut envelopes = serde_json::Map::new();
        let mut labels = serde_json::Map::new();
        let old = data_key(prev_k, sid);
        let new = data_key(&k, sid);
        for d in &sp.devices {
            let public = stash_core::link::crypto::unb64(&d.public).unwrap();
            let env = seal_key_envelope(&k, sid, epoch, &d.id, &public, &members, prev_k).unwrap();
            envelopes.insert(d.id.clone(), serde_json::to_value(env).unwrap());
            let env: Envelope = serde_json::from_value(d.label_ct.clone()).unwrap();
            if let Ok(doc) = open(&old, sid, &place::label(&d.id), &env) {
                labels.insert(d.id.clone(), serde_json::to_value(seal(&new, sid, epoch, &place::label(&d.id), &doc).unwrap()).unwrap());
            }
        }
        let mut body = json!({ "epoch": epoch, "envelopes": envelopes, "labels": labels });
        if let Some((env, _)) = &sp.config {
            let env: Envelope = serde_json::from_value(env.clone()).unwrap();
            let doc = open(&old, sid, place::CONFIG, &env).unwrap();
            body["config"] = serde_json::to_value(seal(&new, sid, epoch, place::CONFIG, &doc).unwrap()).unwrap();
        }
        let auth = self.auth();
        let path = format!("/spaces/{sid}/rotate");
        let req = stash_core::link::transport::SyncRequest::new("POST", &path).auth(&auth).body(&body);
        let (answer, _) = standin.answer(&req);
        assert_eq!(answer.status, 200, "{}", answer.body);
        k
    }

    /// A call to the stand-in as this device.
    pub fn call(&self, standin: &Standin, method: &str, path: &str, body: Option<&Value>) -> (u16, Value) {
        let auth = self.auth();
        let mut req = stash_core::link::transport::SyncRequest::new(method, path).auth(&auth);
        req.body = body;
        let (answer, _) = standin.answer(&req);
        (answer.status, answer.body)
    }
}

/// What the computer keeps, written where it reads it before its first start (`phone-link.json` beside the library): its
/// device, its space at `epoch` with the keys given, the roster (the other devices it verified) and the account, if any.
pub fn seed_computer(folder: &Path, me: &Peer, sid: &str, epoch: i64, keys: &[(i64, &[u8])], others: &[&Peer], account: Option<Value>) {
    let mut roster = serde_json::Map::new();
    for p in std::iter::once(me).chain(others.iter().copied()) {
        roster.insert(p.id.clone(), json!({ "type": p.kind, "name": p.name, "pub": p.public() }));
    }
    let keys: serde_json::Map<String, Value> = keys.iter().map(|(e, k)| (e.to_string(), json!(b64u(k)))).collect();
    let mut kept = json!({
        "device": { "id": me.id, "token": me.token, "secret": b64u(&me.key.secret_bytes()), "pub": me.public(), "name": me.name },
        "space": { "id": sid, "epoch": epoch, "keys": keys, "roster": roster, "linked_at": 0 },
    });
    if let Some(a) = account {
        kept["account"] = a;
    }
    std::fs::write(folder.join("phone-link.json"), serde_json::to_string_pretty(&kept).unwrap()).unwrap();
}

/// An account record as the computer keeps it (`AccountRecord`), for the account `name` of space `sid`.
pub fn account_record(name: &str, sid: &str, key_epoch: i64, account: &KeyPair) -> Value {
    json!({
        "name": name,
        "spaceId": sid,
        "keyEpoch": key_epoch,
        "pub": b64u(&account.public),
        "pkcs8": b64u(&account.to_pkcs8()),
        "pwChangedAt": 0,
        "record": null,
        "recovery": true,
    })
}
