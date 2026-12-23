//! "Your phone": linking Stash on this computer with the Stash app on the listener's phone (`stash_core::link`), so the phone
//! can be the remote for what this computer plays. This computer shows a QR code, the phone scans it, both show the same six
//! digits, the listener clicks Link here, and this computer joins the phone's space on the sync service. With Stash accounts
//! ([`crate::account`]) the same space is the account's, and this computer manages its devices: it signs another device out,
//! renames itself, and rotates the space key (sync-v1 §3.5) when one is due, sealed to the account too.
//!
//! What this computer keeps (beside the library, never in it): its device id, token and P-256 key, its name, the space it is
//! in (id, keys by epoch, the other devices' names and pinned keys), and the account it is signed in to.
//!
//! - `GET /api/link`: linked or not, the devices of the space, and the pairing's step.
//! - `POST /api/link/pair`: shows a code (a new one each time). `POST /api/link/pair/stop`: stops showing it.
//! - `POST /api/link/confirm`: the six digits match: link. `POST /api/link/cancel`: they don't: a new code.
//! - `POST /api/link/refresh`: reads the devices again (and rotates when due). `POST /api/link/unlink`: leaves the space.
//! - With accounts: `POST /api/link/rename { name }` (this computer), `POST /api/link/remove { id }` (another device).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, RwLock};
use std::time::Duration;

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use stash_core::link::crypto::{CryptoError, Envelope, b64u, data_key, open, place, random_bytes, seal, token_hash, unb64};
use stash_core::link::keys::{
    KeyPair, Label, MAX_LABEL, is_device_id, label_doc, open_key_envelope, pair_code, pair_key, pair_label_key, plain_name,
    qr_link, read_label, read_pair_answer, seal_key_envelope, sorted_ids,
};
pub(crate) use stash_core::link::transport::Refused;
use stash_core::link::transport::{SyncAnswer, SyncClient, SyncError, SyncRequest, Transport, Unreached};
use tiny_http::{Method, Request};
use zeroize::Zeroizing;

use crate::account::{self, AccountInfo, AccountRecord};
use crate::serve::{Reply, State, reply_json};

/// The sync service, unless `STASH_SYNC_URL` points a test or a local run at another.
const SYNC_SERVICE: &str = "https://sync.stashfm.app";
/// A code is renewed this many times while shown, then waits for "New code".
const MAX_RENEWALS: u32 = 3;
/// How long this computer waits for the phone to let it in after the listener clicked Link.
const JOIN_WAIT: Duration = Duration::from_secs(60);
/// What this computer keeps of the sync service, sealed (see `stash_core::secrets`), beside the library.
pub(crate) const SEALED_FILE: &str = "stash-sync.dat";
/// What builds before accounts kept, in plain JSON: read once, sealed into [`SEALED_FILE`], then deleted.
pub(crate) const PLAIN_FILE: &str = "phone-link.json";
/// Where a sealed file that doesn't open here is moved aside, `stash-sync.unreadable-<ms>.dat`: a new name each time, so no copy
/// set aside earlier is ever replaced (nothing is destroyed; signing in again brings everything back).
const UNREADABLE_PREFIX: &str = "stash-sync.unreadable";
/// Where a sealed file is copied before a newer plain file (a build before accounts ran since) is sealed over it, or a new
/// sign-in where the key store didn't answer, `stash-sync.replaced-<ms>.dat`: what it kept (an account's keys among it) is
/// never destroyed.
const REPLACED_PREFIX: &str = "stash-sync.replaced";
/// Attempts at a write that a rotation or a key walk can make stale.
const ATTEMPTS: usize = 4;
/// Space keys kept: every epoch whose data may still be unread here (a sign-in's older envelopes, a log or snapshot not
/// yet compacted under a newer key), at most this many, newest first.
pub(crate) const KEPT_EPOCHS: usize = 32;
/// A rotation is due in an account's space and this computer doesn't hold the account's current key (D20).
pub(crate) const FINISH_HERE: &str = "Sign in to your Stash on this computer to finish.";
/// Another device was signed out, and this computer can't make the rotation that finishes it.
pub(crate) const OTHER_FINISHES: &str = "Another device finishes signing it out.";
/// What this computer says once when its account's link ended and it didn't end it itself.
pub(crate) const SIGNED_OUT: &str = "You were signed out of your Stash on this computer.";
/// What it says once when its own sign-out finished after its answer was lost.
pub(crate) const OWN_SIGN_OUT: &str = "Signed out of this computer.";
/// What it says once when an account route confirmed its own deletion of the account landed, after its answer was lost.
pub(crate) const OWN_DELETE: &str = "Your Stash account is deleted.";
/// What it says once when it asked to delete the account, heard no answer, and its link ended before an account route could say
/// whether the deletion landed: `401 revoked` answers alike for a space that went with its account and a computer another device
/// signed out, so only what is sure is said.
pub(crate) const OWN_DELETE_UNSURE: &str = "Signed out of this computer. Your Stash may have been deleted.";

/// This computer ending its own link: its sign-out, or the account's deletion.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum OwnEnding {
    SignOut,
    Delete,
    /// Only as the ending said ([`Kept::ended`]): it asked to delete the account, and the link ended before an account route
    /// could confirm it ([`OWN_DELETE_UNSURE`]).
    DeleteUnsure,
}

// ------------------------------------------------------------------------------------------------ what is kept

/// This computer as a device of the sync service.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Device {
    pub(crate) id: String,
    /// 32 random bytes, base64url: what proves this device to the server.
    pub(crate) token: String,
    /// The P-256 key's 32-byte secret, base64url.
    secret: String,
    #[serde(rename = "pub")]
    pub(crate) public: String,
    pub(crate) name: String,
}

impl Device {
    pub(crate) fn new(name: String) -> Device {
        const ALNUM: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
        // `d_` + 16 of A–Z a–z 0–9, unbiased: bytes from 248 on are drawn again (the web's `newDeviceId`).
        let mut id = String::from("d_");
        while id.len() < 18 {
            for b in random_bytes(32) {
                if b < 248 && id.len() < 18 {
                    id.push(ALNUM[b as usize % ALNUM.len()] as char);
                }
            }
        }
        let key = KeyPair::generate();
        Device {
            id,
            token: b64u(&random_bytes(32)),
            secret: b64u(&key.secret_bytes()),
            public: b64u(&key.public),
            name,
        }
    }
    pub(crate) fn key(&self) -> Option<KeyPair> {
        KeyPair::from_secret(&unb64(&self.secret).ok()?).ok()
    }
    pub(crate) fn pub_bytes(&self) -> Vec<u8> {
        unb64(&self.public).unwrap_or_default()
    }
    pub(crate) fn auth(&self) -> String {
        format!("Stash-Device {}:{}", self.id, self.token)
    }
    pub(crate) fn label(&self) -> Label {
        Label { name: self.name.clone(), kind: "desktop".into(), device_id: self.id.clone(), public: self.pub_bytes() }
    }
    pub(crate) fn token_hash(&self) -> String {
        token_hash(&unb64(&self.token).unwrap_or_default())
    }
    fn record(&self, label_ct: &Envelope) -> Value {
        json!({ "id": self.id, "tokenHash": self.token_hash(), "pub": self.public, "labelCt": label_ct })
    }
    /// Its label sealed under the space key `k` of `epoch`.
    pub(crate) fn label_ct(&self, space_id: &str, epoch: i64, k: &[u8]) -> Result<Envelope> {
        Ok(seal(&data_key(k, space_id), space_id, epoch, &place::label(&self.id), &label_doc(&self.label()))?)
    }
    pub(crate) fn roster_entry(&self) -> RosterEntry {
        RosterEntry { kind: "desktop".into(), name: self.name.clone(), public: self.public.clone() }
    }
}

/// Another device of the space, as this computer verified it from its sealed label.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct RosterEntry {
    #[serde(rename = "type")]
    pub(crate) kind: String,
    pub(crate) name: String,
    #[serde(rename = "pub")]
    pub(crate) public: String,
}

/// The space this computer is in.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Space {
    pub(crate) id: String,
    pub(crate) epoch: i64,
    /// The space key of each epoch still needed, base64url (at most [`KEPT_EPOCHS`]).
    pub(crate) keys: BTreeMap<i64, String>,
    pub(crate) roster: BTreeMap<String, RosterEntry>,
    pub(crate) linked_at: i64,
    /// Only between an account sign-in and the first read of the device list: the members the account's key envelope named
    /// (its proof covers them) and this computer. The mirror asks it who is in the space while the roster holds this computer
    /// alone (the likes wait, sync-v1 §11.6). Gone once the labels were read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) members: Option<Vec<String>>,
    /// What the space said of its account when its device list was last read (with accounts on): None, no account then (or
    /// not read yet). Kept, so the window knows it as the core starts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) account: Option<AccountInfo>,
    /// The devices this computer signed out, each with the epoch it was signed out at, until a rotation lands past it: never
    /// sealed a new key meanwhile, even while the service still lists one (its label is still of the key then).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) removed: BTreeMap<String, i64>,
}

impl Space {
    pub(crate) fn new(id: &str, epoch: i64, keys: &BTreeMap<i64, Vec<u8>>, me: &Device) -> Space {
        Space {
            id: id.to_string(),
            epoch,
            keys: keys.iter().map(|(e, k)| (*e, b64u(k))).collect(),
            roster: BTreeMap::from([(me.id.clone(), me.roster_entry())]),
            linked_at: now_ms(),
            members: None,
            account: None,
            removed: BTreeMap::new(),
        }
    }
    /// The space key of `epoch`.
    pub(crate) fn key_at(&self, epoch: i64) -> Option<Zeroizing<Vec<u8>>> {
        unb64(self.keys.get(&epoch)?).ok().map(Zeroizing::new)
    }
    /// The data key of the current epoch.
    pub(crate) fn data_key(&self) -> Option<Zeroizing<Vec<u8>>> {
        self.data_key_at(self.epoch)
    }
    pub(crate) fn data_key_at(&self, epoch: i64) -> Option<Zeroizing<Vec<u8>>> {
        Some(data_key(&self.key_at(epoch)?, &self.id))
    }
    /// At most [`KEPT_EPOCHS`] keys, the newest.
    fn trim_keys(&mut self) {
        while self.keys.len() > KEPT_EPOCHS {
            let oldest = *self.keys.keys().next().expect("not empty");
            self.keys.remove(&oldest);
        }
    }

    /// The keys of epochs before `epoch` go (never the current one's): nothing still to be read is sealed under them.
    fn drop_keys_before(&mut self, epoch: i64) -> bool {
        let floor = epoch.min(self.epoch);
        let before = self.keys.len();
        self.keys.retain(|e, _| *e >= floor);
        self.keys.len() != before
    }
}

/// Everything this computer keeps of the sync service: written in one go, so a space and an account are stored together.
#[derive(Clone, Default, Serialize, Deserialize)]
pub(crate) struct Kept {
    pub(crate) device: Option<Device>,
    pub(crate) space: Option<Space>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) account: Option<AccountRecord>,
    /// [`SIGNED_OUT`] is to be said, once.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) signed_out: bool,
    /// This computer asked to end its own link and heard no answer yet: when the link ends before one comes, that ending is
    /// its own, said as such (never "signed out" by another device). Gone once the link ends, or once it is known the request
    /// never landed: for a sign-out, a read of the space as its member; for a deletion, an account route saying the account is
    /// there ([`Link::member_read_locked`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) ending: Option<OwnEnding>,
    /// Its own ending, finished after its answer was lost: said once instead of [`SIGNED_OUT`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) ended: Option<OwnEnding>,
}

// ------------------------------------------------------------------------------------------------ what the window sees

#[derive(Clone, Serialize)]
#[serde(tag = "step", rename_all = "camelCase")]
enum PairStep {
    Idle,
    Opening,
    /// The QR's link, and when the code runs out (this computer's clock, ms).
    #[serde(rename_all = "camelCase")]
    Code { link: String, expires_at: i64, renewals: u32 },
    /// The code ran out too often: "New code".
    Stale,
    /// The phone answered: the six digits, and the phone's name.
    #[serde(rename_all = "camelCase")]
    Confirm { code: String, phone_name: String },
    #[serde(rename_all = "camelCase")]
    Linking { phone_name: String },
    #[serde(rename_all = "camelCase")]
    Done { phone_name: String },
    Error { message: String },
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
enum Status {
    Ok,
    /// No label this computer could open yet.
    Unverified,
    KeyChanged,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DeviceView {
    pub(crate) id: String,
    #[serde(rename = "type")]
    pub(crate) kind: String,
    pub(crate) name: String,
    pub(crate) me: bool,
    status: Status,
    pub(crate) last_seen_at: i64,
    pub(crate) added_at: i64,
}

/// The phone's answer, held until the listener clicks Link (nothing of it is kept before).
struct Answer {
    pair_id: String,
    kpair: Zeroizing<Vec<u8>>,
    phone: Label,
    space: stash_core::link::keys::SpaceGrant,
}

struct Inner {
    kept: Kept,
    pair: PairStep,
    answer: Option<Answer>,
    devices: Vec<DeviceView>,
    problem: Option<String>,
    busy: bool,
}

/// The link, shared by the routes, the pairing thread, the remote (`crate::remote`) and the account (`crate::account`).
pub(crate) struct Link {
    inner: Mutex<Inner>,
    file: OnceLock<PathBuf>,
    /// Goes up with each new code or stop: a pairing thread whose number is old gives up.
    generation: AtomicU64,
    /// Goes up whenever the space or this device changes, so the remote reconnects.
    pub(crate) changed: AtomicU64,
    /// One operation on the space at a time (a read with its rotation, a sign-in, a sign-out): what reads what is kept,
    /// calls the service and stores what came of it. Not re-entrant: what holds it calls the `_locked` functions.
    op: Mutex<()>,
    client: RwLock<Arc<SyncClient>>,
    /// Where the live socket is (`ws://` or `wss://`, before `/v1`).
    ws_base: RwLock<String>,
    /// Stash accounts are on (see [`account::built_on`]).
    accounts: AtomicBool,
    /// This computer is ending its own link (its sign-out, a deletion, a sign out everywhere): no [`SIGNED_OUT`].
    pub(crate) ending_own: AtomicBool,
    /// The space's device list has been read since the core started.
    read: AtomicBool,
    /// The kept file is there and couldn't be read (an error of the disk, not a seal that doesn't open here): it is left as it
    /// is and nothing is written over it until the core starts again.
    unread: AtomicBool,
    /// It couldn't be read because the system's key store didn't answer. That can be so at every start (a keyring that is gone),
    /// so one thing may still go over the file: the listener's own new sign-in or link.
    unanswered: AtomicBool,
}

impl Default for Link {
    fn default() -> Link {
        let base = std::env::var("STASH_SYNC_URL").unwrap_or_else(|_| SYNC_SERVICE.into());
        Link {
            inner: Mutex::new(Inner {
                kept: Kept::default(),
                pair: PairStep::Idle,
                answer: None,
                devices: Vec::new(),
                problem: None,
                busy: false,
            }),
            file: OnceLock::new(),
            generation: AtomicU64::new(0),
            changed: AtomicU64::new(0),
            op: Mutex::new(()),
            client: RwLock::new(Arc::new(SyncClient::new(Arc::new(Http::new(&base))))),
            ws_base: RwLock::new(ws_of(&base)),
            accounts: AtomicBool::new(account::built_on()),
            ending_own: AtomicBool::new(false),
            read: AtomicBool::new(false),
            unread: AtomicBool::new(false),
            unanswered: AtomicBool::new(false),
        }
    }
}

/// Why a kept document didn't read, for the log: the kind of error and where, never its text (serde's message quotes the
/// value it met, which may be a piece of a token or a key).
fn unread_why(e: &serde_json::Error) -> String {
    format!("{:?} at line {}, column {}", e.classify(), e.line(), e.column())
}

/// A name in `folder` for a sealed file set aside at `at` (ms), `<prefix>-<at>.dat`, that no file has yet.
fn aside_name(folder: &std::path::Path, prefix: &str, at: i64) -> PathBuf {
    (0..)
        .map(|n: u32| folder.join(if n == 0 { format!("{prefix}-{at}.dat") } else { format!("{prefix}-{at}-{n}.dat") }))
        .find(|p| !p.exists())
        .expect("a free name")
}

/// What reading the plain file of an earlier build found.
enum Plain {
    Read(Kept),
    /// Not a link this build reads: it hides nothing.
    NotOurs,
    /// It couldn't be read now (the disk, a lock).
    Unread,
}

fn ws_of(base: &str) -> String {
    base.trim_end_matches('/').replacen("https://", "wss://", 1).replacen("http://", "ws://", 1)
}

/// This computer's name, as the phone shows it. The system is asked once: the window reads it every few seconds.
fn computer_name() -> String {
    static NAME: OnceLock<String> = OnceLock::new();
    NAME.get_or_init(|| stash_on(&system_name().unwrap_or_default())).clone()
}

/// What the system calls this computer: on a Mac the name its owner sees and gives it ("Ann's MacBook Air"), else its host name.
fn system_name() -> Option<String> {
    if cfg!(windows) {
        std::env::var("COMPUTERNAME").ok()
    } else if cfg!(target_os = "macos") {
        let says = |program: &str, args: &[&str]| {
            let mut command = std::process::Command::new(program);
            command.args(args).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null());
            command.output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        };
        says("/usr/sbin/scutil", &["--get", "ComputerName"]).or_else(|| says("/bin/hostname", &[]))
    } else {
        std::fs::read_to_string("/proc/sys/kernel/hostname").or_else(|_| std::fs::read_to_string("/etc/hostname")).ok()
    }
}

/// "Stash on" and the computer's name: "this computer" where the system has none, or only the one every computer has.
fn stash_on(host: &str) -> String {
    const NAMELESS: &str = "Stash on this computer";
    let host = plain_name(host);
    let host = host.strip_suffix(".local").unwrap_or(&host);
    if host.is_empty() || host.split('.').next().is_some_and(|h| h.eq_ignore_ascii_case("localhost")) {
        return NAMELESS.into();
    }
    clean_name(&format!("Stash on {host}"), NAMELESS)
}

/// A name as a label holds it: plain, at most 60 characters, never empty.
fn clean_name(s: &str, fallback: &str) -> String {
    let name: String = plain_name(s).chars().take(MAX_LABEL).collect();
    if name.is_empty() { fallback.to_string() } else { name }
}

impl Link {
    /// Reads what was kept, from the folder beside the library. Once, as the core starts.
    ///
    /// The sealed file first. With none, a link an earlier build kept in plain JSON is moved: sealed into the new file, and
    /// the plain one deleted only once that write succeeded. A sealed file that doesn't open on this computer means "not
    /// linked, not signed in": it is moved aside and the library is left as it is. A file that couldn't be read at all (the
    /// disk, a lock) is neither: it stays where it is, and nothing is written over it until the next start. Nor is one the
    /// system's key store didn't answer for: it stays for the next start too, unless the listener signs in or links anew. A
    /// plain file this build can't read hides nothing: the sealed file is read as if it weren't there.
    pub(crate) fn keep_in(&self, folder: PathBuf) {
        let file = folder.join(SEALED_FILE);
        let plain = folder.join(PLAIN_FILE);
        let _ = self.file.set(file.clone());
        // What an earlier build was writing when it stopped (it wrote the plain file beside it, then renamed): its secrets in
        // the clear, never read.
        let _ = std::fs::remove_file(folder.join(format!("{PLAIN_FILE}.part")));
        let modified = |p: &std::path::Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
        // The plain file is moved when there is no sealed one, or when it is the newer (a build before accounts ran since).
        let move_plain = match (modified(&plain), modified(&file)) {
            (None, _) => false,
            (Some(_), None) => true,
            (Some(p), Some(f)) => p > f,
        };
        if move_plain {
            match Self::read_plain(&plain) {
                Plain::Read(kept) => {
                    // A sealed file it replaces is copied aside first: what it kept (an account's keys among it) is never
                    // destroyed. One that can't be is not written over until the next start.
                    if file.exists()
                        && let Err(e) = std::fs::copy(&file, aside_name(&folder, REPLACED_PREFIX, now_ms()))
                    {
                        eprintln!("link: {SEALED_FILE} couldn't be set aside ({:?}): nothing is written over it until the next start", e.kind());
                        self.unread.store(true, Ordering::SeqCst);
                    }
                    if self.write_sealed(&kept) {
                        let _ = std::fs::remove_file(&plain);
                    } else {
                        eprintln!("link: {PLAIN_FILE} couldn't be sealed yet: it stays until the next start");
                    }
                    self.inner().kept = kept;
                    return;
                }
                Plain::Unread => {
                    // The newer word couldn't be read now: nothing is read nor written until the next start (a write would make
                    // the sealed file the newer, and the plain one would then be dropped unread).
                    self.unread.store(true, Ordering::SeqCst);
                    return;
                }
                Plain::NotOurs => {}
            }
        }
        let aside = || {
            if let Err(e) = std::fs::rename(&file, aside_name(&folder, UNREADABLE_PREFIX, now_ms())) {
                eprintln!("link: {SEALED_FILE} couldn't be set aside ({:?}): nothing is written over it until the next start", e.kind());
                self.unread.store(true, Ordering::SeqCst);
            }
        };
        match stash_core::secrets::read(&file) {
            Ok(Some(bytes)) => match serde_json::from_slice::<Kept>(&bytes) {
                Ok(kept) => {
                    self.inner().kept = kept;
                    // Sealed from it, or written since: the plain one is out of date (one newer that this build couldn't
                    // read is left as it is).
                    if !move_plain {
                        let _ = std::fs::remove_file(&plain);
                    }
                }
                Err(e) => {
                    eprintln!("link: {SEALED_FILE} opened but isn't what this build keeps ({}): not linked", unread_why(&e));
                    aside();
                }
            },
            Ok(None) => {}
            Err(stash_core::secrets::SecretsError::Unreadable(e)) => {
                eprintln!("link: {SEALED_FILE} doesn't open on this computer ({e}): not linked, not signed in");
                aside();
            }
            Err(stash_core::secrets::SecretsError::NoAnswer(e)) => {
                eprintln!("link: the system's key store didn't answer ({e}): {SEALED_FILE} is left as it is until the next start");
                self.unread.store(true, Ordering::SeqCst);
                self.unanswered.store(true, Ordering::SeqCst);
            }
            Err(stash_core::secrets::SecretsError::Io(e)) => {
                eprintln!("link: {SEALED_FILE} couldn't be read ({:?}): left as it is, nothing is written over it until the next start", e.kind());
                self.unread.store(true, Ordering::SeqCst);
            }
        }
    }

    /// What an earlier build kept in plain JSON.
    fn read_plain(plain: &std::path::Path) -> Plain {
        let text = match std::fs::read(plain) {
            Ok(text) => zeroize::Zeroizing::new(text),
            Err(e) => {
                eprintln!("link: {PLAIN_FILE} couldn't be read ({:?}): left as it is, nothing is written until the next start", e.kind());
                return Plain::Unread;
            }
        };
        match serde_json::from_slice::<Kept>(&text) {
            Ok(kept) => Plain::Read(kept),
            Err(_) => {
                eprintln!("link: {PLAIN_FILE} isn't what this build reads: left as it is");
                Plain::NotOurs
            }
        }
    }

    /// Seals what is kept into the file: true when it was written. Never over a kept file that couldn't be read, but for a new
    /// sign-in or link (what is kept has a space then) where the key store didn't answer: the file is copied aside first.
    fn write_sealed(&self, kept: &Kept) -> bool {
        let Some(file) = self.file.get() else { return false };
        if self.unread.load(Ordering::SeqCst) {
            if !self.unanswered.load(Ordering::SeqCst) || kept.space.is_none() {
                eprintln!("link: {SEALED_FILE} couldn't be read as the core started: not written over");
                return false;
            }
            if let Err(e) = std::fs::copy(file, aside_name(file.parent().unwrap_or(file), REPLACED_PREFIX, now_ms())) {
                eprintln!("link: {SEALED_FILE} couldn't be set aside ({:?}): not written over", e.kind());
                return false;
            }
        }
        let Ok(text) = serde_json::to_vec(kept) else { return false };
        let text = zeroize::Zeroizing::new(text);
        match stash_core::secrets::write(file, &text) {
            Ok(()) => {
                // What the file holds is known again.
                self.unread.store(false, Ordering::SeqCst);
                self.unanswered.store(false, Ordering::SeqCst);
                true
            }
            Err(e) => {
                eprintln!("link: what this computer keeps of the link wasn't written: {e}");
                false
            }
        }
    }

    /// Writes what is kept: true when it was written (a failure is logged by [`Self::write_sealed`]).
    fn save(&self, kept: &Kept) -> bool {
        self.write_sealed(kept)
    }

    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap()
    }

    /// Changes what is kept and writes it, in one step. A write that fails is logged and the change stands in memory: what
    /// must be on disk before anything is sent goes through [`Self::try_with_kept`].
    pub(crate) fn with_kept<T>(&self, f: impl FnOnce(&mut Kept) -> T) -> T {
        let mut inner = self.inner();
        let out = f(&mut inner.kept);
        self.save(&inner.kept);
        out
    }

    /// Changes what is kept only once it is written: [`NotKept`] when the write failed, and then nothing changed (what is
    /// kept in memory and on disk never disagree about it). For what a request is about to rely on: a new device's token, a
    /// pending account key, a sign-in.
    pub(crate) fn try_with_kept<T>(&self, f: impl FnOnce(&mut Kept) -> T) -> std::result::Result<T, NotKept> {
        let mut inner = self.inner();
        let mut next = inner.kept.clone();
        let out = f(&mut next);
        if !self.save(&next) {
            return Err(NotKept);
        }
        inner.kept = next;
        Ok(out)
    }

    /// A copy of what is kept.
    pub(crate) fn kept(&self) -> Kept {
        self.inner().kept.clone()
    }

    /// The sync lock: one operation on the space at a time.
    pub(crate) fn op(&self) -> MutexGuard<'_, ()> {
        self.op.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The sync service at `base` (a test's, a local one): its calls and its live socket.
    pub(crate) fn use_service(&self, base: &str) {
        self.use_transport(Arc::new(Http::new(base)), base);
    }

    /// Calls go through `transport`; the live socket to `base`.
    pub(crate) fn use_transport(&self, transport: Arc<dyn Transport>, base: &str) {
        *self.client.write().unwrap() = Arc::new(SyncClient::new(transport));
        *self.ws_base.write().unwrap() = ws_of(base);
    }

    /// Accounts on or off (the build switch, or a test).
    pub(crate) fn set_accounts(&self, on: bool) {
        self.accounts.store(on, Ordering::SeqCst);
    }

    pub(crate) fn accounts_on(&self) -> bool {
        self.accounts.load(Ordering::SeqCst)
    }

    /// What this computer keeps couldn't be read as the core started (the disk, a lock): whether it is linked, and where, is
    /// unknown until the next start. Nothing that depends on it (the mirror's state) may be taken for "not linked" meanwhile.
    pub(crate) fn unread(&self) -> bool {
        self.unread.load(Ordering::SeqCst)
    }

    /// The live socket's address for a space.
    pub(crate) fn ws_url(&self, space_id: &str) -> String {
        format!("{}/v1/spaces/{space_id}/ws", self.ws_base.read().unwrap())
    }

    /// This device and its space, when linked: what the remote connects with.
    pub(crate) fn linked(&self) -> Option<(Device, Space)> {
        let inner = self.inner();
        Some((inner.kept.device.clone()?, inner.kept.space.clone()?))
    }

    /// This computer's device, made on first use and kept before any request names it (a lost answer must not lose its
    /// token: the next try is then answered as the first). [`NotKept`] when a new one couldn't be written: nothing may
    /// name it then.
    pub(crate) fn device(&self) -> std::result::Result<Device, NotKept> {
        if let Some(d) = self.inner().kept.device.clone() {
            return Ok(d);
        }
        let made = |kept: &mut Kept| kept.device.get_or_insert_with(|| Device::new(computer_name())).clone();
        if self.unanswered.load(Ordering::SeqCst) {
            // The file the key store didn't answer for stays until there is a sign-in or a link to go over it (a wrong password
            // makes none): the new device waits in memory, and is written with that.
            return Ok(made(&mut self.inner().kept));
        }
        self.try_with_kept(made)
    }

    /// Keeps a newer space. A device signed out here is forgotten once a rotation landed past the epoch it was signed out at.
    pub(crate) fn put_space(&self, mut space: Space) {
        let epoch = space.epoch;
        space.removed.retain(|_, at| *at >= epoch);
        self.with_kept(|kept| kept.space = Some(space));
    }

    /// Marks device `id` signed out here, at the epoch of the space `space_id` now.
    fn mark_removed(&self, space_id: &str, id: &str) {
        self.with_kept(|kept| {
            if let Some(s) = kept.space.as_mut().filter(|s| s.id == space_id) {
                s.removed.insert(id.to_string(), s.epoch);
            }
        });
    }

    /// What the space said of its account when it was last read (kept with the space, so this is known from the start).
    pub(crate) fn account_info(&self) -> Option<AccountInfo> {
        if !self.accounts_on() {
            return None;
        }
        self.inner().kept.space.as_ref().and_then(|s| s.account.clone())
    }

    /// The link is gone (this device was removed, the space deleted, or this computer left): forget it and the account
    /// with it, keep the library. `notice`: when it ended elsewhere and an account was signed in here, that is said once.
    pub(crate) fn forget(&self, notice: bool) {
        self.forget_as(notice, false);
    }

    /// [`Self::forget`]. `deleted`: an account route confirmed the account is gone, after this computer asked to delete it.
    fn forget_as(&self, notice: bool, deleted: bool) {
        {
            let mut inner = self.inner();
            let signed_in = inner.kept.account.is_some();
            let own = inner.kept.ending.take();
            inner.kept.space = None;
            inner.kept.account = None;
            if notice && signed_in && !self.ending_own.load(Ordering::SeqCst) {
                // This computer's own ending, whose answer was lost, is said as its own; a deletion as done only once an account
                // route confirmed it, else only what is sure.
                match own {
                    Some(OwnEnding::Delete) if !deleted => inner.kept.ended = Some(OwnEnding::DeleteUnsure),
                    Some(own) => inner.kept.ended = Some(own),
                    None => inner.kept.signed_out = true,
                }
            }
            inner.devices.clear();
            self.save(&inner.kept);
        }
        self.changed.fetch_add(1, Ordering::SeqCst);
    }

    /// The notice was shown.
    pub(crate) fn notice_seen(&self) {
        self.with_kept(|kept| {
            kept.signed_out = false;
            kept.ended = None;
        });
    }

    /// This computer is about to end its own link: the mark, written before the request goes. [`NotKept`]: it couldn't be, and
    /// the request mustn't go (its answer lost, the ending would read at the next start as another device's doing). The caller
    /// holds the sync lock through the request it marks.
    pub(crate) fn mark_own_ending(&self, ending: OwnEnding) -> std::result::Result<(), NotKept> {
        self.try_with_kept(|kept| kept.ending = Some(ending))
    }

    /// Its request to end its own link was refused and nothing ended: the mark goes back to what it was (`before`).
    pub(crate) fn own_ending(&self, before: Option<OwnEnding>) {
        self.with_kept(|kept| kept.ending = before);
    }

    /// A read of the space as its member succeeded. The caller holds the sync lock through the read (so the read came after
    /// the request an own ending's mark is for). A sign-out's mark goes: it never landed. A deletion's doesn't on this alone:
    /// the service removes the account before the space, so a deletion that stopped half way leaves the space answering its
    /// devices as members; an account route says which ([`Self::confirm_delete_locked`]). False: the link ended here (the
    /// deletion was confirmed, and said so).
    pub(crate) fn member_read_locked(&self, device: &Device, space_id: &str) -> Result<bool> {
        let ending = self.inner().kept.ending;
        match ending {
            None => return Ok(true),
            Some(OwnEnding::Delete) if self.accounts_on() => {}
            Some(_) => {
                self.with_kept(|kept| kept.ending = None);
                return Ok(true);
            }
        }
        self.confirm_delete_locked(device, space_id)
    }

    /// This computer asked to delete its account and heard no answer: `GET /account` says whether it landed (sync-v1 §11.5).
    /// The account is there: it never did, and the mark goes. Gone (`404 no_account`): it landed, at least half way (the account
    /// went, the space stayed), so this computer leaves the space and the link ends as that deletion, said so; false. `401
    /// revoked`: out of the space after all, the error (the link ends unconfirmed). No answer: the mark stays for the next read.
    /// The caller holds the sync lock.
    pub(crate) fn confirm_delete_locked(&self, device: &Device, space_id: &str) -> Result<bool> {
        match self.send(SyncRequest::new("GET", "/account").auth(&device.auth()).in_space(space_id)) {
            Ok(_) => {
                self.with_kept(|kept| kept.ending = None);
                Ok(true)
            }
            Err(e) if code_of(&e) == Some("no_account") => {
                let _ = self.call("DELETE", &format!("/spaces/{space_id}/devices/me"), Some(&device.auth()), None);
                self.forget_as(true, true);
                Ok(false)
            }
            Err(e) if code_of(&e) == Some("revoked") => Err(e),
            Err(_) => Ok(true),
        }
    }

    /// The one-time notice, and its kind (`signedOut`, `signOut`, `deleted`): with accounts on only.
    fn notice(&self, kept: &Kept) -> Option<(&'static str, &'static str)> {
        if !self.accounts_on() {
            return None;
        }
        match kept.ended {
            Some(OwnEnding::SignOut) => Some((OWN_SIGN_OUT, "signOut")),
            Some(OwnEnding::Delete) => Some((OWN_DELETE, "deleted")),
            Some(OwnEnding::DeleteUnsure) => Some((OWN_DELETE_UNSURE, "deleteUnsure")),
            None => kept.signed_out.then_some((SIGNED_OUT, "signedOut")),
        }
    }

    fn view(&self) -> Value {
        let inner = self.inner();
        let has_phone = inner.kept.space.as_ref().is_some_and(|s| s.roster.values().any(|r| r.kind == "phone"));
        let notice = self.notice(&inner.kept);
        json!({
            "linked": inner.kept.space.is_some(),
            "name": inner.kept.device.as_ref().map(|d| d.name.clone()).unwrap_or_else(computer_name),
            "hasPhone": has_phone,
            "devices": inner.devices,
            "pair": inner.pair,
            // Not linked, as far as this run knows: why, and what to do.
            "problem": inner.problem.as_deref().or(self.unanswered.load(Ordering::SeqCst).then_some(stash_core::secrets::NO_ANSWER)),
            "busy": inner.busy,
            "inAccount": self.accounts_on() && inner.kept.space.as_ref().is_some_and(|s| s.account.is_some()),
            "notice": notice.map(|n| n.0),
            "noticeKind": notice.map(|n| n.1),
        })
    }

    fn set_pair(&self, generation: u64, step: PairStep) -> bool {
        if self.generation.load(Ordering::SeqCst) != generation {
            return false;
        }
        self.inner().pair = step;
        true
    }
}

// ------------------------------------------------------------------------------------------------ the sync service

/// The sync service over HTTP (ureq): one call, the answer whatever its status.
pub(crate) struct Http {
    base: String,
}

impl Http {
    pub(crate) fn new(base: &str) -> Http {
        Http { base: base.trim_end_matches('/').to_string() }
    }
}

/// The sync Worker closes a connection idle for 5 s (`wrangler dev` measured at 5,015 ms). ureq looks before it reuses one
/// (a close already received is seen), but a request sent just before the close crosses it and gets no answer, and ureq
/// doesn't send it again: so no connection idle longer than this is reused, a margin wider than any trip to the server.
const REUSE_IDLE: Duration = Duration::from_secs(4);

fn agent_with(reuse_idle: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(10)))
        // A long-poll is answered within 25 s.
        .timeout_global(Some(Duration::from_secs(35)))
        .max_idle_age(reuse_idle)
        .build()
        .into()
}

fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| agent_with(REUSE_IDLE))
}

fn with_headers<B>(mut r: ureq::RequestBuilder<B>, request: &SyncRequest<'_>) -> ureq::RequestBuilder<B> {
    r = r.header("accept", "application/json");
    if let Some(a) = request.auth {
        r = r.header("authorization", a);
    }
    if let Some(s) = request.space {
        r = r.header("x-stash-space", s);
    }
    if let Some(m) = request.if_match {
        r = r.header("if-match", m);
    }
    r
}

impl Transport for Http {
    fn send(&self, request: &SyncRequest<'_>) -> std::result::Result<SyncAnswer, Unreached> {
        let url = format!("{}/v1{}", self.base, request.path);
        let agent = agent();
        let body = || serde_json::to_vec(request.body.unwrap_or(&json!({}))).unwrap_or_default();
        let sent = match request.method {
            "GET" => with_headers(agent.get(&url), request).call(),
            "DELETE" if request.body.is_none() => with_headers(agent.delete(&url), request).call(),
            "DELETE" => with_headers(agent.delete(&url), request)
                .force_send_body()
                .header("content-type", "application/json")
                .send(body()),
            "PUT" => with_headers(agent.put(&url), request).header("content-type", "application/json").send(body()),
            _ => with_headers(agent.post(&url), request).header("content-type", "application/json").send(body()),
        };
        let mut response = sent.map_err(|e| Unreached(e.to_string()))?;
        let header = |name: &str| response.headers().get(name).and_then(|v| v.to_str().ok()).map(|v| v.trim().to_string());
        let server_time = header("x-stash-server-time").and_then(|t| t.parse::<i64>().ok());
        let retry_after = header("retry-after").and_then(|t| t.parse::<u64>().ok());
        let status = response.status().as_u16();
        // A 204 has no body (RFC 9110 §15.3.5), and none is read: the Worker marks its empty 204s "Content-Encoding: gzip"
        // when gzip was accepted, and unzipping nothing fails. Any other body that breaks off is no answer.
        let text = if matches!(status, 204 | 205 | 304) {
            String::new()
        } else {
            response.body_mut().with_config().limit(4 << 20).read_to_string().map_err(|e| Unreached(e.to_string()))?
        };
        Ok(SyncAnswer { status, body: serde_json::from_str(&text).unwrap_or(Value::Null), retry_after, server_time })
    }
}

impl Link {
    pub(crate) fn client(&self) -> Arc<SyncClient> {
        Arc::clone(&self.client.read().unwrap())
    }

    /// One call: `(status, body)` for a 2xx, else [`Refused`] (or [`Unreached`] when there was no answer) as the error.
    pub(crate) fn send(&self, request: SyncRequest<'_>) -> Result<(u16, Value)> {
        self.client().call(&request).map_err(|e| match e {
            SyncError::Refused(r) => anyhow::Error::new(r),
            SyncError::Unreached(u) => anyhow::Error::new(u),
        })
    }

    pub(crate) fn call(&self, method: &str, path: &str, auth: Option<&str>, body: Option<&Value>) -> Result<(u16, Value)> {
        let mut request = SyncRequest::new(method, path).auth_opt(auth);
        request.body = body;
        self.send(request)
    }

    /// The server's time now, as well as this computer can tell (its clock and the samples' offset).
    pub(crate) fn server_now(&self) -> i64 {
        self.client().server_now()
    }
}

/// The `error.code` of a refusal, when it is one.
pub(crate) fn code_of(e: &anyhow::Error) -> Option<&str> {
    e.downcast_ref::<Refused>().map(|r| r.code.as_str())
}

/// An answer that says the request was not done (a 4xx); no answer, or a 5xx, may have been done.
pub(crate) fn is_answer(e: &anyhow::Error) -> bool {
    e.downcast_ref::<Refused>().is_some_and(Refused::is_answer)
}

/// What this computer keeps of the sync service couldn't be written: what depended on it was not sent.
#[derive(Debug)]
pub(crate) struct NotKept;

impl std::fmt::Display for NotKept {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("what this computer keeps of the sync service couldn't be written")
    }
}
impl std::error::Error for NotKept {}

/// What the listener reads when what this computer keeps couldn't be written.
pub(crate) const NOT_KEPT: &str = "Stash couldn't save this on your computer. Try again.";

/// The service listed a device under an id that is no device's: nothing is done from that list.
#[derive(Debug)]
pub(crate) struct BadList;

impl std::fmt::Display for BadList {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the service listed a device under an id that is no device's")
    }
}
impl std::error::Error for BadList {}

/// This computer may not rotate there: the words why.
#[derive(Debug)]
pub(crate) struct CantRotate(pub(crate) &'static str);

impl std::fmt::Display for CantRotate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for CantRotate {}

/// What the listener reads for an error.
fn message_of(e: &anyhow::Error) -> String {
    if let Some(c) = e.downcast_ref::<CantRotate>() {
        return c.0.into();
    }
    if e.downcast_ref::<NotKept>().is_some() {
        return NOT_KEPT.into();
    }
    if e.downcast_ref::<BadList>().is_some() {
        return "Something went wrong. Try again.".into();
    }
    match e.downcast_ref::<Refused>() {
        Some(r) => match r.code.as_str() {
            "used" => "This code was already used. Show a new one.".into(),
            "expired" => "This code expired. Show a new one.".into(),
            "rate_limited" | "daily_limit" => "Too many tries. Try again in a few minutes.".into(),
            "full" | "member" => r.message.clone(),
            _ if r.status >= 500 => "Can't reach Stash's link service. Check the connection and try again.".into(),
            _ => "Something went wrong. Try again.".into(),
        },
        None if e.downcast_ref::<CryptoError>().is_some() => "Linking didn't finish. Show a new code.".into(),
        None => "Can't reach Stash's link service. Check the connection and try again.".into(),
    }
}

pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

// ------------------------------------------------------------------------------------------------ pairing

impl Link {
    /// Shows a code: a new device on the first link, a new slot, the QR; then waits for the phone's answer on a thread.
    fn start(self: &Arc<Self>, renewals: u32) {
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        {
            let mut inner = self.inner();
            inner.pair = PairStep::Opening;
            inner.answer = None;
        }
        if let Err(e) = self.device() {
            self.set_pair(generation, PairStep::Error { message: message_of(&e.into()) });
            return;
        }
        let link = Arc::clone(self);
        let _ = std::thread::Builder::new().name("stash-link-pair".into()).spawn(move || {
            if let Err(e) = link.pairing(generation, renewals) {
                link.set_pair(generation, PairStep::Error { message: message_of(&e) });
            }
        });
    }

    fn pairing(self: &Arc<Self>, generation: u64, renewals: u32) -> Result<()> {
        let device = self.device()?;
        let secret = random_bytes(16);
        let e_b = KeyPair::generate();
        let label_ct = seal(&pair_label_key(&secret), "pair", 0, &place::label(&device.id), &label_doc(&device.label()))?;
        let started = now_ms();
        let (_, body) = self.call("POST", "/desktop/pair", None, Some(&json!({ "device": device.record(&label_ct) })))?;
        let pair_id = body["pairId"].as_str().unwrap_or_default().to_string();
        // A code lives 3 minutes; its end is counted on this computer's clock, from when it was asked for.
        let expires_at = started + 3 * 60_000;
        if pair_id.len() != 22 {
            anyhow::bail!("no code");
        }
        if !self.set_pair(generation, PairStep::Code { link: qr_link(&pair_id, &secret, &e_b.public), expires_at, renewals }) {
            return Ok(());
        }
        loop {
            if self.generation.load(Ordering::SeqCst) != generation {
                return Ok(());
            }
            match self.call("GET", &format!("/pair/{pair_id}"), Some(&device.auth()), None) {
                Ok((200, answer)) => return self.answered(generation, &device, &pair_id, &secret, &e_b, &answer),
                Ok(_) => {}
                Err(e) if code_of(&e) == Some("expired") => {
                    if self.generation.load(Ordering::SeqCst) == generation {
                        if renewals >= MAX_RENEWALS {
                            self.set_pair(generation, PairStep::Stale);
                        } else {
                            self.start(renewals + 1);
                        }
                    }
                    return Ok(());
                }
                Err(e) if e.downcast_ref::<Refused>().is_none() => {
                    // A dropped long-poll: again shortly, unless the code ran out meanwhile.
                    if now_ms() > expires_at {
                        self.set_pair(generation, PairStep::Stale);
                        return Ok(());
                    }
                    std::thread::sleep(Duration::from_secs(2));
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// The phone answered: Kpair, its answer opened, the six digits shown. Nothing is kept yet.
    fn answered(&self, generation: u64, device: &Device, pair_id: &str, secret: &[u8], e_b: &KeyPair, body: &Value) -> Result<()> {
        let phone_pub = unb64(body["phonePub"].as_str().unwrap_or_default())?;
        let kpair = pair_key(e_b, &phone_pub, secret, pair_id, &device.id, &device.pub_bytes())?;
        let ct: Envelope = serde_json::from_value(body["ct"].clone())?;
        if ct.e != 0 {
            anyhow::bail!(CryptoError("bad answer"));
        }
        let (phone, space) = read_pair_answer(&open(&kpair, "pair", &place::pair_answer(pair_id), &ct)?)?;
        if phone.device_id == device.id {
            anyhow::bail!(CryptoError("bad answer"));
        }
        // The phone always names the space (it holds one, or minted one): this computer never hands its key to a phone.
        let space = space.ok_or(CryptoError("no space"))?;
        let code = pair_code(&kpair);
        if self.generation.load(Ordering::SeqCst) != generation {
            return Ok(());
        }
        let mut inner = self.inner();
        inner.pair = PairStep::Confirm { code: format!("{} {}", &code[..3], &code[3..]), phone_name: phone.name.clone() };
        inner.answer = Some(Answer { pair_id: pair_id.into(), kpair, phone, space });
        Ok(())
    }

    /// The listener saw the same six digits on the phone and clicked Link: reply, wait to be let in, keep the space.
    fn confirm(self: &Arc<Self>) {
        let generation = self.generation.load(Ordering::SeqCst);
        let answer = {
            let mut inner = self.inner();
            if !matches!(inner.pair, PairStep::Confirm { .. }) {
                return;
            }
            let Some(answer) = inner.answer.take() else { return };
            inner.pair = PairStep::Linking { phone_name: answer.phone.name.clone() };
            inner.busy = true;
            answer
        };
        let link = Arc::clone(self);
        let _ = std::thread::Builder::new().name("stash-link-join".into()).spawn(move || {
            let name = answer.phone.name.clone();
            let joined = {
                let _op = link.op();
                link.join(&answer)
            };
            let step = match joined {
                Ok(()) => PairStep::Done { phone_name: name },
                Err(e) => PairStep::Error { message: message_of(&e) },
            };
            link.set_pair(generation, step);
            link.inner().busy = false;
            let _ = link.refresh();
        });
    }

    /// Joins the phone's space. The caller holds the sync lock.
    fn join(&self, a: &Answer) -> Result<()> {
        let device = self.device()?;
        let reply = seal(&a.kpair, "pair", 0, &place::pair_reply(&a.pair_id), &json!({ "kind": "stash-pair-reply", "v": 1 }))?;
        // One reply: a lost answer is tried again, and `used` after a lost try means that try landed.
        let mut lost = false;
        for attempt in 0.. {
            match self.call("POST", &format!("/pair/{}/reply", a.pair_id), Some(&device.auth()), Some(&json!({ "ct": reply }))) {
                Ok(_) => break,
                Err(e) if lost && code_of(&e) == Some("used") => break,
                Err(e) if e.downcast_ref::<Refused>().is_none() && attempt < 2 => {
                    lost = true;
                    std::thread::sleep(Duration::from_millis(1_500));
                }
                Err(e) => return Err(e),
            }
        }
        // The phone now adds this computer to its space (or makes the space): wait until the space lets it in.
        let until = std::time::Instant::now() + JOIN_WAIT;
        loop {
            match self.call("GET", &format!("/spaces/{}", a.space.id), Some(&device.auth()), None) {
                Ok(_) => break,
                Err(e) if code_of(&e) == Some("revoked") && std::time::Instant::now() < until => {
                    std::thread::sleep(Duration::from_millis(1_500));
                }
                Err(e) => return Err(e),
            }
        }
        // The phone's space is kept before the one this computer was in is left: written, or nothing changed (a space that
        // stood only in memory would be gone at the next start, the old one left for good, and the new one's key lost).
        let old = self.try_with_kept(|kept| {
            let old = kept.space.take();
            let mut space = Space::new(&a.space.id, a.space.epoch, &BTreeMap::from([(a.space.epoch, a.space.k.clone())]), &device);
            space.roster.insert(
                a.phone.device_id.clone(),
                RosterEntry { kind: "phone".into(), name: a.phone.name.clone(), public: b64u(&a.phone.public) },
            );
            kept.space = Some(space);
            // A link the old way: an account this computer was signed in to belonged to the space it left.
            if kept.account.as_ref().is_some_and(|acc| acc.space_id != a.space.id) {
                kept.account = None;
            }
            old
        })?;
        if let Some(old) = old.filter(|o| o.id != a.space.id) {
            let _ = self.call("DELETE", &format!("/spaces/{}/devices/me", old.id), Some(&device.auth()), None);
        }
        self.changed.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn stop(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        let mut inner = self.inner();
        inner.answer = None;
        if !matches!(inner.pair, PairStep::Done { .. }) {
            inner.pair = PairStep::Idle;
        }
    }
}

// ------------------------------------------------------------------------------------------------ the space

/// How a walk of the key envelopes ended.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Walk {
    /// At the target epoch.
    Done,
    /// The last step's envelope isn't there yet, and a rotation is due: whoever makes it will seal one for this computer.
    Waiting,
    /// A step is missing or doesn't open: this computer can't read the space any more.
    Broken,
}

impl Link {
    /// The space as kept now (the caller holds the sync lock).
    fn space_now(&self) -> Result<Space> {
        self.inner().kept.space.clone().ok_or_else(|| anyhow::anyhow!("not linked"))
    }

    /// Runs `f` under the sync lock with the busy flag; a `401 revoked` forgets the link (and says so once, when an account
    /// was signed in here), any other error is the problem the window shows.
    fn guarded(&self, f: impl FnOnce() -> Result<()>) -> Result<()> {
        let _op = self.op();
        {
            let mut inner = self.inner();
            inner.busy = true;
            inner.problem = None;
        }
        let result = match f() {
            Err(e) if code_of(&e) == Some("revoked") => {
                self.forget(true);
                Ok(())
            }
            other => other,
        };
        let mut inner = self.inner();
        if let Err(e) = &result {
            inner.problem = Some(message_of(e));
        }
        inner.busy = false;
        result
    }

    /// `GET /spaces/{sid}`, checked: what the space is now.
    pub(crate) fn info(&self, device: &Device, space_id: &str) -> Result<Value> {
        let (_, info) = self.call("GET", &format!("/spaces/{space_id}"), Some(&device.auth()), None)?;
        if !info["devices"].is_array() || info["epoch"].as_i64().is_none() {
            anyhow::bail!(CryptoError("bad space"));
        }
        Ok(info)
    }

    /// What the space says of its account, with accounts on.
    fn account_of(&self, info: &Value) -> Option<AccountInfo> {
        if !self.accounts_on() {
            return None;
        }
        AccountInfo::read(&info["account"])
    }

    /// Walks the key envelopes from this computer's epoch to `target`, one epoch at a time (sync-v1 §3.5), and keeps what it
    /// opened. The caller holds the sync lock.
    pub(crate) fn catch_up_locked(&self, device: &Device, target: i64, rotation_due: bool) -> Result<Walk> {
        let mut space = self.space_now()?;
        let key = device.key().ok_or_else(|| anyhow::anyhow!("no device key"))?;
        while space.epoch < target {
            let next = space.epoch + 1;
            let env = match self.call("GET", &format!("/spaces/{}/key/{next}", space.id), Some(&device.auth()), None) {
                Ok((_, body)) => serde_json::from_value::<Envelope>(body["ct"].clone()).ok(),
                Err(e) if code_of(&e) == Some("no_key") => {
                    return Ok(if rotation_due && next == target { Walk::Waiting } else { Walk::Broken });
                }
                Err(e) => return Err(e),
            };
            let opened = env.and_then(|env| {
                let prev = space.key_at(space.epoch)?;
                open_key_envelope(&env, &space.id, &device.id, &key, &prev, space.epoch).ok()
            });
            let Some((k, epoch, _)) = opened else { return Ok(Walk::Broken) };
            space.keys.insert(epoch, b64u(&k));
            space.epoch = epoch;
        }
        space.trim_keys();
        self.put_space(space);
        Ok(Walk::Done)
    }

    /// "Can't read your other devices: link again": leave the space (best effort) and forget it.
    fn drop_broken(&self, device: &Device, space_id: &str) {
        let _ = self.call("DELETE", &format!("/spaces/{space_id}/devices/me"), Some(&device.auth()), None);
        self.forget(true);
    }

    /// Walks this computer's keys up to `epoch` (the remote heard of a rotation): the space as kept afterwards.
    pub(crate) fn advance(&self, epoch: i64) -> Option<Space> {
        let _op = self.op();
        let (device, space) = self.linked()?;
        if epoch > space.epoch {
            match self.catch_up_locked(&device, epoch, true) {
                Ok(Walk::Done) | Ok(Walk::Waiting) | Err(_) => {}
                // A step that doesn't open: the space is read again, which drops the link if it is past saving.
                Ok(Walk::Broken) => {
                    let _ = self.refresh_locked();
                }
            }
        }
        self.linked().map(|(_, s)| s)
    }

    /// The mirror read (or wrote) the space's snapshot sealed under the key of `epoch`: the log before it is gone from the
    /// service and everything after it is sealed under that key or a newer one (sync-v1 §3.5: the previous key is kept "until a
    /// snapshot under the new key lands"), so the keys of older epochs go. Labels never needed them (only the current key's
    /// count). Only for the space `space_id`, if this computer is still in it.
    pub(crate) fn drop_keys_before(&self, space_id: &str, epoch: i64) {
        let _op = self.op();
        let mut inner = self.inner();
        let dropped = inner.kept.space.as_mut().filter(|s| s.id == space_id).is_some_and(|s| s.drop_keys_before(epoch));
        if dropped {
            self.save(&inner.kept);
        }
    }

    /// Brings this computer to the space's epoch and makes a due rotation (with accounts on; without, rotations are left to
    /// the phone, as before). The space as it now is, or None when the link was dropped or must wait. The caller holds the
    /// sync lock.
    pub(crate) fn settle_locked(&self, device: &Device, info: Value) -> Result<Option<Value>> {
        let mut info = info;
        for _ in 0..ATTEMPTS {
            let space = self.space_now()?;
            let epoch = info["epoch"].as_i64().unwrap_or(space.epoch);
            let due = info["rotationDue"].as_bool() == Some(true);
            if epoch > space.epoch {
                match self.catch_up_locked(device, epoch, due)? {
                    Walk::Done => {}
                    Walk::Waiting => {
                        self.inner().problem = Some("Finishing the link. This takes a moment.".into());
                        return Ok(None);
                    }
                    Walk::Broken => {
                        self.drop_broken(device, &space.id);
                        return Ok(None);
                    }
                }
            }
            if !due || !self.accounts_on() {
                return Ok(Some(info));
            }
            self.rotate_once_locked(device, &info)?;
            info = self.info(device, &space.id)?;
        }
        Ok(Some(info))
    }

    /// A listed device's label, opened under the data key of the current epoch, checked against the pinned key.
    ///
    /// Only a label sealed under the current key counts: every rotation seals each member's label again under the new key, a
    /// join and a rename seal it under the key of the moment, so a member's label is always of the current epoch. One of an
    /// older epoch is no member's: a device removed at that rotation still holds that key and could seal it (and the server
    /// could list it again). It is never pinned nor sealed to, so the next rotation removes it first; a pinned device keeps its
    /// name on screen meanwhile.
    fn label_for(&self, space: &Space, me: &Device, d: &Value) -> (Option<Label>, Status) {
        let id = d["id"].as_str().unwrap_or_default();
        if id == me.id {
            return (Some(me.label()), Status::Ok);
        }
        let pinned = space.roster.get(id);
        let env = serde_json::from_value::<Envelope>(d["labelCt"].clone()).ok().filter(|env| env.e == space.epoch);
        let Some((env, key)) = env.and_then(|env| space.data_key_at(env.e).map(|k| (env, k))) else {
            return (None, Status::Unverified);
        };
        let Some(label) = open(&key, &space.id, &place::label(id), &env).ok().and_then(|doc| read_label(&doc, id).ok()) else {
            return (None, Status::Unverified);
        };
        if label.kind != d["type"].as_str().unwrap_or_default() {
            return (None, Status::Unverified);
        }
        if pinned.is_some_and(|p| p.public != b64u(&label.public)) {
            return (Some(label), Status::KeyChanged);
        }
        (Some(label), Status::Ok)
    }

    /// This computer's own label as the space lists it, sealed again under the current key when it isn't of that key (or
    /// doesn't open as this computer's) and no rotation is due: a label of an older epoch is no member's ([`Self::label_for`]),
    /// so left so, the next rotation by any device would remove this computer. A service that took a label of any epoch
    /// (a rename sealed under a key a rotation had just replaced) leaves one. Only when this computer holds the key the list
    /// was read under; best effort: a refusal leaves it for the next read. The caller holds the sync lock.
    fn reseal_own_label_locked(&self, device: &Device, info: &Value) {
        if !self.accounts_on() || info["rotationDue"].as_bool() == Some(true) {
            return;
        }
        let Ok(space) = self.space_now() else { return };
        let Some(epoch) = info["epoch"].as_i64().filter(|e| *e == space.epoch) else { return };
        let Some(listed) = info["devices"].as_array().and_then(|ds| ds.iter().find(|d| d["id"].as_str() == Some(device.id.as_str())))
        else {
            return;
        };
        let (Some(k), Some(data)) = (space.key_at(epoch), space.data_key_at(epoch)) else { return };
        let mine = device.label();
        let good = serde_json::from_value::<Envelope>(listed["labelCt"].clone())
            .ok()
            .filter(|env| env.e == epoch)
            .and_then(|env| open(&data, &space.id, &place::label(&device.id), &env).ok())
            .and_then(|doc| read_label(&doc, &device.id).ok())
            .is_some_and(|l| l.name == mine.name && l.kind == mine.kind && l.public == mine.public);
        if good {
            return;
        }
        let Ok(label_ct) = device.label_ct(&space.id, epoch, &k) else { return };
        if let Err(e) =
            self.call("PUT", &format!("/spaces/{}/devices/me/label", space.id), Some(&device.auth()), Some(&json!({ "labelCt": label_ct })))
        {
            eprintln!("link: this computer's label wasn't sealed again yet ({})", code_of(&e).unwrap_or("no answer"));
        }
    }

    /// Opens every label, pins new keys, drops roster entries of devices that left, and shows the list; seals this computer's
    /// own label again when it needs it ([`Self::reseal_own_label_locked`]). The caller holds the sync lock.
    pub(crate) fn show_locked(&self, device: &Device, info: &Value) -> Result<()> {
        // Read as a member: an own ending's mark is settled first (a confirmed deletion ends the link here, and nothing is shown).
        if !self.member_read_locked(device, &self.space_now()?.id)? {
            return Ok(());
        }
        self.reseal_own_label_locked(device, info);
        let mut space = self.space_now()?;
        let mut roster = BTreeMap::new();
        let mut devices = Vec::new();
        for d in info["devices"].as_array().cloned().unwrap_or_default() {
            let id = d["id"].as_str().unwrap_or_default().to_string();
            let kind = d["type"].as_str().unwrap_or_default().to_string();
            let (label, status) = self.label_for(&space, device, &d);
            let pinned = space.roster.get(&id).cloned();
            match (&label, status) {
                (Some(l), Status::Ok) => {
                    let public = pinned.as_ref().map(|p| p.public.clone()).unwrap_or_else(|| b64u(&l.public));
                    roster.insert(id.clone(), RosterEntry { kind: l.kind.clone(), name: l.name.clone(), public });
                }
                _ => {
                    if let Some(p) = &pinned {
                        roster.insert(id.clone(), p.clone());
                    }
                }
            }
            let me = id == device.id;
            let name = if me {
                device.name.clone()
            } else {
                label.as_ref().map(|l| l.name.clone()).or_else(|| pinned.as_ref().map(|p| p.name.clone())).unwrap_or_else(|| {
                    match kind.as_str() {
                        "phone" => "Phone",
                        "desktop" => "Computer",
                        _ => "Browser",
                    }
                    .into()
                })
            };
            devices.push(DeviceView {
                id,
                kind,
                name,
                me,
                status,
                last_seen_at: d["lastSeenAt"].as_i64().unwrap_or(0),
                added_at: d["addedAt"].as_i64().unwrap_or(0),
            });
        }
        // Phones first; this computer first among its kind; then in the order they were added.
        devices.sort_by(|a, b| {
            let rank = |d: &DeviceView| (d.kind != "phone", !d.me, d.added_at);
            rank(a).cmp(&rank(b))
        });
        space.roster = roster;
        // The roster is read: the members a sign-in kept until now have done their work.
        space.members = None;
        let account_info = self.account_of(info);
        space.account = account_info.clone();
        self.read.store(true, Ordering::SeqCst);
        self.with_kept(|kept| {
            let id = space.id.clone();
            kept.space = Some(space);
            account::seen(kept, &id, account_info.as_ref());
        });
        self.inner().devices = devices;
        Ok(())
    }

    /// One rotation attempt from `info` (sync-v1 §3.5; the web's `rotateOnce`): every listed device this computer can't seal
    /// to (no label it can open, a changed key) is removed first; then a new key for epoch + 1, sealed to each device's
    /// pinned key with the proof under the current key, every label and the config sealed again under it. In an account's
    /// space only with the account's current key, and sealed to the account too (`envelopes.acct`, `accountEpoch`). No
    /// snapshot inline: with old data on the server the space reports `compactDue`, and a device that still holds the old key
    /// writes one. `409 devices_changed`, `409 epoch` and `409 account_envelope` return to the caller, which reads the space
    /// again. The caller holds the sync lock.
    fn rotate_once_locked(&self, device: &Device, info: &Value) -> Result<()> {
        let space = self.space_now()?;
        let account_info = self.account_of(info);
        if let Some(ai) = &account_info
            && !self.with_kept(|kept| account::holds(kept, &space.id, ai.key_epoch))
        {
            return Err(CantRotate(FINISH_HERE).into());
        }
        // A listed id that is no device's (`me`, the service's word for the caller, or anything that would make another path)
        // goes into no path and gets no key; and a rotation must name every listed device. Only a broken or hostile service
        // lists one: nothing goes on from it.
        if info["devices"].as_array().is_some_and(|ds| ds.iter().any(|d| !d["id"].as_str().is_some_and(is_device_id))) {
            return Err(BadList.into());
        }
        let mut sealable: Vec<(String, Label, Vec<u8>)> = Vec::new();
        let mut removed = false;
        for d in info["devices"].as_array().cloned().unwrap_or_default() {
            let id = d["id"].as_str().unwrap_or_default().to_string();
            if id == device.id {
                sealable.push((id, device.label(), device.pub_bytes()));
                continue;
            }
            match self.label_for(&space, device, &d) {
                // A device signed out here is removed again, never sealed to, while the service still lists it.
                (Some(label), Status::Ok) if !space.removed.contains_key(&id) => {
                    let public = space.roster.get(&id).and_then(|p| unb64(&p.public).ok()).unwrap_or_else(|| label.public.clone());
                    sealable.push((id, label, public));
                }
                _ => {
                    match self.call("DELETE", &format!("/spaces/{}/devices/{id}", space.id), Some(&device.auth()), None) {
                        Ok(_) => {}
                        Err(e) if code_of(&e) == Some("not_found") => {}
                        Err(e) => return Err(e),
                    }
                    removed = true;
                }
            }
        }
        if removed {
            // The list changed: the caller reads it again.
            return Ok(());
        }
        let k = Zeroizing::new(random_bytes(32));
        let epoch = space.epoch + 1;
        let prev = space.key_at(space.epoch).ok_or_else(|| anyhow::anyhow!("no key for the space's epoch"))?;
        let members = sorted_ids(&sealable.iter().map(|(id, _, _)| id.clone()).collect::<Vec<_>>());
        let next_data = data_key(&k, &space.id);
        let mut envelopes = Map::new();
        let mut labels = Map::new();
        for (id, label, public) in &sealable {
            let env = seal_key_envelope(&k, &space.id, epoch, id, public, &members, &prev)?;
            envelopes.insert(id.clone(), serde_json::to_value(env)?);
            labels.insert(id.clone(), serde_json::to_value(seal(&next_data, &space.id, epoch, &place::label(id), &label_doc(label))?)?);
        }
        let mut body = json!({ "epoch": epoch, "labels": labels });
        if let Some(ai) = &account_info {
            let sealed = { self.inner().kept.clone() };
            let Some(env) = account::seal(&sealed, &space.id, epoch, &k, &members, ai.key_epoch)? else {
                return Err(CantRotate(FINISH_HERE).into());
            };
            envelopes.insert(stash_core::link::account::ACCOUNT_KEY_ID.into(), serde_json::to_value(env)?);
            body["accountEpoch"] = json!(ai.key_epoch);
        }
        body["envelopes"] = Value::Object(envelopes);
        let (status, cfg) = self.call("GET", &format!("/spaces/{}/slots/config", space.id), Some(&device.auth()), None)?;
        if status == 200 && !cfg["env"].is_null() {
            // A config this computer can't open (a key it doesn't hold, bad gzip or JSON) must not block the rotation for good:
            // it is replaced by the default, every kind off, with a fresh stamp.
            let doc = serde_json::from_value::<Envelope>(cfg["env"].clone())
                .ok()
                .and_then(|env| open(&space.data_key_at(env.e)?, &space.id, place::CONFIG, &env).ok())
                .unwrap_or_else(|| default_mirror_config(&device.id, self.server_now()));
            body["config"] = serde_json::to_value(seal(&next_data, &space.id, epoch, place::CONFIG, &doc)?)?;
        }
        match self.call("POST", &format!("/spaces/{}/rotate", space.id), Some(&device.auth()), Some(&body)) {
            Ok(_) => {}
            Err(e) if matches!(code_of(&e), Some("devices_changed" | "epoch" | "account_envelope")) => return Ok(()),
            Err(e) => return Err(e),
        }
        let mut next = space.clone();
        next.keys.insert(epoch, b64u(&k));
        next.epoch = epoch;
        next.trim_keys();
        next.roster = sealable
            .iter()
            .map(|(id, label, public)| {
                (id.clone(), RosterEntry { kind: label.kind.clone(), name: label.name.clone(), public: b64u(public) })
            })
            .collect();
        self.put_space(next);
        Ok(())
    }

    /// A write sealed under the current key: rotates first on `409 rotation_due`, walks keys on `409 epoch`, then again.
    fn sealed_write_locked(&self, device: &Device, write: impl Fn(&Space) -> Result<()>) -> Result<()> {
        for attempt in 0..ATTEMPTS {
            let space = self.space_now()?;
            match write(&space) {
                Ok(()) => return Ok(()),
                Err(e) if attempt + 1 < ATTEMPTS && matches!(code_of(&e), Some("rotation_due" | "epoch")) => {
                    let info = self.info(device, &space.id)?;
                    if self.settle_locked(device, info)?.is_none() {
                        return Ok(());
                    }
                }
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    /// Reads the space again (the remote heard of a device it doesn't know, or was refused).
    pub(crate) fn check(&self) -> Result<()> {
        self.refresh()
    }

    /// Reads the space: walks keys forward, rotates when due, opens every device's label (pinning new keys), shows the list.
    pub(crate) fn refresh(&self) -> Result<()> {
        self.guarded(|| self.refresh_locked())
    }

    /// Reads the space, unless it was read since the core started: the core's own first look at what the space says now. It
    /// leaves the window's busy flag and problem line alone (they are an action's), but a `401 revoked` forgets the link.
    pub(crate) fn read_unless_read(&self) -> Result<()> {
        let _op = self.op();
        if self.read.load(Ordering::SeqCst) {
            return Ok(());
        }
        match self.refresh_locked() {
            Err(e) if code_of(&e) == Some("revoked") => {
                self.forget(true);
                Ok(())
            }
            other => other,
        }
    }

    /// [`Link::refresh`] for a caller that holds the sync lock.
    pub(crate) fn refresh_locked(&self) -> Result<()> {
        let Some((device, space)) = self.linked() else {
            self.inner().devices.clear();
            return Ok(());
        };
        let read = self.info(&device, &space.id)?;
        let (info, waits) = match self.settle_locked(&device, read) {
            Ok(info) => (info, None),
            // This computer can't rotate there: the list still shows, with what to do about it.
            Err(e) if e.downcast_ref::<CantRotate>().is_some() => (Some(self.info(&device, &space.id)?), Some(message_of(&e))),
            Err(e) => return Err(e),
        };
        let Some(info) = info else { return Ok(()) };
        self.show_locked(&device, &info)?;
        if let Some(waits) = waits {
            self.inner().problem = Some(waits);
        }
        Ok(())
    }

    /// Signs another device out: it is cut off at once, then the key is rotated so it can't read what comes next (by this
    /// computer when it may: otherwise another device finishes it). Only a device the space lists now, never this computer:
    /// one that isn't listed (any more) is not asked for, and the list is shown as it is.
    fn remove(&self, id: &str) -> Result<()> {
        self.guarded(|| {
            let Some((device, space)) = self.linked() else { return Ok(()) };
            if id == device.id || !is_device_id(id) {
                return Ok(());
            }
            let listed = self.info(&device, &space.id)?;
            if !listed["devices"].as_array().is_some_and(|ds| ds.iter().any(|d| d["id"].as_str() == Some(id))) {
                // Shown as a refresh shows it: caught up first, so no label is "not verified" for a key not held yet.
                return self.refresh_locked();
            }
            // Marked before it goes, and kept until the key moves on: until then the device is never sealed the new key, whatever
            // the service lists (a rotation removes it again first).
            self.mark_removed(&space.id, id);
            match self.call("DELETE", &format!("/spaces/{}/devices/{id}", space.id), Some(&device.auth()), None) {
                Ok(_) => {}
                Err(e) if code_of(&e) == Some("not_found") => {}
                Err(e) => return Err(e),
            }
            let info = self.info(&device, &space.id)?;
            let waits = match self.settle_locked(&device, info) {
                Ok(_) => None,
                Err(e) if e.downcast_ref::<CantRotate>().is_some() => Some(OTHER_FINISHES),
                Err(e) => return Err(e),
            };
            if self.linked().is_some() {
                self.show_locked(&device, &self.info(&device, &space.id)?)?;
            }
            if let Some(waits) = waits {
                self.inner().problem = Some(waits.into());
            }
            Ok(())
        })
    }

    /// Renames this computer: its label, sealed again under the current key (`PUT …/devices/me/label`).
    ///
    /// The space is read and caught up with first (a rotation made when due), so the label is sealed under the key the space
    /// has now: the deployed service takes a label of any epoch, and one sealed under a key a rotation had replaced would
    /// replace the good label the rotation sealed with one no device trusts (the next rotation would then remove this
    /// computer). A rotation can still land between the read and the write: the service (as it will) refuses that label
    /// `409 epoch`, and the write is made again after catching up; one that takes it is read again after the write, and when
    /// its key moved past the one the label was sealed under, this computer catches up and seals it again (a rotation that read
    /// the old label carries the old name forward).
    fn rename(&self, name: &str) -> Result<()> {
        self.guarded(|| {
            let Some((device, space)) = self.linked() else { return Ok(()) };
            let renamed = Device { name: clean_name(name, &device.name), ..device.clone() };
            if self.settle_locked(&device, self.info(&device, &space.id)?)?.is_none() {
                return Ok(());
            }
            for _ in 0..ATTEMPTS {
                let sealed_at = std::cell::Cell::new(None);
                self.sealed_write_locked(&device, |space| {
                    let k = space.key_at(space.epoch).ok_or_else(|| anyhow::anyhow!("no key for the space's epoch"))?;
                    let label_ct = renamed.label_ct(&space.id, space.epoch, &k)?;
                    self.call("PUT", &format!("/spaces/{}/devices/me/label", space.id), Some(&device.auth()), Some(&json!({ "labelCt": label_ct })))?;
                    sealed_at.set(Some(space.epoch));
                    Ok(())
                })?;
                let Some(sealed_at) = sealed_at.get() else { break };
                let info = self.info(&device, &space.id)?;
                if info["epoch"].as_i64().is_none_or(|e| e <= sealed_at) {
                    break;
                }
                if self.settle_locked(&device, info)?.is_none() {
                    break;
                }
            }
            self.with_kept(|kept| {
                kept.device = Some(renamed.clone());
                if let Some(s) = kept.space.as_mut() {
                    s.roster.insert(renamed.id.clone(), renamed.roster_entry());
                }
            });
            if self.linked().is_some() {
                self.show_locked(&renamed, &self.info(&renamed, &space.id)?)?;
            }
            Ok(())
        })
    }

    /// Leaves the space; the library stays as it is. The caller holds the sync lock.
    pub(crate) fn unlink_locked(&self) -> Result<()> {
        if let Some((device, space)) = self.linked() {
            match self.call("DELETE", &format!("/spaces/{}/devices/me", space.id), Some(&device.auth()), None) {
                Ok(_) => {}
                Err(e) if code_of(&e) == Some("revoked") => {}
                Err(e) => return Err(e),
            }
        }
        self.forget(false);
        self.inner().pair = PairStep::Idle;
        Ok(())
    }

    pub(crate) fn unlink(&self) -> Result<()> {
        self.guarded(|| self.unlink_locked())
    }

    /// Leaves the space as this computer's own `ending` (its sign-out): marked in the same step of the sync lock as the request
    /// goes, so if its answer is lost and the link ends later, that is this ending, said as such; and only a read made after
    /// it (in a later step) can show it never landed. A refusal changed nothing: the mark goes back to what it was.
    pub(crate) fn unlink_own(&self, ending: OwnEnding) -> Result<()> {
        self.guarded(|| {
            let before = self.inner().kept.ending;
            self.mark_own_ending(ending)?;
            let left = self.unlink_locked();
            if let Err(e) = &left
                && is_answer(e)
            {
                self.own_ending(before);
            }
            left
        })
    }
}

/// The mirror settings with every kind off (sync-v1 §5.2), stamped `wall`: what replaces a config nobody can open.
pub(crate) fn default_mirror_config(device_id: &str, wall: i64) -> Value {
    json!({
        "kind": "stash-mirror-config",
        "v": 1,
        "at": [wall, 0, device_id],
        "likes": { "dir": "off" },
        "plays": { "dir": "off" },
        "playlists": { "dir": "off", "ids": [], "newOnes": false },
    })
}

// ------------------------------------------------------------------------------------------------ routes

pub(crate) fn route(state: &State, request: &mut Request, path: &str) -> Result<Option<Reply>> {
    if !path.starts_with("/api/link") {
        return Ok(None);
    }
    let link = &state.link;
    let method = request.method().clone();
    let offline = state.offline.load(Ordering::Relaxed);
    let accounts = link.accounts_on();
    let after = |link: &Arc<Link>, done: Result<()>| {
        if let Err(e) = done {
            link.inner().problem = Some(message_of(&e));
        }
        reply_json(200, link.view())
    };
    Ok(Some(match (method, path) {
        (Method::Get, "/api/link") => reply_json(200, link.view()),
        (Method::Post, "/api/link/pair") if offline => {
            link.inner().pair =
                PairStep::Error { message: "Stash is set to work offline. Linking your phone needs the internet.".into() };
            reply_json(200, link.view())
        }
        // Signed in to an account: a code would have this computer join whichever phone scans it and leave the account's
        // space. A phone is added by signing in there instead (D16).
        (Method::Post, "/api/link/pair") if accounts && link.inner().kept.account.is_some() => {
            link.inner().pair = PairStep::Error { message: "To use a phone as the remote, sign in to your Stash on it.".into() };
            reply_json(200, link.view())
        }
        (Method::Post, "/api/link/pair") => {
            link.start(0);
            reply_json(200, link.view())
        }
        (Method::Post, "/api/link/pair/stop") => {
            link.stop();
            reply_json(200, link.view())
        }
        (Method::Post, "/api/link/confirm") => {
            link.confirm();
            reply_json(200, link.view())
        }
        (Method::Post, "/api/link/cancel") => {
            link.start(0);
            reply_json(200, link.view())
        }
        (Method::Post, "/api/link/refresh") => after(link, link.refresh()),
        (Method::Post, "/api/link/unlink") => {
            let left = link.unlink();
            // The mirror's state goes now, not when its thread next looks.
            crate::mirror::forget_if_left(state);
            after(link, left)
        }
        (Method::Post, "/api/link/rename") if accounts => {
            let body = crate::serve::body_json(request)?;
            let name = body["name"].as_str().unwrap_or_default().to_string();
            after(link, link.rename(&name))
        }
        (Method::Post, "/api/link/remove") if accounts => {
            let body = crate::serve::body_json(request)?;
            let id = body["id"].as_str().unwrap_or_default().to_string();
            // A device's id, never `me` (the service's word for the caller) nor anything that would make another path.
            if !is_device_id(&id) {
                return Ok(Some(crate::serve::refuse(400, "a device id")));
            }
            after(link, link.remove(&id))
        }
        (Method::Post, "/api/link/notice/seen") if accounts => {
            link.notice_seen();
            reply_json(200, link.view())
        }
        _ => return Ok(None),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A keep-alive HTTP/1.1 server that answers the requests it is sent, on whichever connection, with `answers` in turn
    /// (raw bytes). Its address.
    fn raw_server(answers: Vec<&'static str>) -> String {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let answers = Arc::new(Mutex::new(answers.into_iter()));
        std::thread::spawn(move || {
            for c in listener.incoming() {
                let Ok(mut c) = c else { return };
                let answers = Arc::clone(&answers);
                std::thread::spawn(move || {
                    let mut seen = Vec::new();
                    let mut buf = [0u8; 4096];
                    loop {
                        let Some(end) = seen.windows(4).position(|w| w == b"\r\n\r\n") else {
                            match c.read(&mut buf) {
                                Ok(0) | Err(_) => return,
                                Ok(n) => seen.extend_from_slice(&buf[..n]),
                            }
                            continue;
                        };
                        let head = String::from_utf8_lossy(&seen[..end]).to_ascii_lowercase();
                        let length = head
                            .lines()
                            .find_map(|l| l.strip_prefix("content-length:"))
                            .and_then(|v| v.trim().parse::<usize>().ok())
                            .unwrap_or(0);
                        while seen.len() < end + 4 + length {
                            match c.read(&mut buf) {
                                Ok(0) | Err(_) => return,
                                Ok(n) => seen.extend_from_slice(&buf[..n]),
                            }
                        }
                        seen.drain(..end + 4 + length);
                        let Some(answer) = answers.lock().unwrap().next() else { return };
                        if c.write_all(answer.as_bytes()).is_err() {
                            return;
                        }
                    }
                });
            }
        });
        base
    }

    /// A server that closes a connection idle for `idle` when the next request on it comes after that, unanswered: the
    /// request crossed the close (the Worker's, at 5 s). Its address.
    fn closing_server(idle: Duration) -> String {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for c in listener.incoming() {
                let Ok(mut c) = c else { return };
                std::thread::spawn(move || {
                    let mut buf = [0u8; 4096];
                    let mut last = None::<std::time::Instant>;
                    loop {
                        let mut seen = Vec::new();
                        while !seen.windows(4).any(|w| w == b"\r\n\r\n") {
                            match c.read(&mut buf) {
                                Ok(0) | Err(_) => return,
                                Ok(n) => seen.extend_from_slice(&buf[..n]),
                            }
                        }
                        if last.is_some_and(|t| t.elapsed() >= idle) {
                            return; // closed, the request unanswered
                        }
                        let ok = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{}";
                        if c.write_all(ok.as_bytes()).is_err() {
                            return;
                        }
                        last = Some(std::time::Instant::now());
                    }
                });
            }
        });
        base
    }

    #[test]
    fn a_connection_idle_past_the_worker_s_close_is_not_sent_on() {
        assert!(REUSE_IDLE < Duration::from_secs(5), "below the Worker's 5 s");
        let base = closing_server(Duration::from_millis(300));
        // The body read to its end, as the core reads every answer: only then is the connection kept for another call.
        let get = |agent: &ureq::Agent| {
            agent.get(&format!("{base}/v1/spaces/s_x")).call().and_then(|mut r| r.body_mut().read_to_string().map(|_| r.status().as_u16()))
        };
        // Reused past the server's close (ureq's own 15 s): the request crossing it gets no answer, and is not sent again.
        let reusing = agent_with(Duration::from_secs(15));
        assert_eq!(get(&reusing).unwrap(), 200);
        std::thread::sleep(Duration::from_millis(400));
        assert!(get(&reusing).is_err(), "sent on the closed connection");
        // Reused only while younger than the close (as the core's agent, at 4 s of the Worker's 5): a new connection.
        let core = agent_with(Duration::from_millis(200));
        assert_eq!(get(&core).unwrap(), 200);
        std::thread::sleep(Duration::from_millis(400));
        assert_eq!(get(&core).unwrap(), 200);
        // A connection still young is reused.
        assert_eq!(get(&core).unwrap(), 200);
    }

    /// Against a local sync Worker (`STASH_SYNC_PROBE=http://127.0.0.1:8796`, `wrangler dev`), which closes a connection idle
    /// for 5 s: calls 4.80 to 5.20 s apart, each one answered. By hand: `cargo test -p stashd five_seconds -- --ignored`.
    #[test]
    #[ignore]
    fn calls_about_five_seconds_apart_are_all_answered_by_a_real_worker() {
        let Ok(base) = std::env::var("STASH_SYNC_PROBE") else { return };
        let http = Http::new(&base);
        let request = SyncRequest::new("GET", "/spaces/s_nonexistent");
        http.send(&request).expect("the first call");
        let mut missed = Vec::new();
        for i in 0..=40 {
            let gap = Duration::from_millis(4_800 + 10 * i);
            std::thread::sleep(gap);
            if let Err(e) = http.send(&request) {
                missed.push(format!("{gap:?}: {}", e.0));
            }
        }
        assert!(missed.is_empty(), "{} of 41 calls got no answer: {missed:#?}", missed.len());
    }

    #[test]
    fn an_empty_204_marked_gzip_is_an_answer() {
        // The sync Worker's 204 to a client that accepts gzip (as ureq does), byte for byte as `wrangler dev` sends it: no
        // body, yet "Content-Encoding: gzip". It answers a removal, the pairing poll while it waits, and an account's
        // deletion; unzipping its nothing fails ("UnexpectedEof"), so its body is never read.
        let worker_204 = "HTTP/1.1 204 No Content\r\nCache-Control: no-store\r\nContent-Encoding: gzip\r\nX-Content-Type-Options: nosniff\r\nX-Stash-Server-Time: 1796001699039\r\n\r\n";
        let ok = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 11\r\nX-Stash-Server-Time: 1796001699040\r\n\r\n{\"epoch\":2}";
        let base = raw_server(vec![worker_204, worker_204, ok, worker_204]);
        let http = Http::new(&base);
        let body = json!({ "proof": "x" });
        let requests = [
            SyncRequest::new("DELETE", "/spaces/s_x/devices/d_y").auth("Stash-Device d_a:t"),
            SyncRequest::new("GET", "/pair/p_x").auth("Stash-Device d_a:t"),
            // The connection a 204 came on is still good for the next call.
            SyncRequest::new("GET", "/spaces/s_x").auth("Stash-Device d_a:t"),
            SyncRequest::new("DELETE", "/account").auth("Stash-Device d_a:t").body(&body),
        ];
        for (i, request) in requests.iter().enumerate() {
            let answer = http.send(request).unwrap_or_else(|e| panic!("{} {}: {}", request.method, request.path, e.0));
            if i == 2 {
                assert_eq!((answer.status, answer.body), (200, json!({ "epoch": 2 })));
                continue;
            }
            assert_eq!(answer.status, 204);
            assert_eq!(answer.body, Value::Null);
            assert_eq!(answer.server_time, Some(1796001699039));
        }
    }

    #[test]
    fn at_most_the_newest_keys_are_kept() {
        let me = Device::new("Stash on test".into());
        let keys: BTreeMap<i64, Vec<u8>> = (1..=40).map(|e| (e, vec![e as u8; 32])).collect();
        let mut space = Space::new("s_test", 40, &keys, &me);
        space.trim_keys();
        assert_eq!(space.keys.len(), KEPT_EPOCHS);
        assert_eq!(space.keys.keys().next(), Some(&(40 - KEPT_EPOCHS as i64 + 1)));
        assert_eq!(space.key_at(40).map(|k| k.to_vec()), Some(vec![40u8; 32]));
        assert_eq!(space.key_at(8), None);
    }

    #[test]
    fn a_kept_link_from_before_accounts_still_reads() {
        // What an earlier build wrote: no account, no members, no notice.
        let me = Device::new("Stash on test".into());
        let space = Space::new("s_test", 3, &BTreeMap::from([(2, vec![2u8; 32]), (3, vec![3u8; 32])]), &me);
        let mut old = serde_json::to_value(Kept { device: Some(me), space: Some(space), ..Kept::default() }).unwrap();
        assert!(old.get("account").is_none() && old["space"].get("members").is_none() && old.get("signed_out").is_none());
        old["space"]["keys"] = json!({ "2": b64u(&[2u8; 32]), "3": b64u(&[3u8; 32]) });
        let kept: Kept = serde_json::from_value(old).unwrap();
        assert!(kept.account.is_none() && !kept.signed_out);
        assert_eq!(kept.space.unwrap().key_at(2).map(|k| k.to_vec()), Some(vec![2u8; 32]));
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("stash-kept-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn linked_kept(name: &str) -> Kept {
        let me = Device::new(name.into());
        let space = Space::new("s_test", 2, &BTreeMap::from([(1, vec![1u8; 32]), (2, vec![2u8; 32])]), &me);
        Kept { device: Some(me), space: Some(space), ..Kept::default() }
    }

    #[test]
    fn a_link_an_earlier_build_kept_in_plain_json_is_sealed_once_and_the_plain_file_goes() {
        let dir = scratch("move");
        let before = linked_kept("Stash on test");
        std::fs::write(dir.join(PLAIN_FILE), serde_json::to_string_pretty(&before).unwrap()).unwrap();

        let link = Link::default();
        link.keep_in(dir.clone());
        let (device, space) = link.linked().expect("still linked after the move");
        let was = before.device.as_ref().unwrap();
        assert_eq!((device.id.as_str(), device.token.as_str()), (was.id.as_str(), was.token.as_str()));
        assert_eq!(space.key_at(1).map(|k| k.to_vec()), Some(vec![1u8; 32]));
        assert!(!dir.join(PLAIN_FILE).exists(), "the plain file goes once the sealed one is written");
        let sealed = std::fs::read(dir.join(SEALED_FILE)).unwrap();
        if cfg!(windows) {
            assert!(!sealed.windows(was.token.len()).any(|w| w == was.token.as_bytes()), "the token is not in clear");
        }

        // The next start reads the sealed file.
        let again = Link::default();
        again.keep_in(dir.clone());
        let (device, space) = again.linked().unwrap();
        assert_eq!((device.id, space.epoch, space.key_at(2).map(|k| k.to_vec())), (was.id.clone(), 2, Some(vec![2u8; 32])));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_the_space_said_of_its_account_is_known_at_the_next_start() {
        let dir = scratch("account-info");
        let info = AccountInfo { name: "listener_one".into(), key_epoch: 2, pw_changed_at: 500 };
        let first = Link::default();
        first.keep_in(dir.clone());
        first.with_kept(|k| {
            *k = linked_kept("Stash on test");
            k.space.as_mut().unwrap().account = Some(info.clone());
        });
        let again = Link::default();
        again.set_accounts(true);
        again.keep_in(dir.clone());
        assert_eq!(again.account_info(), Some(info));
        assert_eq!(again.view()["inAccount"], true);
        // Accounts off: nothing of it is said.
        again.set_accounts(false);
        assert_eq!(again.account_info(), None);
        assert_eq!(again.view()["inAccount"], false);
        // An earlier build's space (no word of an account) reads as none.
        let plain = serde_json::to_value(linked_kept("Old")).unwrap();
        assert!(plain["space"].get("account").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_sealed_file_that_does_not_open_here_is_not_linked_and_is_moved_aside() {
        let dir = scratch("unreadable");
        std::fs::write(dir.join(SEALED_FILE), b"sealed for someone else").unwrap();
        let link = Link::default();
        link.keep_in(dir.clone());
        assert!(link.linked().is_none());
        assert_eq!(set_aside(&dir), vec![b"sealed for someone else".to_vec()], "kept aside, not destroyed");
        assert!(!dir.join(SEALED_FILE).exists());
        // Linking again starts from a new device, in a new sealed file.
        let device = link.device().unwrap();
        let again = Link::default();
        again.keep_in(dir.clone());
        assert_eq!(again.inner().kept.device.as_ref().map(|d| d.id.clone()), Some(device.id));
        // Another one that doesn't open: set aside beside the first, which is never replaced.
        std::fs::write(dir.join(SEALED_FILE), b"sealed on another computer").unwrap();
        Link::default().keep_in(dir.clone());
        let mut copies = set_aside(&dir);
        copies.sort();
        assert_eq!(copies, vec![b"sealed for someone else".to_vec(), b"sealed on another computer".to_vec()]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// What the sealed files set aside in `dir` hold.
    fn set_aside(dir: &std::path::Path) -> Vec<Vec<u8>> {
        std::fs::read_dir(dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().starts_with(UNREADABLE_PREFIX))
            .map(|e| std::fs::read(e.path()).unwrap())
            .collect()
    }

    #[cfg(windows)]
    #[test]
    fn a_kept_file_that_could_not_be_read_stays_and_is_never_written_over() {
        use std::os::windows::fs::OpenOptionsExt as _;
        let dir = scratch("locked");
        let first = Link::default();
        first.keep_in(dir.clone());
        first.with_kept(|k| *k = linked_kept("Stash on test"));
        let good = std::fs::read(dir.join(SEALED_FILE)).unwrap();
        // Another program holds the file with no sharing as the core starts: it can't be read (not "doesn't open here").
        let lock = std::fs::OpenOptions::new().read(true).share_mode(0).open(dir.join(SEALED_FILE)).unwrap();
        let link = Link::default();
        link.keep_in(dir.clone());
        drop(lock);
        assert!(link.linked().is_none(), "nothing read");
        assert!(set_aside(&dir).is_empty(), "not set aside");
        // What this run changes is never written over the file it couldn't read (nor is a device it couldn't keep handed out).
        assert!(link.device().is_err());
        link.with_kept(|k| k.signed_out = true);
        assert!(std::fs::read(dir.join(SEALED_FILE)).unwrap() == good, "written over");
        // The next start reads it whole.
        let again = Link::default();
        again.keep_in(dir.clone());
        assert_eq!(again.linked().map(|(d, _)| d.name), Some("Stash on test".to_string()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A sync service that answers every request `200 {}` and notes each, as `METHOD path`.
    #[derive(Default)]
    struct Noting(Mutex<Vec<String>>);

    impl Transport for Noting {
        fn send(&self, request: &SyncRequest<'_>) -> std::result::Result<SyncAnswer, Unreached> {
            self.0.lock().unwrap().push(format!("{} {}", request.method, request.path));
            Ok(SyncAnswer { status: 200, body: json!({}), retry_after: None, server_time: None })
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_phone_s_space_that_can_t_be_kept_is_never_joined_in_place_of_the_one_kept() {
        use std::os::windows::fs::OpenOptionsExt as _;
        let dir = scratch("join-unkept");
        let link = Link::default();
        link.keep_in(dir.clone());
        link.with_kept(|k| *k = linked_kept("Stash on test"));
        let service = Arc::new(Noting::default());
        link.use_transport(service.clone(), "http://127.0.0.1:9");
        let phone = Device::new("Test phone".into());
        let answer = Answer {
            pair_id: "p".repeat(22),
            kpair: Zeroizing::new(vec![7u8; 32]),
            phone: Label { name: phone.name.clone(), kind: "phone".into(), device_id: phone.id.clone(), public: phone.pub_bytes() },
            space: stash_core::link::keys::SpaceGrant { id: "s_phones".into(), k: vec![3u8; 32], epoch: 1 },
        };
        // The phone's space can't be written (another program holds the file): not joined, and the space kept is not left.
        let lock = std::fs::OpenOptions::new().read(true).share_mode(0).open(dir.join(SEALED_FILE)).unwrap();
        let joined = link.join(&answer);
        drop(lock);
        assert!(joined.is_err_and(|e| e.downcast_ref::<NotKept>().is_some()));
        assert_eq!(link.linked().map(|(_, s)| s.id), Some("s_test".to_string()), "the space in memory moved");
        let calls = service.0.lock().unwrap().clone();
        assert!(!calls.iter().any(|c| c.starts_with("DELETE /spaces/s_test/")), "left the space kept: {calls:?}");
        // The next start reads the space it is still in.
        let again = Link::default();
        again.keep_in(dir.clone());
        assert_eq!(again.linked().map(|(_, s)| s.id), Some("s_test".to_string()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_plain_file_newer_than_the_sealed_one_is_what_counts() {
        // An earlier build ran after this one and linked again: its plain file is the newer word.
        let dir = scratch("newer");
        let sealed = Link::default();
        sealed.keep_in(dir.clone());
        sealed.with_kept(|k| *k = linked_kept("Old"));
        std::thread::sleep(Duration::from_millis(50));
        let newer = linked_kept("Newer");
        std::fs::write(dir.join(PLAIN_FILE), serde_json::to_string(&newer).unwrap()).unwrap();
        let link = Link::default();
        link.keep_in(dir.clone());
        assert_eq!(link.linked().unwrap().0.id, newer.device.unwrap().id);
        assert!(!dir.join(PLAIN_FILE).exists());
        // And a plain file older than the sealed one is out of date: dropped.
        std::fs::write(dir.join(PLAIN_FILE), serde_json::to_string(&linked_kept("Stale")).unwrap()).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        link.with_kept(|_| {});
        let last = Link::default();
        last.keep_in(dir.clone());
        assert_eq!(last.linked().unwrap().0.name, "Newer");
        assert!(!dir.join(PLAIN_FILE).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_sealed_file_a_newer_plain_one_is_sealed_over_is_set_aside_first() {
        let dir = scratch("replaced");
        let sealed = Link::default();
        sealed.keep_in(dir.clone());
        sealed.with_kept(|k| *k = linked_kept("Sealed"));
        let before = std::fs::read(dir.join(SEALED_FILE)).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        std::fs::write(dir.join(PLAIN_FILE), serde_json::to_string(&linked_kept("Newer")).unwrap()).unwrap();
        let link = Link::default();
        link.keep_in(dir.clone());
        assert_eq!(link.linked().map(|(d, _)| d.name), Some("Newer".to_string()));
        // What the sealed file kept (an account's keys among it) is copied aside whole before the newer link is sealed over it.
        let copies: Vec<Vec<u8>> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().starts_with(REPLACED_PREFIX))
            .map(|e| std::fs::read(e.path()).unwrap())
            .collect();
        assert_eq!(copies, vec![before]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn a_newer_plain_file_that_couldn_t_be_read_is_never_dropped_unread() {
        use std::os::windows::fs::OpenOptionsExt as _;
        let dir = scratch("plain-locked");
        let sealed = Link::default();
        sealed.keep_in(dir.clone());
        sealed.with_kept(|k| *k = linked_kept("Sealed"));
        std::thread::sleep(Duration::from_millis(50));
        std::fs::write(dir.join(PLAIN_FILE), serde_json::to_string(&linked_kept("Newer")).unwrap()).unwrap();
        // Another program holds the newer plain file as the core starts: nothing is read, and nothing written this run.
        let lock = std::fs::OpenOptions::new().read(true).share_mode(0).open(dir.join(PLAIN_FILE)).unwrap();
        let link = Link::default();
        link.keep_in(dir.clone());
        drop(lock);
        assert!(link.linked().is_none());
        link.with_kept(|k| k.signed_out = true);
        // The next start reads it, as the newer word.
        let again = Link::default();
        again.keep_in(dir.clone());
        assert_eq!(again.linked().map(|(d, _)| d.name), Some("Newer".to_string()), "the plain file was dropped unread");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_newer_plain_file_this_build_can_t_read_hides_nothing_and_a_half_written_one_goes() {
        let dir = scratch("bad-plain");
        let sealed = Link::default();
        sealed.keep_in(dir.clone());
        sealed.with_kept(|k| *k = linked_kept("Sealed"));
        std::thread::sleep(Duration::from_millis(50));
        // Newer than the sealed file, and not a link this build reads; and what an earlier build was writing when it stopped.
        std::fs::write(dir.join(PLAIN_FILE), b"{ \"device\": ").unwrap();
        std::fs::write(dir.join(format!("{PLAIN_FILE}.part")), br#"{"device":{"token":"a-test-token-not-a-real-one"}}"#).unwrap();
        let link = Link::default();
        link.keep_in(dir.clone());
        assert_eq!(link.linked().map(|(d, _)| d.name), Some("Sealed".to_string()), "the sealed file is read");
        assert!(!dir.join(format!("{PLAIN_FILE}.part")).exists(), "the half-written plain file goes");
        assert!(dir.join(PLAIN_FILE).exists(), "the one it can't read is left as it is");
        // A write keeps the link (it isn't replaced by an empty one).
        link.with_kept(|k| k.signed_out = false);
        let again = Link::default();
        again.keep_in(dir.clone());
        assert_eq!(again.linked().map(|(d, _)| d.name), Some("Sealed".to_string()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_device_that_can_t_be_kept_is_never_handed_out() {
        // Nowhere to keep it (no folder): no device, nothing kept in memory either.
        let nowhere = Link::default();
        assert!(nowhere.device().is_err());
        assert!(nowhere.kept().device.is_none());
        assert!(nowhere.try_with_kept(|k| k.signed_out = true).is_err());
        assert!(!nowhere.kept().signed_out, "a change that wasn't written doesn't stand");
        // Kept: the same device every time, from the file too.
        let dir = scratch("device");
        let link = Link::default();
        link.keep_in(dir.clone());
        let device = link.device().unwrap();
        assert_eq!(link.device().unwrap().id, device.id);
        let again = Link::default();
        again.keep_in(dir.clone());
        assert_eq!(again.device().unwrap().token, device.token);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_kept_document_that_doesn_t_read_is_logged_without_its_values() {
        let doc = br#"{"device":{"id":"d_x","token":"a-SECRET-test-token","secret":7,"pub":"p","name":"n"}}"#;
        let e = serde_json::from_slice::<Kept>(doc).err().expect("not a kept document");
        assert!(e.to_string().contains("7") || e.to_string().contains("SECRET"), "serde quotes what it met: {e}");
        let said = unread_why(&e);
        assert!(!said.contains("SECRET") && !said.contains("token") && !said.contains('7'), "{said}");
        assert!(said.starts_with("Data at line 1"), "{said}");
        let e = serde_json::from_slice::<Kept>(br#"{"device":{"token":"a-SECRET-test-token""#).err().expect("cut short");
        assert!(!unread_why(&e).contains("SECRET"));
    }

    #[test]
    fn a_computer_goes_by_the_system_s_name_for_it() {
        assert_eq!(stash_on("DESKTOP-4K2"), "Stash on DESKTOP-4K2");
        assert_eq!(stash_on("Ann's MacBook Air\n"), "Stash on Ann's MacBook Air");
        assert_eq!(stash_on("anns-macbook-air.local\n"), "Stash on anns-macbook-air");
        for nameless in ["", " \n", "localhost\n", "localhost.localdomain", "Localhost.local"] {
            assert_eq!(stash_on(nameless), "Stash on this computer", "{nameless:?}");
        }
        assert_eq!(stash_on(&"a".repeat(200)).chars().count(), MAX_LABEL);
    }

    #[cfg(not(windows))]
    #[test]
    fn a_mac_or_linux_computer_is_told_from_another_by_its_own_name() {
        let name = computer_name();
        assert!(name.starts_with("Stash on ") && name != "Stash on this computer", "{name}");
    }

    #[test]
    fn the_live_socket_is_where_the_service_is() {
        assert_eq!(ws_of("https://sync.example.test/"), "wss://sync.example.test");
        assert_eq!(ws_of("http://127.0.0.1:8796"), "ws://127.0.0.1:8796");
    }
}
