//! A start at which the system's key store doesn't answer (a keyring that stayed locked, a Keychain question refused): nothing
//! sealed opens in that run, so this computer isn't signed in, its phones don't get in and the extensions stay shut. None of it
//! is set aside, made anew or written over, and the next start has all of it back. The store's silence is a switch of
//! `stash_core::secrets` here; the system's real one not answering is in stash-core's `tests/key_store.rs`.

mod standin;

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use serde_json::{Value, json};
use stash_core::Library;
use stash_core::secrets::{NO_ANSWER, silence};
use stashd::serve::{Core, Options};

use standin::harness::{KDF_SMALL, get, post, quiet, scratch};
use standin::{Standin, Via};

const PASSWORD: &str = "tulip-lantern-42";

/// The switch is the whole program's: one test at a time, and the store answers again when it ends, passed or failed.
struct Alone(#[allow(dead_code)] MutexGuard<'static, ()>);

impl Drop for Alone {
    fn drop(&mut self) {
        silence(false);
    }
}

fn alone() -> Alone {
    static ONE: Mutex<()> = Mutex::new(());
    Alone(ONE.lock().unwrap_or_else(|e| e.into_inner()))
}

/// A core on the library in `dir`, from one start of the app to its end.
struct Running {
    base: String,
    stop: Arc<AtomicBool>,
    thread: std::thread::JoinHandle<()>,
}

fn start(dir: &Path, standin: &Arc<Standin>) -> Running {
    quiet();
    standin.world().accounts.kdf_default = KDF_SMALL;
    let db = dir.join("library.db");
    Library::open(&db).unwrap().set_setting("downloads.folder", &dir.join("Music").to_string_lossy()).unwrap();
    let core = Core::bind(Options { db, ui: None, port: 0, bench_out: None, audio: None, mpv: None, play_counts_between_seconds: None })
        .unwrap()
        .with_sync_transport(Arc::new(Via(Arc::clone(standin))), "http://127.0.0.1:9")
        .with_accounts(true)
        .with_account_kdf(KDF_SMALL.0, KDF_SMALL.1, KDF_SMALL.2);
    let base = format!("http://127.0.0.1:{}", core.port());
    let stop = core.stopper();
    Running { base, stop, thread: std::thread::spawn(move || core.run().unwrap()) }
}

impl Running {
    fn end(self) {
        self.stop.store(true, Ordering::Relaxed);
        self.thread.join().unwrap();
    }
}

/// Everything sealed that `dir` keeps, as it lies there: the library's logins, and the file of the link and the account.
fn sealed_in(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let library = rusqlite::Connection::open(dir.join("library.db")).unwrap();
    let mut all = vec![("stash-sync.dat".to_string(), std::fs::read(dir.join("stash-sync.dat")).unwrap())];
    for of in [
        "SELECT key, value FROM settings WHERE value LIKE 'sealed:%' ORDER BY key",
        "SELECT 'scrobbling ' || id, token FROM scrobble_targets",
        "SELECT 'cloud ' || id, token FROM cloud_accounts",
        "SELECT 'add-on ' || id, link FROM addons",
    ] {
        let mut rows = library.prepare(of).unwrap();
        let rows = rows.query_map([], |r| Ok((r.get(0)?, r.get::<_, String>(1)?.into_bytes()))).unwrap();
        all.extend(rows.map(Result::unwrap));
    }
    all
}

/// The files in `dir` whose names start so.
fn named(dir: &Path, prefix: &str) -> Vec<Vec<u8>> {
    let files = std::fs::read_dir(dir).unwrap().flatten();
    files.filter(|e| e.file_name().to_string_lossy().starts_with(prefix)).map(|e| std::fs::read(e.path()).unwrap()).collect()
}

fn sign_in(core: &Running, password: &str) -> (u16, Value) {
    post(&core.base, "/api/account/signin", json!({ "name": "listener_one", "password": password }))
}

fn create(core: &Running) {
    let (status, view) = post(&core.base, "/api/account/create", json!({ "name": "listener_one", "password": PASSWORD, "share": true }));
    assert_eq!((status, view["signedIn"].clone()), (200, json!(true)), "{view}");
}

#[test]
fn a_start_the_key_store_does_not_answer_at_loses_no_sign_in_and_no_key() {
    let _alone = alone();
    let (dir, standin) = (scratch("key-store", "silent"), Standin::new());
    let db = dir.join("library.db");
    // A computer in use: signed in to a Stash, in Community, sharing with a phone, with extensions and services of its own.
    let core = start(&dir, &standin);
    create(&core);
    let (_, community) = post(&core.base, "/api/community/join", json!({}));
    let (_, phones) = post(&core.base, "/api/lan/devices", json!({ "name": "Test phone" }));
    assert!(community["key"].is_string() && phones["devices"][0]["password"].is_string(), "{community} {phones}");
    core.end();
    let (brainz, drive) = {
        let mut library = Library::open(&db).unwrap();
        for key in ["youtube.login", "supporter.token", "away.key", "stash.tidal.pass", "tidal.found"] {
            library.set_setting(key, &format!("SECRET-{key}")).unwrap();
        }
        library.save_addon("a", "https://add.on/SECRET-link/manifest.json", "{}").unwrap();
        (
            library.add_scrobble_target("listenbrainz", "http://127.0.0.1:9", "SECRET-brainz", None, 1).unwrap(),
            library.keep_cloud_account(stash_core::cloud::Kind::Dropbox, "r", "Me", None, "SECRET-cloud", 1).unwrap(),
        )
    };
    let before = sealed_in(&dir);
    let names: Vec<&str> = before.iter().map(|(name, _)| name.as_str()).collect();
    assert!(["community.key", "lan.devices", "mornye.seal"].iter().all(|key| names.contains(key)), "{names:?}");

    silence(true);
    let core = start(&dir, &standin);
    let (_, link) = get(&core.base, "/api/link");
    assert_eq!((link["linked"].clone(), link["problem"].clone()), (json!(false), json!(NO_ANSWER)));
    assert_eq!(get(&core.base, "/api/account").1["signedIn"], false);
    // What is made the first time it is needed isn't made anew in place of the one there is, and the listener reads why.
    for (path, body) in [("/api/community/join", json!({})), ("/api/lan/devices", json!({ "name": "Another phone" }))] {
        let (status, answer) = post(&core.base, path, body);
        assert_eq!((status, answer["error"]["message"].clone()), (400, json!(NO_ANSWER)), "{path}: {answer}");
    }
    let (status, answer) = get(&core.base, "/api/mornye");
    assert_eq!((status, answer["error"]["message"].clone()), (400, json!(NO_ANSWER)), "{answer}");
    // Sharing's other settings are written without its devices.
    let (status, sharing) = post(&core.base, "/api/lan", json!({ "port": 4748 }));
    assert_eq!((status, sharing["port"].clone(), sharing["trouble"].clone()), (200, json!(4748), json!(NO_ANSWER)), "{sharing}");
    // A sign-in that comes to nothing doesn't go over the one there is.
    assert_eq!(sign_in(&core, "not-the-password-9").0, 400);
    core.end();
    {
        // An empty token would be refused by the service, and one that is gone mean "sign in again".
        let mut library = Library::open(&db).unwrap();
        assert!(library.setting("youtube.login").is_err());
        assert!(library.scrobble_token(brainz).is_err() && library.cloud_token(drive).is_err());
        assert_eq!(library.addons().unwrap()[0].link, "", "the add-ons are still listed");
        assert!(!library.replace_addon("a", "", "{}", "https://add.on/another", "{}").unwrap());
    }
    assert!(sealed_in(&dir) == before, "written over");
    assert!(named(&dir, "stash-sync.unreadable").is_empty() && named(&dir, "stash-sync.replaced").is_empty(), "set aside");

    // The next start: the store answers, and everything is as it was.
    silence(false);
    let core = start(&dir, &standin);
    let (_, account) = get(&core.base, "/api/account");
    assert_eq!((account["signedIn"].clone(), account["name"].clone()), (json!(true), json!("listener_one")), "{account}");
    assert_eq!(get(&core.base, "/api/link").1["problem"], Value::Null);
    assert_eq!(get(&core.base, "/api/community").1["key"], community["key"]);
    let (_, sharing) = get(&core.base, "/api/lan");
    assert_eq!((sharing["devices"].clone(), sharing["trouble"].clone()), (phones["devices"].clone(), Value::Null));
    core.end();
    let library = Library::open(&db).unwrap();
    assert_eq!(library.scrobble_token(brainz).unwrap().unwrap().2, "SECRET-brainz");
    assert_eq!(library.cloud_token(drive).unwrap().as_deref(), Some("SECRET-cloud"));
    assert_eq!(library.setting("away.key").unwrap().as_deref(), Some("SECRET-away.key"));
    drop(library);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn signing_in_again_at_such_a_start_goes_over_the_old_sign_in_which_is_copied_aside_first() {
    let _alone = alone();
    let (dir, standin) = (scratch("key-store", "again"), Standin::new());
    let core = start(&dir, &standin);
    create(&core);
    core.end();
    let old = std::fs::read(dir.join("stash-sync.dat")).unwrap();

    silence(true);
    let core = start(&dir, &standin);
    let (status, view) = sign_in(&core, PASSWORD);
    assert_eq!((status, view["signedIn"].clone()), (200, json!(true)), "{view}");
    assert!(named(&dir, "stash-sync.replaced") == [old], "the old sign-in is kept aside, once and whole");
    // From here it is a sign-in like any other: what changes is written, and nothing more is set aside.
    let (status, link) = post(&core.base, "/api/link/rename", json!({ "name": "Renamed" }));
    assert_eq!((status, link["name"].clone(), link["problem"].clone()), (200, json!("Renamed"), Value::Null), "{link}");
    core.end();
    assert_eq!(named(&dir, "stash-sync.replaced").len(), 1);

    silence(false);
    let core = start(&dir, &standin);
    assert_eq!(get(&core.base, "/api/account").1["signedIn"], true);
    assert_eq!(get(&core.base, "/api/link").1["name"], "Renamed");
    core.end();
    let _ = std::fs::remove_dir_all(&dir);
}
