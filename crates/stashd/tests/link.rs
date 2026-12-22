//! The link as this computer manages its space (sync-v1 §3.5), against the stand-in sync service (`tests/standin`): it signs
//! another device out and rotates the key, every member left opens the new key and a removed one can't, the key is sealed
//! to the account in an account's space (only with the account's current key), a rename seals the label again, keys of
//! every epoch still needed are kept, and the remote carries on across a rotation (that part needs libmpv; without it the
//! test says so and passes).

mod standin;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Once};
use std::time::Duration;

use serde_json::{Value, json};
use stash_core::Library;
use stash_core::audio::Output;
use stash_core::link::account::open_account_key;
use stash_core::link::crypto::{Envelope, b64u, data_key, open, place, random_bytes, seal};
use stash_core::link::keys::{KeyPair, sorted_ids};
use stashd::serve::{Core, Options};

use standin::live::LiveClient;
use standin::peer::{account_record, seed_computer};
use standin::{Peer, SpaceAccount, Standin, Via, seed_space};

const FINISH_HERE: &str = "Sign in to your Stash on this computer to finish.";
const OTHER_FINISHES: &str = "Another device finishes signing it out.";
const SIGNED_OUT: &str = "You were signed out of your Stash on this computer.";

fn quiet() {
    static ONCE: Once = Once::new();
    // A core run on a test library never looks at a real phone, and never asks the system's key store (set before
    // any core starts).
    ONCE.call_once(|| unsafe {
        std::env::set_var("STASH_NO_PHONE", "1");
        std::env::set_var("STASH_SEAL_STORE", "file");
    });
}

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
    let bundled = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../third_party/mpv").join(name);
    bundled.is_file().then_some(bundled)
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("stash-link-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Music")).unwrap();
    dir
}

/// A core on a scratch library in `dir` (a scratch downloads folder too), calling `standin` for the sync service and its
/// live socket at `live` (none: nothing listens there). Accounts on or off. Its address.
fn core(dir: &Path, standin: &Arc<Standin>, accounts: bool, engine: Option<PathBuf>, live: &str) -> String {
    quiet();
    let db = dir.join("library.db");
    Library::open(&db).unwrap().set_setting("downloads.folder", &dir.join("Music").to_string_lossy()).unwrap();
    let core = Core::bind(Options {
        db,
        ui: None,
        port: 0,
        bench_out: None,
        audio: engine.is_some().then_some(Output::Silent),
        mpv: engine,
        play_counts_between_seconds: None,
    })
    .unwrap()
    .with_sync_transport(Arc::new(Via(Arc::clone(standin))), live)
    .with_accounts(accounts);
    let base = format!("http://127.0.0.1:{}", core.port());
    std::thread::spawn(move || core.run());
    base
}

/// A core whose sync service is the stand-in behind a real HTTP port.
fn core_over_http(dir: &Path, sync: &str) -> String {
    quiet();
    let db = dir.join("library.db");
    Library::open(&db).unwrap().set_setting("downloads.folder", &dir.join("Music").to_string_lossy()).unwrap();
    let core = Core::bind(Options { db, ui: None, port: 0, bench_out: None, audio: None, mpv: None, play_counts_between_seconds: None })
        .unwrap()
        .with_sync(sync)
        .with_accounts(true);
    let base = format!("http://127.0.0.1:{}", core.port());
    std::thread::spawn(move || core.run());
    base
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder().http_status_as_error(false).timeout_global(Some(Duration::from_secs(30))).build().into()
}

fn get(base: &str, path: &str) -> (u16, Value) {
    let mut r = agent().get(format!("{base}{path}")).call().unwrap();
    let status = r.status().as_u16();
    (status, serde_json::from_str(&r.body_mut().read_to_string().unwrap_or_default()).unwrap_or(Value::Null))
}

fn post(base: &str, path: &str, body: Value) -> (u16, Value) {
    let mut r = agent().post(format!("{base}{path}")).header("content-type", "application/json").send(body.to_string()).unwrap();
    let status = r.status().as_u16();
    (status, serde_json::from_str(&r.body_mut().read_to_string().unwrap_or_default()).unwrap_or(Value::Null))
}

fn new_sid() -> String {
    format!("s_{}", b64u(&random_bytes(16)))
}

fn names(view: &Value) -> Vec<String> {
    view["devices"].as_array().unwrap().iter().map(|d| d["name"].as_str().unwrap().to_string()).collect()
}

/// The mirror settings, sealed by the phone under `k`: a config the rotation must carry over.
fn config_doc(phone: &Peer) -> Value {
    json!({
        "kind": "stash-mirror-config", "v": 1, "at": [1_760_000_000_000i64, 0, phone.id],
        "likes": { "dir": "both" }, "plays": { "dir": "off" }, "playlists": { "dir": "off", "ids": [], "newOnes": false },
    })
}

fn put_config(standin: &Standin, sid: &str, k: &[u8], epoch: i64, doc: &Value) {
    let env = serde_json::to_value(seal(&data_key(k, sid), sid, epoch, place::CONFIG, doc).unwrap()).unwrap();
    standin.world().spaces.get_mut(sid).unwrap().config = Some((env, 5));
}

fn open_config(standin: &Standin, sid: &str, k: &[u8]) -> Value {
    let (env, _) = standin.space(sid).config.unwrap();
    let env: Envelope = serde_json::from_value(env).unwrap();
    open(&data_key(k, sid), sid, place::CONFIG, &env).unwrap()
}

/// This computer, a phone and a browser in one space at epoch 1, as the stand-in and the computer hold it.
struct Three {
    dir: PathBuf,
    standin: Arc<Standin>,
    sid: String,
    k1: Vec<u8>,
    me: Peer,
    phone: Peer,
    web: Peer,
}

fn three(name: &str) -> Three {
    let dir = scratch(name);
    let standin = Standin::new();
    let sid = new_sid();
    let k1 = random_bytes(32);
    let me = Peer::new("desktop", "Stash on test");
    let phone = Peer::new("phone", "Test phone");
    let web = Peer::new("web", "Test browser");
    seed_space(&standin, &sid, 1, &k1, &[&me, &phone, &web]);
    seed_computer(&dir, &me, &sid, 1, &[(1, &k1)], &[&phone, &web], None);
    Three { dir, standin, sid, k1, me, phone, web }
}

/// The space is the account `listener_one`'s, whose key is `key_epoch` now; the computer keeps `record`.
fn in_account(t: &Three, key_epoch: i64, record: Value) {
    t.standin.world().spaces.get_mut(&t.sid).unwrap().account =
        Some(SpaceAccount { name: "listener_one".into(), key_epoch, pw_changed_at: 0 });
    seed_computer(&t.dir, &t.me, &t.sid, 1, &[(1, &t.k1)], &[&t.phone, &t.web], Some(record));
}

#[test]
fn a_device_signed_out_here_is_cut_off_and_every_member_left_opens_the_new_key() {
    let t = three("remove");
    let doc = config_doc(&t.phone);
    put_config(&t.standin, &t.sid, &t.k1, 1, &doc);
    let base = core(&t.dir, &t.standin, true, None, "http://127.0.0.1:9");

    let (_, view) = post(&base, "/api/link/refresh", json!({}));
    assert_eq!(view["linked"], true);
    assert_eq!(names(&view), vec!["Test phone", "Stash on test", "Test browser"]);
    assert!(view["devices"].as_array().unwrap().iter().all(|d| d["status"] == "ok"), "{view}");

    let (status, view) = post(&base, "/api/link/remove", json!({ "id": t.web.id }));
    assert_eq!(status, 200);
    assert_eq!(view["problem"], Value::Null, "{view}");
    assert_eq!(names(&view), vec!["Test phone", "Stash on test"]);

    // The browser is gone and the key rotated by this computer, at once.
    let sp = t.standin.space(&t.sid);
    assert_eq!((sp.epoch, sp.rotation_due), (2, false));
    assert!(sp.device(&t.web.id).is_none());
    let rotations = t.standin.calls("POST", &format!("/spaces/{}/rotate", t.sid));
    assert_eq!(rotations.len(), 1);
    let body = &rotations[0].body;
    assert!(body.get("accountEpoch").is_none() && body["envelopes"].get("acct").is_none(), "no account: {body}");

    // The phone opens its envelope: the new key, proven under the old one, for exactly the members left.
    let (k2, epoch, members) = t.phone.take_key(&t.standin, &t.sid, &t.k1, 2).unwrap();
    assert_eq!(epoch, 2);
    assert_eq!(members, sorted_ids(&[t.me.id.clone(), t.phone.id.clone()]));
    assert_ne!(k2, t.k1);
    // The labels and the config came along under the new key.
    assert_eq!(Peer::read_label_of(&t.standin, &t.sid, &t.phone.id, &k2).unwrap().name, "Test phone");
    assert_eq!(Peer::read_label_of(&t.standin, &t.sid, &t.me.id, &k2).unwrap().name, "Stash on test");
    assert_eq!(open_config(&t.standin, &t.sid, &k2), doc);

    // The browser: no envelope for the new epoch, its token refused, and the phone's envelope (sealed to the phone's key) is
    // nothing to it even with the old key.
    assert!(!sp.envelopes.contains_key(&(t.web.id.clone(), 2)));
    assert_eq!(t.web.call(&t.standin, "GET", &format!("/spaces/{}", t.sid), None).0, 401);
    let phone_env = sp.envelopes.get(&(t.phone.id.clone(), 2)).unwrap();
    assert!(t.web.open_key(phone_env, &t.sid, &t.k1, 1).is_err());
}

#[test]
fn in_an_account_s_space_the_new_key_is_sealed_to_the_account_too() {
    let account = KeyPair::generate();
    let t = three("account");
    in_account(&t, 1, account_record("listener_one", &t.sid, 1, &account));
    let base = core(&t.dir, &t.standin, true, None, "http://127.0.0.1:9");
    let (_, view) = post(&base, "/api/link/refresh", json!({}));
    assert_eq!(view["inAccount"], true);

    let (_, view) = post(&base, "/api/link/remove", json!({ "id": t.phone.id }));
    assert_eq!(view["problem"], Value::Null, "{view}");
    let sp = t.standin.space(&t.sid);
    assert_eq!(sp.epoch, 2);
    let body = &t.standin.calls("POST", &format!("/spaces/{}/rotate", t.sid))[0].body;
    assert_eq!(body["accountEpoch"], 1);

    // Whoever signs in with the account's key opens the same key the browser opens, for the same members.
    let (k2, _, members) = t.web.take_key(&t.standin, &t.sid, &t.k1, 2).unwrap();
    let opened = open_account_key(sp.envelopes.get(&("acct".to_string(), 2)).unwrap(), &t.sid, &account).unwrap();
    assert_eq!((opened.k.to_vec(), opened.epoch, opened.members), (k2, 2, members));
    // The removed phone opens nothing of it.
    assert!(!sp.envelopes.contains_key(&(t.phone.id.clone(), 2)));
}

#[test]
fn without_the_account_s_current_key_this_computer_leaves_the_rotation_to_another_device() {
    let account = KeyPair::generate();
    let t = three("stale");
    // Another device signed out everywhere: the account has key 2 now, and this computer holds key 1 and nothing pending.
    in_account(&t, 2, account_record("listener_one", &t.sid, 1, &account));
    let base = core(&t.dir, &t.standin, true, None, "http://127.0.0.1:9");

    let (_, view) = post(&base, "/api/link/remove", json!({ "id": t.web.id }));
    assert_eq!(view["problem"], OTHER_FINISHES, "{view}");
    assert_eq!(names(&view), vec!["Test phone", "Stash on test"]);
    let sp = t.standin.space(&t.sid);
    assert_eq!((sp.epoch, sp.rotation_due), (1, true), "no rotation sealed to a key the account no longer has");
    assert!(t.standin.calls("POST", &format!("/spaces/{}/rotate", t.sid)).is_empty());

    let (_, view) = post(&base, "/api/link/refresh", json!({}));
    assert_eq!(view["problem"], FINISH_HERE, "{view}");
    assert_eq!(view["linked"], true);
}

#[test]
fn a_sign_out_everywhere_whose_answer_was_lost_is_taken_up_and_the_rotation_sealed_to_its_key() {
    let old = KeyPair::generate();
    let new = KeyPair::generate();
    let t = three("pending");
    // This computer's own "sign out everywhere": the account and the space took the new key (epoch 2), the answer never came.
    let mut record = account_record("listener_one", &t.sid, 1, &old);
    record["pending"] = json!({ "pub": b64u(&new.public), "pkcs8": b64u(&new.to_pkcs8()), "unsure": true });
    in_account(&t, 2, record);
    // The reset removed every other device and made a rotation due.
    {
        let mut w = t.standin.world();
        let sp = w.spaces.get_mut(&t.sid).unwrap();
        sp.devices.retain(|d| d.id == t.me.id);
        sp.rotation_due = true;
    }
    let base = core(&t.dir, &t.standin, true, None, "http://127.0.0.1:9");
    let (_, view) = post(&base, "/api/link/refresh", json!({}));
    assert_eq!(view["problem"], Value::Null, "{view}");
    assert_eq!(names(&view), vec!["Stash on test"]);
    let sp = t.standin.space(&t.sid);
    assert_eq!(sp.epoch, 2);
    let body = &t.standin.calls("POST", &format!("/spaces/{}/rotate", t.sid))[0].body;
    assert_eq!(body["accountEpoch"], 2);
    // Sealed to the new account key, which a sign-in with the new password opens; the old key opens nothing.
    let env = sp.envelopes.get(&("acct".to_string(), 2)).unwrap();
    let opened = open_account_key(env, &t.sid, &new).unwrap();
    assert_eq!(opened.members, vec![t.me.id.clone()]);
    assert!(open_account_key(env, &t.sid, &old).is_err());
}

#[test]
fn a_rotation_is_made_again_when_the_devices_changed_and_an_unverified_device_goes_first() {
    let t = three("changed");
    // A fourth device whose label this computer can't open: the key never goes to it.
    let stranger = Peer::new("web", "Not verified");
    {
        let mut w = t.standin.world();
        let time = w.time;
        let sp = w.spaces.get_mut(&t.sid).unwrap();
        sp.devices.push(stranger.dev(&t.sid, 1, &random_bytes(32), time));
    }
    let base = core(&t.dir, &t.standin, true, None, "http://127.0.0.1:9");
    t.standin.queue(
        "POST",
        &format!("/spaces/{}/rotate", t.sid),
        409,
        "devices_changed",
        json!({ "epoch": 1, "devices": [] }),
    );
    let (_, view) = post(&base, "/api/link/remove", json!({ "id": t.web.id }));
    assert_eq!(view["problem"], Value::Null, "{view}");
    let sp = t.standin.space(&t.sid);
    assert_eq!((sp.epoch, sp.rotation_due), (2, false));
    assert_eq!(sp.ids().len(), 2, "the stranger was removed before the key went out");
    assert_eq!(t.standin.calls("DELETE", &format!("/spaces/{}/devices/{}", t.sid, stranger.id)).len(), 1);
    assert_eq!(t.standin.calls("POST", &format!("/spaces/{}/rotate", t.sid)).len(), 2, "the refused one, then the one that took");
    assert!(t.phone.take_key(&t.standin, &t.sid, &t.k1, 2).is_ok());
    assert!(!sp.envelopes.contains_key(&(stranger.id.clone(), 2)));
}

#[test]
fn a_removal_whose_answer_was_lost_is_finished_when_the_space_is_read_again() {
    let t = three("lost");
    let base = core(&t.dir, &t.standin, true, None, "http://127.0.0.1:9");
    t.standin.lose("DELETE", &format!("/spaces/{}/devices/{}", t.sid, t.web.id));
    let (_, view) = post(&base, "/api/link/remove", json!({ "id": t.web.id }));
    assert!(view["problem"].as_str().unwrap_or_default().starts_with("Can't reach"), "{view}");
    // The removal landed; the next read rotates.
    let (_, view) = post(&base, "/api/link/refresh", json!({}));
    assert_eq!(view["problem"], Value::Null, "{view}");
    let sp = t.standin.space(&t.sid);
    assert_eq!((sp.epoch, sp.rotation_due, sp.ids().len()), (2, false, 2));
}

/// The space keys this computer keeps, by epoch, as its sealed file holds them.
fn kept_epochs(dir: &Path) -> Vec<i64> {
    let bytes = stash_core::secrets::read(&dir.join("stash-sync.dat")).unwrap().expect("the sealed file");
    let kept: Value = serde_json::from_slice(&bytes).unwrap();
    kept["space"]["keys"].as_object().unwrap().keys().map(|e| e.parse().unwrap()).collect()
}

#[test]
fn keys_of_every_epoch_still_needed_are_kept() {
    let t = three("epochs");
    // The phone rotates three times while this computer is closed.
    let k2 = t.phone.rotate(&t.standin, &t.sid, &t.k1);
    let k3 = t.phone.rotate(&t.standin, &t.sid, &k2);
    let k4 = t.phone.rotate(&t.standin, &t.sid, &k3);
    let base = core(&t.dir, &t.standin, true, None, "http://127.0.0.1:9");
    let (_, view) = post(&base, "/api/link/refresh", json!({}));
    assert_eq!(view["problem"], Value::Null, "{view}");
    assert_eq!(names(&view), vec!["Test phone", "Stash on test", "Test browser"]);
    assert!(view["devices"].as_array().unwrap().iter().all(|d| d["status"] == "ok"), "{view}");
    // Walked 1 → 4, every key kept: data sealed under an older one (a log not compacted yet) is still to be read.
    assert_eq!(kept_epochs(&t.dir), vec![1, 2, 3, 4]);
    // A rename the phone sealed under the current key reads as such.
    let renamed = Peer {
        id: t.phone.id.clone(),
        token: t.phone.token.clone(),
        key: t.phone.key.clone(),
        kind: "phone".into(),
        name: "Renamed phone".into(),
    };
    t.standin.world().spaces.get_mut(&t.sid).unwrap().devices.iter_mut().find(|d| d.id == t.phone.id).unwrap().label_ct =
        renamed.label_ct(&t.sid, 4, &k4);
    let (_, view) = post(&base, "/api/link/refresh", json!({}));
    assert_eq!(names(&view), vec!["Renamed phone", "Stash on test", "Test browser"]);
}

#[test]
fn a_label_sealed_under_an_older_key_is_never_trusted_and_its_device_gets_no_new_key() {
    let t = three("relisted");
    let base = core(&t.dir, &t.standin, true, None, "http://127.0.0.1:9");
    // The browser is signed out here: the key moves to epoch 2, and this computer still holds the key of epoch 1.
    let (_, view) = post(&base, "/api/link/remove", json!({ "id": t.web.id }));
    assert_eq!(view["problem"], Value::Null, "{view}");
    assert_eq!(t.standin.space(&t.sid).epoch, 2);
    // The service lists the removed browser again, with a label it sealed under the old key (which it still holds), and a
    // rotation is due.
    {
        let mut w = t.standin.world();
        let time = w.time;
        let sp = w.spaces.get_mut(&t.sid).unwrap();
        sp.devices.push(t.web.dev(&t.sid, 1, &t.k1, time));
        sp.rotation_due = true;
    }
    let (_, view) = post(&base, "/api/link/refresh", json!({}));
    assert_eq!(view["problem"], Value::Null, "{view}");
    // Never verified by an old label: it is removed before the key moves on, and gets no envelope of the new key.
    let sp = t.standin.space(&t.sid);
    assert_eq!((sp.epoch, sp.rotation_due), (3, false));
    assert!(sp.device(&t.web.id).is_none(), "removed first");
    assert_eq!(t.standin.calls("DELETE", &format!("/spaces/{}/devices/{}", t.sid, t.web.id)).len(), 2);
    assert!(!sp.envelopes.contains_key(&(t.web.id.clone(), 3)), "the old label's device was sealed to");
    assert_eq!(names(&view), vec!["Test phone", "Stash on test"]);
    // The phone, a member all along, opens the new key.
    let (k2, _, _) = t.phone.take_key(&t.standin, &t.sid, &t.k1, 2).unwrap();
    let (_, _, members) = t.phone.take_key(&t.standin, &t.sid, &k2, 3).unwrap();
    assert_eq!(members, sorted_ids(&[t.me.id.clone(), t.phone.id.clone()]));
}

#[test]
fn renaming_this_computer_seals_its_label_again_rotating_first_when_due() {
    let t = three("rename");
    let base = core(&t.dir, &t.standin, true, None, "http://127.0.0.1:9");
    let (_, view) = post(&base, "/api/link/rename", json!({ "name": "  Studio   computer  " }));
    assert_eq!(view["problem"], Value::Null, "{view}");
    assert_eq!(view["name"], "Studio computer");
    assert_eq!(Peer::read_label_of(&t.standin, &t.sid, &t.me.id, &t.k1).unwrap().name, "Studio computer");

    // The phone signed the browser out and hasn't rotated: the label waits for this computer's rotation.
    assert_eq!(t.phone.call(&t.standin, "DELETE", &format!("/spaces/{}/devices/{}", t.sid, t.web.id), None).0, 204);
    let (_, view) = post(&base, "/api/link/rename", json!({ "name": "Studio" }));
    assert_eq!(view["problem"], Value::Null, "{view}");
    let sp = t.standin.space(&t.sid);
    assert_eq!(sp.epoch, 2);
    let (k2, _, _) = t.phone.take_key(&t.standin, &t.sid, &t.k1, 2).unwrap();
    assert_eq!(Peer::read_label_of(&t.standin, &t.sid, &t.me.id, &k2).unwrap().name, "Studio");
    assert_eq!(names(&view), vec!["Test phone", "Studio"]);
}

#[test]
fn without_accounts_the_link_is_as_it_was() {
    let t = three("off");
    let base = core(&t.dir, &t.standin, false, None, "http://127.0.0.1:9");
    let (status, _) = post(&base, "/api/link/remove", json!({ "id": t.web.id }));
    assert_eq!(status, 404);
    assert_eq!(post(&base, "/api/link/rename", json!({ "name": "x" })).0, 404);
    // A removal the phone made: the rotation stays the phone's.
    assert_eq!(t.phone.call(&t.standin, "DELETE", &format!("/spaces/{}/devices/{}", t.sid, t.web.id), None).0, 204);
    let (_, view) = post(&base, "/api/link/refresh", json!({}));
    assert_eq!(names(&view), vec!["Test phone", "Stash on test"]);
    assert_eq!(view["inAccount"], false);
    let sp = t.standin.space(&t.sid);
    assert_eq!((sp.epoch, sp.rotation_due), (1, true));
    assert!(t.standin.calls("POST", &format!("/spaces/{}/rotate", t.sid)).is_empty());
}

#[test]
fn signed_out_on_another_device_this_computer_forgets_the_link_and_says_so_once() {
    let account = KeyPair::generate();
    let t = three("signed-out");
    in_account(&t, 1, account_record("listener_one", &t.sid, 1, &account));
    let base = core(&t.dir, &t.standin, true, None, "http://127.0.0.1:9");
    assert_eq!(t.phone.call(&t.standin, "DELETE", &format!("/spaces/{}/devices/{}", t.sid, t.me.id), None).0, 204);
    let (_, view) = post(&base, "/api/link/refresh", json!({}));
    assert_eq!((view["linked"].clone(), view["notice"].clone()), (json!(false), json!(SIGNED_OUT)), "{view}");
    let (_, view) = post(&base, "/api/link/notice/seen", json!({}));
    assert_eq!(view["notice"], Value::Null);
    assert_eq!(get(&base, "/api/link").1["notice"], Value::Null);
}

#[test]
fn the_service_s_answers_come_through_http_with_their_status_and_headers() {
    let t = three("http");
    let sync = t.standin.serve_http();
    let base = core_over_http(&t.dir, &sync);
    let (_, view) = post(&base, "/api/link/refresh", json!({}));
    assert_eq!(names(&view), vec!["Test phone", "Stash on test", "Test browser"]);
    // Refused: the code is read from the body.
    t.standin.queue("GET", &format!("/spaces/{}", t.sid), 429, "rate_limited", json!({}));
    let (_, view) = post(&base, "/api/link/refresh", json!({}));
    assert_eq!(view["problem"], "Too many tries. Try again in a few minutes.", "{view}");
    // A removal and its rotation, over HTTP: a DELETE without a body and a POST with one.
    let (_, view) = post(&base, "/api/link/remove", json!({ "id": t.web.id }));
    assert_eq!(view["problem"], Value::Null, "{view}");
    assert_eq!(t.standin.space(&t.sid).epoch, 2);
    let call = &t.standin.calls("POST", &format!("/spaces/{}/rotate", t.sid))[0];
    assert_eq!(call.auth.as_deref(), Some(format!("Stash-Device {}:{}", t.me.id, t.me.token).as_str()));
}

#[test]
fn the_remote_carries_on_across_a_rotation() {
    let Some(engine) = engine() else {
        eprintln!("SKIPPED the remote across a rotation: no libmpv found");
        return;
    };
    let t = three("remote");
    let live = t.standin.serve_live();
    let base = core(&t.dir, &t.standin, true, Some(engine), &live);
    let mut phone = LiveClient::connect(&live, &t.sid, &t.phone);
    assert!(phone.wait_for(Duration::from_secs(5), |f| f["t"] == "ready").is_some());

    // The computer connects and says what it plays, sealed under the key of epoch 1.
    let me = t.me.id.clone();
    let state = |f: &Value| f["t"] == "state" && f["from"] == me.as_str();
    let first = phone.wait_for(Duration::from_secs(20), state).expect("a state from the computer");
    let env: Envelope = serde_json::from_value(first["env"].clone()).unwrap();
    assert_eq!(env.e, 1);
    let doc = open(&data_key(&t.k1, &t.sid), &t.sid, &place::remote(&t.me.id), &env).unwrap();
    let session = doc["sid"].as_str().unwrap().to_string();

    // The browser is signed out here: the computer rotates, and its socket hears the new epoch and carries on.
    let (_, view) = post(&base, "/api/link/remove", json!({ "id": t.web.id }));
    assert_eq!(view["problem"], Value::Null, "{view}");
    assert!(phone.wait_for(Duration::from_secs(5), |f| f["t"] == "epoch" && f["epoch"] == 2).is_some());
    let (k2, _, _) = t.phone.take_key(&t.standin, &t.sid, &t.k1, 2).unwrap();

    // A command under the new key is taken, and the state that follows is sealed under it.
    let cmd = json!({ "kind": "stash-remote-cmd", "v": 1, "sid": session, "n": 1, "cmd": "volume", "volume": 0.37 });
    let env = seal(&data_key(&k2, &t.sid), &t.sid, 2, &place::remote_cmd(&t.phone.id, &t.me.id), &cmd).unwrap();
    phone.send(&json!({ "t": "cmd", "to": t.me.id, "env": env }));
    let mut volume = None;
    for _ in 0..40 {
        let Some(f) = phone.wait_for(Duration::from_secs(1), state) else { continue };
        let env: Envelope = serde_json::from_value(f["env"].clone()).unwrap();
        if env.e != 2 {
            continue;
        }
        let doc = open(&data_key(&k2, &t.sid), &t.sid, &place::remote(&t.me.id), &env).unwrap();
        if (doc["volume"].as_f64().unwrap() - 0.37).abs() < 0.001 {
            volume = Some(doc["volume"].clone());
            break;
        }
    }
    assert!(volume.is_some(), "a state under the new key with the phone's volume; seen: {:?}", phone.seen.iter().rev().take(5).collect::<Vec<_>>());
    assert_eq!(t.standin.live.sockets(&t.sid), 2, "the phone's and the computer's, still open");
}

/// A WAV of a second of silence, with no tags: the scan names it after the file.
fn silence(path: &Path) {
    let data: u32 = 44_100 * 4;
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

#[test]
fn a_link_kept_before_accounts_survives_the_move_into_the_sealed_file() {
    let t = three("moved");
    let base = core(&t.dir, &t.standin, true, None, "http://127.0.0.1:9");
    let (_, view) = post(&base, "/api/link/refresh", json!({}));
    assert_eq!(view["linked"], true);
    assert_eq!(names(&view), vec!["Test phone", "Stash on test", "Test browser"]);
    assert!(!t.dir.join("phone-link.json").exists(), "the plain file is gone");
    let sealed = std::fs::read(t.dir.join("stash-sync.dat")).unwrap();
    if cfg!(windows) {
        assert!(!sealed.windows(t.me.token.len()).any(|w| w == t.me.token.as_bytes()), "the token is sealed");
    }
    // The device is the one it was: the stand-in still takes its token.
    assert_eq!(t.standin.calls("GET", &format!("/spaces/{}", t.sid)).last().unwrap().auth.as_deref(), Some(t.me.auth().as_str()));
}

#[test]
fn a_sealed_file_that_does_not_open_here_is_signed_out_and_the_library_is_kept() {
    let dir = scratch("unopened");
    let songs = dir.join("songs");
    std::fs::create_dir_all(&songs).unwrap();
    silence(&songs.join("A quiet song.wav"));
    let db = dir.join("library.db");
    {
        let mut library = Library::open(&db).unwrap();
        stash_core::scan::scan_folder(&mut library, &songs, |_| {}).unwrap();
    }
    std::fs::write(dir.join("stash-sync.dat"), b"sealed for another Windows user").unwrap();
    let standin = Standin::new();
    let base = core(&dir, &standin, true, None, "http://127.0.0.1:9");
    let (_, view) = get(&base, "/api/link");
    assert_eq!(view["linked"], false);
    assert_eq!(view["inAccount"], false);
    assert_eq!(get(&base, "/api/counts").1["tracks"], 1, "the library is as it was");
    let aside: Vec<String> = std::fs::read_dir(&dir).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().to_string()).collect();
    assert!(aside.iter().any(|n| n.starts_with("stash-sync.unreadable-") && n.ends_with(".dat")), "set aside, not destroyed: {aside:?}");
    assert!(standin.world().calls.is_empty(), "nothing was asked of the service");
}

#[test]
fn only_a_device_the_space_lists_is_signed_out_never_this_computer_nor_a_path() {
    let t = three("remove-what");
    let base = core(&t.dir, &t.standin, true, None, "http://127.0.0.1:9");
    let (_, view) = post(&base, "/api/link/refresh", json!({}));
    assert_eq!(names(&view), vec!["Test phone", "Stash on test", "Test browser"]);
    // `me` is the service's word for the caller, and `..` would make another path: neither is a device's id.
    for id in ["me", "..", "../devices/me", "", "d_bad/../me"] {
        let (status, _) = post(&base, "/api/link/remove", json!({ "id": id }));
        assert_eq!(status, 400, "{id}");
    }
    // A well-formed id the space doesn't list: nothing is asked of the service, and the list is shown as it is.
    let (status, view) = post(&base, "/api/link/remove", json!({ "id": "d_NotInThisSpace0" }));
    assert_eq!((status, view["problem"].clone()), (200, Value::Null), "{view}");
    assert_eq!(names(&view), vec!["Test phone", "Stash on test", "Test browser"]);
    assert!(t.standin.world().calls.iter().all(|c| c.method != "DELETE"), "{:?}", t.standin.log());
    assert_eq!(view["linked"], true);
    // The browser it lists is signed out.
    let (_, view) = post(&base, "/api/link/remove", json!({ "id": t.web.id }));
    assert_eq!(names(&view), vec!["Test phone", "Stash on test"]);
}

#[test]
fn a_rename_sealed_under_a_key_a_rotation_just_replaced_is_sealed_again_under_the_new_one() {
    let t = three("rename-race");
    // The deployed Worker takes a label of any epoch.
    t.standin.world().label_any_epoch = true;
    let base = core(&t.dir, &t.standin, true, None, "http://127.0.0.1:9");
    let (_, view) = post(&base, "/api/link/refresh", json!({}));
    assert_eq!(view["problem"], Value::Null, "{view}");
    // The phone rotates; this computer hasn't read the space since, and renames itself under the key it holds (epoch 1).
    let k2 = t.phone.rotate(&t.standin, &t.sid, &t.k1);
    let (_, view) = post(&base, "/api/link/rename", json!({ "name": "Studio" }));
    assert_eq!(view["problem"], Value::Null, "{view}");
    // Its label ends under the space's key now (epoch 2), with the new name: every device trusts it.
    let sp = t.standin.space(&t.sid);
    assert_eq!(sp.epoch, 2);
    let env: Envelope = serde_json::from_value(sp.device(&t.me.id).unwrap().label_ct.clone()).unwrap();
    assert_eq!(env.e, 2, "the label stayed under the old key");
    assert_eq!(Peer::read_label_of(&t.standin, &t.sid, &t.me.id, &k2).unwrap().name, "Studio");
    assert_eq!(view["name"], "Studio");
}

#[test]
fn a_rename_is_sealed_under_the_space_s_key_as_it_is_now_never_over_a_good_label_with_a_stale_one() {
    let t = three("rename-settle");
    // The deployed Worker takes a label of any epoch: a stale one would replace the good label the rotation sealed.
    t.standin.world().label_any_epoch = true;
    let base = core(&t.dir, &t.standin, true, None, "http://127.0.0.1:9");
    let (_, view) = post(&base, "/api/link/refresh", json!({}));
    assert_eq!(view["problem"], Value::Null, "{view}");
    // The phone rotates (this computer's label sealed again under the new key); this computer hasn't read the space since.
    let k2 = t.phone.rotate(&t.standin, &t.sid, &t.k1);
    let (_, view) = post(&base, "/api/link/rename", json!({ "name": "Studio" }));
    assert_eq!(view["problem"], Value::Null, "{view}");
    // It caught up before it sealed: every label it wrote is of the key now, none of the one the rotation replaced.
    let epochs: Vec<Value> =
        t.standin.calls("PUT", &format!("/spaces/{}/devices/me/label", t.sid)).iter().map(|c| c.body["labelCt"]["e"].clone()).collect();
    assert_eq!(epochs, vec![json!(2)]);
    assert_eq!(Peer::read_label_of(&t.standin, &t.sid, &t.me.id, &k2).unwrap().name, "Studio");
}

#[test]
fn this_computer_s_own_label_left_under_an_older_key_is_sealed_again_when_the_list_is_read() {
    let t = three("own-stale");
    let base = core(&t.dir, &t.standin, true, None, "http://127.0.0.1:9");
    let k2 = t.phone.rotate(&t.standin, &t.sid, &t.k1);
    let (_, view) = post(&base, "/api/link/refresh", json!({}));
    assert_eq!(view["problem"], Value::Null, "{view}");
    // Its label as the service lists it is of the old key (a write a service took of any epoch): no device trusts it, and
    // the next rotation would remove this computer.
    t.standin.world().spaces.get_mut(&t.sid).unwrap().devices.iter_mut().find(|d| d.id == t.me.id).unwrap().label_ct =
        t.me.label_ct(&t.sid, 1, &t.k1);
    let (_, view) = post(&base, "/api/link/refresh", json!({}));
    assert_eq!(view["problem"], Value::Null, "{view}");
    let sp = t.standin.space(&t.sid);
    let env: Envelope = serde_json::from_value(sp.device(&t.me.id).unwrap().label_ct.clone()).unwrap();
    assert_eq!(env.e, 2, "left under the old key");
    assert_eq!(Peer::read_label_of(&t.standin, &t.sid, &t.me.id, &k2).unwrap().name, "Stash on test");
    // A label of the key now is left as it is: read again, nothing is written.
    let puts = t.standin.calls("PUT", &format!("/spaces/{}/devices/me/label", t.sid)).len();
    post(&base, "/api/link/refresh", json!({}));
    assert_eq!(t.standin.calls("PUT", &format!("/spaces/{}/devices/me/label", t.sid)).len(), puts);
}

#[test]
fn a_device_list_shown_after_a_removal_that_found_nothing_is_read_caught_up() {
    let t = three("shown-behind");
    let base = core(&t.dir, &t.standin, true, None, "http://127.0.0.1:9");
    post(&base, "/api/link/refresh", json!({}));
    // The phone rotates; this computer hasn't read the space since, and is asked to sign out a device that isn't listed.
    t.phone.rotate(&t.standin, &t.sid, &t.k1);
    let (status, view) = post(&base, "/api/link/remove", json!({ "id": "d_NotListedHere00" }));
    assert_eq!(status, 200);
    // Shown with the labels opened under the key now: no device "not verified" for a key this computer hadn't caught up with.
    assert_eq!(names(&view), vec!["Test phone", "Stash on test", "Test browser"]);
    assert!(view["devices"].as_array().unwrap().iter().all(|d| d["status"] == "ok"), "{view}");
}

#[test]
fn a_device_the_service_lists_under_an_id_that_is_no_device_s_is_never_asked_to_be_removed() {
    let t = three("odd-id");
    let base = core(&t.dir, &t.standin, true, None, "http://127.0.0.1:9");
    post(&base, "/api/link/refresh", json!({}));
    // The service lists a device whose id is "me" (no device's: the service's word for the caller), and a rotation is due.
    {
        let mut w = t.standin.world();
        let time = w.time;
        let sp = w.spaces.get_mut(&t.sid).unwrap();
        let mut odd = Peer::new("web", "Odd").dev(&t.sid, 1, &t.k1, time);
        odd.id = "me".into();
        sp.devices.push(odd);
        sp.rotation_due = true;
    }
    let (_, view) = post(&base, "/api/link/refresh", json!({}));
    // Its id never went into a path (this computer didn't remove itself), and no rotation went from that list.
    assert!(t.standin.calls("DELETE", &format!("/spaces/{}/devices/me", t.sid)).is_empty());
    assert!(t.standin.space(&t.sid).device(&t.me.id).is_some(), "this computer removed itself");
    assert!(t.standin.calls("POST", &format!("/spaces/{}/rotate", t.sid)).is_empty());
    assert_eq!(view["problem"], "Something went wrong. Try again.", "{view}");
}

#[test]
fn a_device_signed_out_here_that_the_service_still_lists_is_never_sealed_the_new_key() {
    let t = three("relisted-before");
    let base = core(&t.dir, &t.standin, true, None, "http://127.0.0.1:9");
    post(&base, "/api/link/refresh", json!({}));
    // The browser is signed out; while the answer is on its way, the service lists it again (its label still of the key now).
    let delete = format!("/spaces/{}/devices/{}", t.sid, t.web.id);
    t.standin.world().slow.push(("DELETE".into(), delete.clone(), 1_000));
    let removing = {
        let base = base.clone();
        let id = t.web.id.clone();
        std::thread::spawn(move || post(&base, "/api/link/remove", json!({ "id": id })))
    };
    std::thread::sleep(Duration::from_millis(400));
    {
        let mut w = t.standin.world();
        w.slow.retain(|(_, p, _)| *p != delete);
        let time = w.time;
        let sp = w.spaces.get_mut(&t.sid).unwrap();
        assert!(sp.device(&t.web.id).is_none(), "the delete landed");
        sp.devices.push(t.web.dev(&t.sid, 1, &t.k1, time));
    }
    let (_, view) = removing.join().unwrap();
    assert_eq!(view["problem"], Value::Null, "{view}");
    // The key moved on without it: no envelope of the new key for the device signed out here.
    let sp = t.standin.space(&t.sid);
    assert_eq!((sp.epoch, sp.rotation_due), (2, false));
    assert!(!sp.envelopes.contains_key(&(t.web.id.clone(), 2)), "the device signed out here was sealed the new key");
    assert!(sp.device(&t.web.id).is_none());
}
