//! A test core on a scratch library against the stand-in, and the window's calls to it.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Once};
use std::time::Duration;

use serde_json::Value;
use stash_core::Library;
use stash_core::link::account::{VaultKind, account_key_from_pkcs8, derive_password, open_vault, read_kdf};
use stash_core::link::keys::KeyPair;
use stashd::serve::{Core, Options};

use super::{Standin, Via};

/// Argon2id as cheap as the server allows (32 MiB, 2 passes): tests make many keys.
pub const KDF_SMALL: (u32, u32, u32) = (32 * 1024, 2, 1);

pub fn quiet() {
    static ONCE: Once = Once::new();
    // A core run on a test library never looks at a real phone, and never asks the system's key store (on a Mac the
    // Keychain, which stops a test at a prompt nobody answers): set before any core starts.
    ONCE.call_once(|| unsafe {
        std::env::set_var("STASH_NO_PHONE", "1");
        std::env::set_var("STASH_SEAL_STORE", "file");
    });
}

/// The cores the test on this thread started. They stop when the test ends (its thread ends, passed or failed): a
/// core holds some thirty threads, and a Mac gives one program about two thousand, fewer than a run of every test in a
/// file would hold if each core ran to the end of the run.
struct Started(Vec<Arc<AtomicBool>>);

impl Drop for Started {
    fn drop(&mut self) {
        for stop in &self.0 {
            stop.store(true, Ordering::Relaxed);
        }
    }
}

thread_local! {
    static STARTED: RefCell<Started> = const { RefCell::new(Started(Vec::new())) };
}

/// Runs `core` on a thread of its own until the test that started it ends.
fn start(core: Core) {
    STARTED.with(|started| started.borrow_mut().0.push(core.stopper()));
    std::thread::spawn(move || core.run());
}

/// A scratch folder for one test (its library, its downloads folder `Music`, and what the core keeps beside the library).
pub fn scratch(group: &str, name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("stash-{group}-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Music")).unwrap();
    dir
}

/// A core on the scratch library in `dir`, calling `standin` for the sync service, with accounts on, the smallest Argon2id
/// and no player. Its address.
pub fn core(dir: &Path, standin: &Arc<Standin>) -> String {
    core_at(dir, standin, "http://127.0.0.1:9", None)
}

/// A core as [`core`], its sync service's address `base`: the stand-in's live socket ([`Standin::serve_live`]) for a test
/// of what the socket carries; anything else and the socket never connects. The socket also needs a player: `mpv`, libmpv
/// (silent).
pub fn core_at(dir: &Path, standin: &Arc<Standin>, base: &str, mpv: Option<PathBuf>) -> String {
    quiet();
    standin.world().accounts.kdf_default = KDF_SMALL;
    let db = dir.join("library.db");
    Library::open(&db).unwrap().set_setting("downloads.folder", &dir.join("Music").to_string_lossy()).unwrap();
    let audio = mpv.is_some().then_some(stash_core::audio::Output::Silent);
    let core = Core::bind(Options { db, ui: None, port: 0, bench_out: None, audio, mpv, play_counts_between_seconds: None })
        .unwrap()
        .with_sync_transport(Arc::new(Via(Arc::clone(standin))), base)
        .with_accounts(true)
        .with_account_kdf(KDF_SMALL.0, KDF_SMALL.1, KDF_SMALL.2);
    let base = format!("http://127.0.0.1:{}", core.port());
    start(core);
    base
}

/// [`core`] with mirrored batches cut at `part_bytes`.
pub fn core_cut(dir: &Path, standin: &Arc<Standin>, part_bytes: usize) -> String {
    quiet();
    standin.world().accounts.kdf_default = KDF_SMALL;
    let db = dir.join("library.db");
    Library::open(&db).unwrap().set_setting("downloads.folder", &dir.join("Music").to_string_lossy()).unwrap();
    let core = Core::bind(Options { db, ui: None, port: 0, bench_out: None, audio: None, mpv: None, play_counts_between_seconds: None })
        .unwrap()
        .with_sync_transport(Arc::new(Via(Arc::clone(standin))), "http://127.0.0.1:9")
        .with_accounts(true)
        .with_account_kdf(KDF_SMALL.0, KDF_SMALL.1, KDF_SMALL.2)
        .with_mirror_part_bytes(part_bytes);
    let base = format!("http://127.0.0.1:{}", core.port());
    start(core);
    base
}

/// [`core`] whose delete of a playlist it holds alone waits `ms` between asking and deleting (a mirror run comes between).
pub fn core_pausing_deletes(dir: &Path, standin: &Arc<Standin>, ms: u64) -> String {
    quiet();
    standin.world().accounts.kdf_default = KDF_SMALL;
    let db = dir.join("library.db");
    Library::open(&db).unwrap().set_setting("downloads.folder", &dir.join("Music").to_string_lossy()).unwrap();
    let core = Core::bind(Options { db, ui: None, port: 0, bench_out: None, audio: None, mpv: None, play_counts_between_seconds: None })
        .unwrap()
        .with_sync_transport(Arc::new(Via(Arc::clone(standin))), "http://127.0.0.1:9")
        .with_accounts(true)
        .with_account_kdf(KDF_SMALL.0, KDF_SMALL.1, KDF_SMALL.2)
        .with_mirror_delete_pause(ms);
    let base = format!("http://127.0.0.1:{}", core.port());
    start(core);
    base
}

/// [`core`] whose "Save as a file" of a recovery code writes to `file`, with no save dialog.
pub fn core_saving_code_to(dir: &Path, standin: &Arc<Standin>, file: &Path) -> String {
    quiet();
    standin.world().accounts.kdf_default = KDF_SMALL;
    let db = dir.join("library.db");
    Library::open(&db).unwrap().set_setting("downloads.folder", &dir.join("Music").to_string_lossy()).unwrap();
    let core = Core::bind(Options { db, ui: None, port: 0, bench_out: None, audio: None, mpv: None, play_counts_between_seconds: None })
        .unwrap()
        .with_sync_transport(Arc::new(Via(Arc::clone(standin))), "http://127.0.0.1:9")
        .with_accounts(true)
        .with_account_kdf(KDF_SMALL.0, KDF_SMALL.1, KDF_SMALL.2)
        .with_recovery_file_at(file.to_path_buf());
    let base = format!("http://127.0.0.1:{}", core.port());
    start(core);
    base
}

/// A core with accounts off.
pub fn core_without_accounts(dir: &Path, standin: &Arc<Standin>) -> String {
    quiet();
    let db = dir.join("library.db");
    Library::open(&db).unwrap().set_setting("downloads.folder", &dir.join("Music").to_string_lossy()).unwrap();
    let core = Core::bind(Options { db, ui: None, port: 0, bench_out: None, audio: None, mpv: None, play_counts_between_seconds: None })
        .unwrap()
        .with_sync_transport(Arc::new(Via(Arc::clone(standin))), "http://127.0.0.1:9")
        .with_accounts(false);
    let base = format!("http://127.0.0.1:{}", core.port());
    start(core);
    base
}

fn agent(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder().http_status_as_error(false).timeout_global(Some(timeout)).build().into()
}

fn read(mut r: ureq::http::Response<ureq::Body>) -> (u16, Value) {
    let status = r.status().as_u16();
    (status, serde_json::from_str(&r.body_mut().read_to_string().unwrap_or_default()).unwrap_or(Value::Null))
}

pub fn get(base: &str, path: &str) -> (u16, Value) {
    read(agent(Duration::from_secs(60)).get(format!("{base}{path}")).call().unwrap())
}

pub fn post(base: &str, path: &str, body: Value) -> (u16, Value) {
    read(agent(Duration::from_secs(60)).post(format!("{base}{path}")).header("content-type", "application/json").send(body.to_string()).unwrap())
}

/// A post the window gives up on after `ms` (it closed, or navigated away): whatever came back, if anything.
pub fn post_and_leave(base: &str, path: &str, body: Value, ms: u64) -> Option<(u16, Value)> {
    agent(Duration::from_millis(ms))
        .post(format!("{base}{path}"))
        .header("content-type", "application/json")
        .send(body.to_string())
        .ok()
        .map(read)
}

/// The account's key pair, as another device that knows the password would open it from the stand-in's vault.
pub fn account_key(standin: &Standin, name: &str, password: &str) -> KeyPair {
    let a = standin.world().accounts.by_name.get(name).cloned().expect("an account");
    let kdf = read_kdf(&a.kdf).unwrap();
    let keys = derive_password(password, &kdf).unwrap();
    account_key_from_pkcs8(&open_vault(&keys.wrap_key, &a.vault_pw, name, VaultKind::Password).unwrap()).unwrap()
}
