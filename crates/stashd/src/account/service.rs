//! What the listener does with a Stash account on this computer (the web's `AccountService`, stash-player
//! `src/lib/sync/account.ts`, with the phone's fixes; the desktop plan 2026-11-29 §3): create one, sign in with the Stash name
//! and the password or the recovery code, a new recovery code, a new password, the listening choice, sign out everywhere,
//! delete the account, sign out of this computer. The routes are `/api/account/*`.
//!
//! Everything that reads what is kept, calls the service and stores what came of it holds the link's sync lock for that step
//! ([`Link::op`]), as the link's own reads and rotations do: a reset, a rotation and a new vault never interleave. Argon2id
//! runs outside it. A request the service answered yes to is finished by the core whatever the window does meanwhile.

use std::collections::HashSet;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::Result;
use serde_json::{Value, json};
use stash_core::link::account::{
    AccountCryptoError, KDF_DEFAULT, Kdf, PasswordKeys, VaultKind, account_key_from_pkcs8, derive_password, derive_recovery,
    is_account_name, is_recovery_code, is_reserved, new_recovery_code, open_account_key, open_vault, read_kdf, seal_account_key,
    seal_vault, written_code,
};
use stash_core::link::crypto::{b64u, random_bytes, unb64};
use stash_core::link::keys::KeyPair;
use stash_core::link::passwords::{password_problem, problem_words};
use stash_core::link::transport::{SyncRequest, Unreached};
use tiny_http::{Method, Request};
use zeroize::Zeroizing;

use super::{AccountRecord, PendingKey, RecordChoice, promoted, reconciled};
use crate::link::{Device, Link, NOT_KEPT, NotKept, OwnEnding, Refused, Space, code_of, is_answer};
use crate::serve::{Reply, SecretBody, State, reply_json};

/// Which wording of the listening choice the window shows ("Share my listening" / "Keep it private"), stored with the answer:
/// the web's, whose words the window uses.
pub(crate) const RECORD_WORDING: &str = "2026-11-28";
/// What a taken name reads as when this computer may have made that account itself (its answer was lost).
pub(crate) const TAKEN_MAYBE_MINE: &str = "That name is taken. If you just made this account, sign in with it.";
pub(crate) const OFFLINE: &str = "Stash is set to work offline. Signing in needs the internet.";
const FAILED: &str = "Something went wrong. Try again.";
const COULDNT_OPEN: &str = "Couldn't open your Stash. Nothing was changed. Try again later.";
const STALE: &str = "Your Stash has a new key that this computer doesn\u{2019}t hold. Sign in again here first.";
const UNFINISHED: &str = "Your last \u{201c}Sign out everywhere\u{201d} didn\u{2019}t finish. Do it again first.";
const NOT_SIGNED_IN: &str = "This computer is no longer signed in.";
/// Sign-ins tried when the space's key moves between the sign-in and the join (or the join's answer is lost).
const SIGN_IN_TRIES: usize = 3;

// ------------------------------------------------------------------------------------------------ errors

/// What the window reads for a failure: a code, the listener's words, how long to wait, and whether a taken name may be the
/// listener's own (a sign-up whose answer was lost).
#[derive(Debug, Clone)]
pub(crate) struct AccountError {
    pub(crate) code: &'static str,
    pub(crate) message: String,
    pub(crate) retry_after: Option<u64>,
    pub(crate) maybe_mine: bool,
}

impl AccountError {
    pub(crate) fn new(code: &'static str, message: impl Into<String>) -> AccountError {
        AccountError { code, message: message.into(), retry_after: None, maybe_mine: false }
    }

    fn reply(&self) -> Reply {
        let mut body = json!({ "code": self.code, "message": self.message, "error": { "code": self.code, "message": self.message } });
        if let Some(s) = self.retry_after {
            body["retryAfter"] = json!(s);
        }
        if self.maybe_mine {
            body["maybeMine"] = json!(true);
        }
        reply_json(400, body)
    }
}

impl std::fmt::Display for AccountError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}
impl std::error::Error for AccountError {}

fn stale() -> anyhow::Error {
    AccountError::new("stale", STALE).into()
}
fn unfinished() -> anyhow::Error {
    AccountError::new("unfinished", UNFINISHED).into()
}
fn failed() -> anyhow::Error {
    AccountError::new("failed", FAILED).into()
}
fn none() -> anyhow::Error {
    AccountError::new("none", NOT_SIGNED_IN).into()
}

/// "45 seconds", "2 minutes", "1 hour": how long a `429 wait` asks for, rounded up.
pub(crate) fn wait_text(seconds: u64) -> String {
    let s = seconds.max(1);
    let plural = |n: u64, one: &str| if n == 1 { format!("1 {one}") } else { format!("{n} {one}s") };
    if s < 60 {
        return plural(s, "second");
    }
    let m = s.div_ceil(60);
    if m < 60 {
        return plural(m, "minute");
    }
    plural(m.div_ceil(60), "hour")
}

/// Which secret a refused sign-in was made with (one message for the name and the secret together).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Secret {
    Password,
    Code,
}

fn denied(secret: Secret) -> AccountError {
    AccountError::new(
        "denied",
        match secret {
            Secret::Password => "That name and password don't match.",
            Secret::Code => "That name and recovery code don't match.",
        },
    )
}

/// The error the listener reads for anything a call can answer (the web's `mapped`).
fn mapped(e: anyhow::Error, secret: Secret) -> AccountError {
    let e = match e.downcast::<AccountError>() {
        Ok(a) => return a,
        Err(e) => e,
    };
    if e.downcast_ref::<Unreached>().is_some() {
        return AccountError::new("offline", "Can't reach Stash right now. Try again in a minute.");
    }
    if e.downcast_ref::<AccountCryptoError>().is_some() {
        return AccountError::new("unsupported", "This computer can't open that account. Update Stash and try again.");
    }
    if e.downcast_ref::<NotKept>().is_some() {
        return AccountError::new("failed", NOT_KEPT);
    }
    if let Some(r) = e.downcast_ref::<Refused>() {
        return match r.code.as_str() {
            "denied" => denied(secret),
            "wait" => {
                let s = r.retry_after.filter(|s| *s > 0).unwrap_or(60);
                AccountError { retry_after: Some(s), ..AccountError::new("wait", format!("Too many tries. Try again in {}.", wait_text(s))) }
            }
            "taken" => AccountError::new("taken", "That name is taken. Try another."),
            "full" => AccountError::new("full", "Your account already has 7 browsers and computers. Sign one out first, then sign in here."),
            "has_account" => AccountError::new(
                "linked",
                "This computer is linked to devices that already have an account. Sign in to it instead.",
            ),
            "rate_limited" | "daily_limit" => AccountError::new("busy", "Too many tries. Try again in a few minutes."),
            "no_account" | "revoked" => AccountError::new("none", NOT_SIGNED_IN),
            _ => AccountError::new("failed", FAILED),
        };
    }
    AccountError::new("failed", FAILED)
}

fn check_password(password: &str, name: &str) -> Result<()> {
    match password_problem(password, name) {
        Some(p) => Err(AccountError::new("password", problem_words(p)).into()),
        None => Ok(()),
    }
}

fn num(v: &Value) -> Option<i64> {
    v.as_i64().filter(|n| *n >= 0)
}

fn is_space_id(s: &str) -> bool {
    s.len() == 24 && s.starts_with("s_") && s[2..].bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

// ------------------------------------------------------------------------------------------------ the service

/// The last sign-up request as it was sent, so the same one goes again when its answer was lost (the server then answers as
/// the first time). `authKey` is added as it goes, never kept in the body.
struct Sent {
    name: String,
    share: bool,
    space: String,
    body: Value,
    /// A new space minted for the sign-up: its id and key.
    fresh: Option<(String, Zeroizing<Vec<u8>>)>,
}

/// A sign-up being made: the keys from the password (one Argon2id run, kept while the name is retried, D19) and the account's
/// new key pair. Wiped when the listener leaves the sign-up or it is made.
struct Draft {
    password: Zeroizing<String>,
    kdf: Kdf,
    keys: PasswordKeys,
    account: KeyPair,
    sent: Option<Sent>,
}

#[derive(Default)]
pub(crate) struct Accounts {
    draft: Mutex<Option<Draft>>,
    /// Names this computer asked to make an account of and never heard back about: the request may have landed, so a
    /// `taken` for one of them may be the listener's own account (kept apart from the draft: leaving the sign-up wipes that).
    unanswered: Mutex<HashSet<String>>,
    creating: AtomicBool,
    discard_asked: AtomicBool,
    /// The recovery code on screen, until it is registered or the listener moves on. Never stored.
    shown: Mutex<Option<Zeroizing<String>>>,
    busy: AtomicBool,
    /// The Argon2id parameters a new account (or a "sign out everywhere") uses, and the least a new password is derived with.
    /// Tests pass the smallest the server allows.
    kdf_base: Mutex<Option<(u32, u32, u32)>>,
    /// Where "Save as a file" writes the recovery code without asking (tests and local runs): no dialog is shown then.
    save_to: Mutex<Option<std::path::PathBuf>>,
}

fn call(link: &Link, method: &str, path: &str, auth: Option<&str>, space: Option<&str>, body: Option<&Value>) -> Result<Value> {
    let mut r = SyncRequest::new(method, path).auth_opt(auth);
    r.space = space;
    r.body = body;
    link.send(r).map(|(_, b)| b)
}

/// The account this computer is signed in to, with its device and space.
fn mine(link: &Link) -> Result<(AccountRecord, Device, Space)> {
    let kept = link.kept();
    match (kept.account, kept.device, kept.space) {
        (Some(a), Some(d), Some(s)) if s.id == a.space_id => Ok((a, d, s)),
        _ => Err(none()),
    }
}

/// Writes `f` over the account record, if this computer is still signed in to that space: read and written in one step of
/// the sync lock, so a field another step wrote meanwhile is never undone by a record read earlier.
fn patch(link: &Link, space_id: &str, f: impl FnOnce(&AccountRecord) -> AccountRecord) {
    let _op = link.op();
    link.with_kept(|k| {
        if let Some(a) = k.account.as_ref().filter(|a| a.space_id == space_id) {
            k.account = Some(f(a));
        }
    });
}

fn put_account(link: &Link, a: &AccountRecord) {
    link.with_kept(|k| k.account = Some(a.clone()));
}

/// The parameters the account's keys are derived with (`start`), checked against what this computer accepts.
fn start(link: &Link, name: &str) -> Result<Kdf> {
    let b = call(link, "POST", "/account/start", None, None, Some(&json!({ "name": name })))?;
    Ok(read_kdf(&b["kdf"])?)
}

/// The record to seal a vault with, checked against the account just before (sync-v1 §11.2 "Pinned"; the web's `current`):
/// a vault sealed with an older key opens, at every later sign-in, to a key that isn't the account's. Asks the account which
/// key it is on; when that isn't this record's, the space too, where this computer's own reset is taken up. Still not this
/// record's: stale (sign in again) or unfinished (this computer's own reset is half way: do it again). The caller holds the
/// sync lock, through the seal and the request that sends it.
fn current(link: &Link, a: &AccountRecord, d: &Device) -> Result<AccountRecord> {
    if a.stale {
        return Err(stale());
    }
    let auth = d.auth();
    let b = call(link, "GET", "/account", Some(&auth), Some(&a.space_id), None)?;
    let mut said = num(&b["keyEpoch"]);
    if said == Some(a.key_epoch) {
        return Ok(a.clone());
    }
    let mut rec = a.clone();
    let info = call(link, "GET", &format!("/spaces/{}", a.space_id), Some(&auth), None, None)?;
    let space = num(&info["account"]["keyEpoch"]);
    if let Some(space) = space
        && let Some(next) = reconciled(&rec, space)
    {
        rec = next;
        put_account(link, &rec);
    }
    // An account's answer that names no key (an older server): the space's word is all there is.
    if said.is_none() {
        said = space;
    }
    if rec.stale {
        return Err(stale());
    }
    if said != Some(rec.key_epoch) {
        if rec.pending.is_some() {
            return Err(unfinished());
        }
        rec.stale = true;
        put_account(link, &rec);
        return Err(stale());
    }
    Ok(rec)
}

/// What one try of "sign out everywhere" learned about the pending pair whose public half is `public` (the web's
/// `settlePending`).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pending {
    /// No answer: it may be the account's key now. Kept, and never dropped on a later refusal.
    Unsure,
    /// Refused, and no try with it went unanswered: no server holds it.
    Drop,
    /// Refused and tried again at once, or an earlier call's pair.
    Keep,
}

fn settle_pending(link: &Link, public: &str, how: Pending) {
    if how == Pending::Keep {
        return;
    }
    link.with_kept(|k| {
        let Some(a) = k.account.as_mut() else { return };
        let Some(p) = a.pending.as_mut().filter(|p| p.public == public) else { return };
        match how {
            Pending::Unsure => p.unsure = true,
            // Another try with the same pair went unanswered meanwhile: it may have landed.
            Pending::Drop if p.unsure => {}
            _ => a.pending = None,
        }
    });
}

/// Ends with the flag that says this computer is ending its own link (no "signed out on another device" for it).
struct EndingOwn<'l>(&'l Link);

impl<'l> EndingOwn<'l> {
    fn new(link: &'l Link) -> EndingOwn<'l> {
        link.ending_own.store(true, Ordering::SeqCst);
        EndingOwn(link)
    }
}

impl Drop for EndingOwn<'_> {
    fn drop(&mut self) {
        self.0.ending_own.store(false, Ordering::SeqCst);
    }
}

impl Accounts {
    fn kdf_base(&self) -> (u32, u32, u32) {
        self.kdf_base.lock().unwrap().unwrap_or(KDF_DEFAULT)
    }

    /// The Argon2id parameters new keys are made with (tests: the smallest the server allows).
    pub(crate) fn set_kdf_base(&self, base: (u32, u32, u32)) {
        *self.kdf_base.lock().unwrap() = Some(base);
    }

    /// "Save as a file" writes to `file` without showing the save dialog (tests, local runs).
    pub(crate) fn set_save_to(&self, file: std::path::PathBuf) {
        *self.save_to.lock().unwrap() = Some(file);
    }

    /// Where the listener chose to save the recovery code: the system's own save dialog, on the computer the core runs on
    /// (None: cancelled), or the file a test named.
    fn code_file_target(&self) -> Option<std::path::PathBuf> {
        if let Some(file) = self.save_to.lock().unwrap().clone() {
            return Some(file);
        }
        rfd::FileDialog::new()
            .set_title("Save your recovery code")
            .set_file_name("stash-recovery-code.txt")
            .add_filter("Text", &["txt"])
            .save_file()
    }

    /// Runs `f` with the busy flag, refused while Stash works offline; every failure comes out as an [`AccountError`].
    fn run<T>(&self, state: &State, secret: Secret, f: impl FnOnce() -> Result<T>) -> std::result::Result<T, AccountError> {
        if state.offline.load(Ordering::Relaxed) {
            return Err(AccountError::new("offline", OFFLINE));
        }
        self.busy.store(true, Ordering::SeqCst);
        let out = f();
        self.busy.store(false, Ordering::SeqCst);
        out.map_err(|e| mapped(e, secret))
    }

    // -------------------------------------------------------------------------------------------- create

    /// Makes the account (sync-v1 §11.5). Not linked: a new space with this computer in it. Linked: the space it is in becomes
    /// the account's and nothing moves (its phone is then a member without the account's key until it signs in, D20). `share`
    /// is the listening choice. No recovery code yet: one is registered once the listener says they saved it.
    fn create(&self, state: &State, name: &str, password: &str, share: bool) -> std::result::Result<(), AccountError> {
        if !is_account_name(name) {
            return Err(AccountError::new("name", "3 to 24 letters, numbers or _"));
        }
        if is_reserved(name) {
            return Err(AccountError::new("taken", "That name is taken. Try another."));
        }
        check_password(password, name).map_err(|e| mapped(e, Secret::Password))?;
        let link = &state.link;
        self.creating.store(true, Ordering::SeqCst);
        let out = self.run(state, Secret::Password, || {
            for i in 0.. {
                // A linked computer first settles its key (a rotation due, an epoch it missed): the account's envelope is of
                // the current one.
                if link.linked().is_some() {
                    let _ = link.refresh();
                }
                // Argon2id outside the sync lock (once per password: a try again keeps what it made).
                self.draft_for(password)?;
                let made = {
                    let _op = link.op();
                    self.create_once(link, name, password, share)
                };
                match made {
                    Ok(fresh) => {
                        if fresh {
                            link.changed.fetch_add(1, Ordering::SeqCst);
                        }
                        break;
                    }
                    Err(e) if i < 2 && matches!(code_of(&e), Some("rotation_due" | "epoch")) => continue,
                    Err(e) => return Err(e),
                }
            }
            // Made: nothing of the sign-up is kept in memory.
            self.wipe_draft();
            let _ = link.refresh();
            Ok(())
        });
        self.creating.store(false, Ordering::SeqCst);
        // The listener left while this was on its way: what was asked for then is done now.
        if self.discard_asked.swap(false, Ordering::SeqCst) {
            self.wipe_draft();
        }
        out
    }

    /// The listener left the sign-up: the password and what was derived from it go. While a create runs, when it ends.
    fn discard(&self) {
        *self.shown.lock().unwrap() = None;
        if self.creating.load(Ordering::SeqCst) {
            self.discard_asked.store(true, Ordering::SeqCst);
            return;
        }
        self.wipe_draft();
    }

    fn wipe_draft(&self) {
        // Every secret of the draft is wiped as it drops (Zeroizing, and the key pair's own).
        *self.draft.lock().unwrap() = None;
    }

    /// The sign-up's keys for `password`: made once (Argon2id, never under the sync lock), kept while the name is retried.
    /// Another password: what the last one made is of no use.
    fn draft_for(&self, password: &str) -> Result<()> {
        if self.draft.lock().unwrap().as_ref().is_some_and(|d| d.password.as_str() == password) {
            return Ok(());
        }
        let kdf = Kdf::new(self.kdf_base());
        let keys = derive_password(password, &kdf)?;
        *self.draft.lock().unwrap() =
            Some(Draft { password: Zeroizing::new(password.to_string()), kdf, keys, account: KeyPair::generate(), sent: None });
        Ok(())
    }

    /// One sign-up request, with the draft [`Self::draft_for`] made. True when it made a new space. The caller holds the
    /// sync lock.
    fn create_once(&self, link: &Link, name: &str, password: &str, share: bool) -> Result<bool> {
        let d = link.device()?;
        let space = link.kept().space;
        let space_tag = space.as_ref().map(|s| format!("{}@{}", s.id, s.epoch)).unwrap_or_default();
        let mut slot = self.draft.lock().unwrap();
        let Some(draft) = slot.as_mut().filter(|d| d.password.as_str() == password) else { return Err(failed()) };
        let same = draft.sent.as_ref().is_some_and(|s| s.name == name && s.share == share && s.space == space_tag);
        if !same {
            let pkcs8 = draft.account.to_pkcs8();
            let mut body = json!({
                "name": name,
                "kdf": draft.kdf,
                "vaultPw": seal_vault(&draft.keys.wrap_key, &pkcs8, name, VaultKind::Password)?,
                "pub": b64u(&draft.account.public),
                "record": { "on": share, "wording": RECORD_WORDING },
            });
            let fresh = match &space {
                Some(s) => {
                    let k = s.key_at(s.epoch).ok_or_else(failed)?;
                    let mut members: Vec<String> = s.roster.keys().cloned().collect();
                    if !members.contains(&d.id) {
                        members.push(d.id.clone());
                    }
                    body["envelope"] = serde_json::to_value(seal_account_key(&k, &s.id, s.epoch, &members, &draft.account)?)?;
                    body["space"] = json!({ "id": s.id });
                    None
                }
                None => {
                    // The space id is minted here: it is the salt of the data key and part of every AAD.
                    let id = format!("s_{}", b64u(&random_bytes(16)));
                    let k = Zeroizing::new(random_bytes(32));
                    let label_ct = d.label_ct(&id, 1, &k)?;
                    body["envelope"] = serde_json::to_value(seal_account_key(&k, &id, 1, std::slice::from_ref(&d.id), &draft.account)?)?;
                    body["space"] = json!({ "create": { "id": id, "device": {
                        "id": d.id, "type": "desktop", "pub": d.public, "tokenHash": d.token_hash(), "labelCt": label_ct,
                    } } });
                    Some((id, k))
                }
            };
            draft.sent = Some(Sent { name: name.into(), share, space: space_tag, body, fresh });
        }
        let sent = draft.sent.as_ref().expect("set above");
        // The proof goes in a copy of the request wiped as it drops.
        let mut body = SecretBody(sent.body.clone());
        body.0["authKey"] = json!(b64u(&draft.keys.auth_key));
        let answered = call(link, "POST", "/account", Some(&d.auth()), None, Some(&body));
        drop(body);
        let r = match answered {
            Ok(r) => r,
            Err(e) => {
                // A refusal (4xx) is an answer: nothing was made. No answer, or a 5xx on the way, leaves it open.
                let mut unanswered = self.unanswered.lock().unwrap();
                if !is_answer(&e) {
                    unanswered.insert(name.to_string());
                } else if code_of(&e) == Some("taken") && unanswered.contains(name) {
                    return Err(AccountError { maybe_mine: true, ..AccountError::new("taken", TAKEN_MAYBE_MINE) }.into());
                }
                return Err(e);
            }
        };
        self.unanswered.lock().unwrap().remove(name);
        let space_id = match (&sent.fresh, &space) {
            (Some((id, _)), _) => id.clone(),
            (None, Some(s)) => s.id.clone(),
            (None, None) => return Err(failed()),
        };
        if r["spaceId"].as_str() != Some(space_id.as_str()) {
            return Err(failed());
        }
        let now = link.server_now();
        let created_at = num(&r["createdAt"]).unwrap_or(now);
        let record = AccountRecord {
            name: name.into(),
            space_id: space_id.clone(),
            key_epoch: num(&r["keyEpoch"]).filter(|e| *e > 0).unwrap_or(1),
            public: b64u(&draft.account.public),
            pkcs8: b64u(&draft.account.to_pkcs8()),
            pw_changed_at: created_at,
            adopt_pw_changed_at: false,
            record: Some(RecordChoice { on: share, wording: RECORD_WORDING.into(), at: None }),
            recovery: false,
            created_at: Some(created_at),
            expires_at: num(&r["expiresAt"]).filter(|e| *e > 0),
            must_set_password: false,
            password_changed: false,
            pending: None,
            stale: false,
        };
        let fresh = sent.fresh.as_ref().map(|(id, k)| Space::new(id, 1, &std::collections::BTreeMap::from([(1, k.to_vec())]), &d));
        let made = fresh.is_some();
        // The space (when new) and the account in one write. One that fails is tried again by the listener: the same request
        // goes, which the server answers as the first time.
        link.try_with_kept(|kept| {
            if let Some(space) = fresh {
                kept.space = Some(space);
            }
            kept.account = Some(record);
            kept.signed_out = false;
        })?;
        Ok(made)
    }

    // -------------------------------------------------------------------------------------------- the recovery code

    /// A new recovery code to show, as it is written. Nothing is registered until it is saved (so skipping leaves the account
    /// without one).
    fn new_code(&self) -> Zeroizing<String> {
        let code = new_recovery_code();
        let written = written_code(&code);
        *self.shown.lock().unwrap() = Some(code);
        written
    }

    /// Registers the code on screen (or `typed`) as the account's recovery code: the old one, if any, stops working.
    fn save_code(&self, state: &State, typed: Option<&str>) -> std::result::Result<(), AccountError> {
        let code = match typed {
            Some(t) if is_recovery_code(t) => Zeroizing::new(t.to_string()),
            Some(_) => return Err(AccountError::new("failed", FAILED)),
            None => self.shown.lock().unwrap().clone().ok_or_else(|| AccountError::new("failed", FAILED))?,
        };
        let link = &state.link;
        self.run(state, Secret::Code, || {
            if mine(link)?.0.stale {
                return Err(stale());
            }
            // The check, the seal and the request in one step of the lock: the vault holds the account's own key. The salt is
            // read in it too: the code's proof is derived with the account's salt, which a reset replaces.
            let _op = link.op();
            let (a, d, _) = mine(link)?;
            let cur = current(link, &a, &d)?;
            let kdf = start(link, &cur.name)?;
            let rec = derive_recovery(&code, &kdf.salt)?;
            let vault_rc = seal_vault(&rec.rec_wrap, &unb64(&cur.pkcs8)?, &cur.name, VaultKind::Recovery)?;
            let body = SecretBody(json!({ "recAuth": b64u(&rec.rec_auth), "vaultRc": vault_rc }));
            call(link, "PUT", "/account/recovery", Some(&d.auth()), Some(&cur.space_id), Some(&body))?;
            put_account(link, &AccountRecord { recovery: true, ..cur });
            Ok(())
        })?;
        *self.shown.lock().unwrap() = None;
        Ok(())
    }

    /// The code on screen as a text file (the web's `saveCodeFile` words), for the core's save dialog.
    fn code_file(&self, state: &State) -> Option<Zeroizing<String>> {
        let code = self.shown.lock().unwrap().clone()?;
        let name = state.link.kept().account.map(|a| a.name).unwrap_or_default();
        Some(code_text(&name, &code))
    }

    // -------------------------------------------------------------------------------------------- sign in

    /// Signs in with the Stash name and the password, or the recovery code (sync-v1 §11.5). With the code, a new password is
    /// required next (stored with the sign-in). When this computer was linked the old way, that link ends once the account's
    /// space and record are stored (the window asked first, D17).
    fn sign_in(&self, state: &State, name: &str, password: Option<&str>, code: Option<&str>) -> std::result::Result<(), AccountError> {
        let secret = if code.is_some() { Secret::Code } else { Secret::Password };
        let ok = match (password, code) {
            (_, Some(c)) => is_recovery_code(c),
            (Some(p), None) => !p.is_empty(),
            (None, None) => false,
        };
        if !is_account_name(name) || !ok {
            return Err(denied(secret));
        }
        let link = &state.link;
        self.run(state, secret, || {
            let mut keys: Option<(Kdf, PasswordKeys)> = None;
            for i in 0..SIGN_IN_TRIES {
                let kdf = start(link, name)?;
                let (proof, wrap) = match code {
                    Some(c) => {
                        let r = derive_recovery(c, &kdf.salt)?;
                        (r.rec_auth, r.rec_wrap)
                    }
                    None => {
                        // One Argon2id run per parameters: a second try reuses it.
                        if keys.as_ref().map(|(k, _)| k) != Some(&kdf) {
                            keys = Some((kdf.clone(), derive_password(password.unwrap_or_default(), &kdf)?));
                        }
                        let pw = &keys.as_ref().expect("set above").1;
                        (pw.auth_key.clone(), pw.wrap_key.clone())
                    }
                };
                let again = {
                    let _op = link.op();
                    self.sign_in_once(link, name, secret, &proof, &wrap)?
                };
                if !again {
                    let _ = link.refresh();
                    return Ok(());
                }
                if i + 1 == SIGN_IN_TRIES {
                    break;
                }
            }
            Err(failed())
        })
    }

    /// One sign-in. True: sign in again (the space's key moved before the join, or the join's answer was lost: the next try is
    /// then `member` and adopted, so no ghost device is left). The caller holds the sync lock.
    fn sign_in_once(&self, link: &Link, name: &str, secret: Secret, proof: &[u8], wrap: &[u8]) -> Result<bool> {
        let d = link.device()?;
        let proof_field = if secret == Secret::Code { "recAuth" } else { "authKey" };
        let body = SecretBody(json!({
            "name": name,
            proof_field: b64u(proof),
            "device": { "id": d.id, "type": "desktop", "pub": d.public, "tokenHash": d.token_hash() },
        }));
        let b = call(link, "POST", "/account/login", None, None, Some(&body))?;
        // The server accepted the proof: what it handed over must now open and prove itself, or nothing is kept or joined.
        let couldnt = || anyhow::Error::from(AccountError::new("failed", COULDNT_OPEN));
        fn sound<T>(r: std::result::Result<T, AccountCryptoError>) -> Result<T> {
            r.map_err(|_| AccountError::new("failed", COULDNT_OPEN).into())
        }
        let space_id = b["spaceId"].as_str().filter(|s| is_space_id(s)).ok_or_else(couldnt)?.to_string();
        let public = b["pub"].as_str().ok_or_else(couldnt)?;
        let which = if secret == Secret::Code { VaultKind::Recovery } else { VaultKind::Password };
        let account = sound(open_vault(wrap, &b["vault"], name, which).and_then(|p| account_key_from_pkcs8(&p)))?;
        if b64u(&account.public) != public {
            return Err(couldnt());
        }
        // A "sign out everywhere" reached the account and not yet its space: there is nothing to open for a moment.
        if b["envelope"].is_null() || !b["ticket"].is_string() {
            return Err(AccountError::new("pending", "Your Stash is being signed out on another device. Try again in a minute.").into());
        }
        let cur = sound(open_account_key(&b["envelope"], &space_id, &account))?;
        if Some(cur.epoch) != b["epoch"].as_i64() {
            return Err(couldnt());
        }
        let mut keys = std::collections::BTreeMap::from([(cur.epoch, cur.k.to_vec())]);
        // Earlier epochs that still seal stored data: kept to read them. One that doesn't open is data this computer can't
        // read, nothing more.
        for env in b["older"].as_array().cloned().unwrap_or_default() {
            if let Ok(o) = open_account_key(&env, &space_id, &account)
                && o.epoch < cur.epoch
            {
                keys.insert(o.epoch, o.k.to_vec());
            }
        }
        let old = link.kept().space;
        let moving = old.as_ref().map(|o| o.id.as_str()) != Some(space_id.as_str());
        let space = if moving {
            let label_ct = d.label_ct(&space_id, cur.epoch, &cur.k)?;
            let join = json!({ "ticket": b["ticket"], "labelCt": label_ct });
            match call(link, "POST", &format!("/spaces/{space_id}/join"), Some(&d.auth()), None, Some(&join)) {
                Ok(_) => {}
                Err(e) if code_of(&e) == Some("epoch") => return Ok(true),
                // Already in the space: an earlier try's join landed and its answer was lost, or a code added it.
                Err(e) if code_of(&e) == Some("member") => {}
                Err(e) if !is_answer(&e) => return Ok(true),
                Err(e) => return Err(e),
            }
            let mut s = Space::new(&space_id, cur.epoch, &keys, &d);
            let mut members = cur.members.clone();
            if !members.contains(&d.id) {
                members.push(d.id.clone());
            }
            s.members = Some(members);
            s
        } else {
            let mut s = old.clone().expect("not moving: linked to it");
            if s.epoch < cur.epoch || s.key_at(s.epoch).is_none() {
                // Already in this space by a code, behind its key: the account's envelope brings it up to date.
                s.epoch = cur.epoch;
                for (e, k) in &keys {
                    s.keys.insert(*e, b64u(k));
                }
            }
            s
        };
        let mut key_epoch = num(&b["keyEpoch"]).filter(|e| *e > 0);
        let mut pw_changed_at = num(&b["pwChangedAt"]);
        if key_epoch.is_none() || pw_changed_at.is_none() {
            // A server that doesn't say: asked through the space, which this computer is now a member of.
            let info = call(link, "GET", &format!("/spaces/{space_id}"), Some(&d.auth()), None, None)?;
            key_epoch = key_epoch.or_else(|| num(&info["account"]["keyEpoch"]).filter(|e| *e > 0));
            pw_changed_at = pw_changed_at.or_else(|| num(&info["account"]["pwChangedAt"])).or(Some(0));
        }
        let key_epoch = key_epoch.ok_or_else(couldnt)?;
        let record = AccountRecord {
            name: name.into(),
            space_id: space_id.clone(),
            key_epoch,
            public: b64u(&account.public),
            pkcs8: b64u(&account.to_pkcs8()),
            pw_changed_at: pw_changed_at.unwrap_or(0),
            adopt_pw_changed_at: false,
            record: RecordChoice::read(&b["record"]),
            recovery: b["recovery"] == true,
            created_at: None,
            expires_at: None,
            must_set_password: secret == Secret::Code,
            password_changed: false,
            pending: None,
            stale: false,
        };
        // The space and the account's record in one write, before anything else: from here this computer is signed in,
        // whatever happens next. A recovery sign-in's "make a new password" is part of that write. Not written: not signed
        // in, and the link it was in is not left (a sign-in again finds this device a member and goes on).
        link.try_with_kept(|kept| {
            kept.space = Some(space);
            kept.account = Some(record);
            kept.signed_out = false;
        })?;
        // Only now does it leave the link it was in (D17). If this is lost, the old link keeps a device nobody uses, which
        // its other devices can remove; the sign-in stands.
        if moving && let Some(old) = old {
            let _ = call(link, "DELETE", &format!("/spaces/{}/devices/me", old.id), Some(&d.auth()), None, None);
        }
        if moving {
            link.changed.fetch_add(1, Ordering::SeqCst);
        }
        Ok(false)
    }

    // -------------------------------------------------------------------------------------------- signed in

    /// What the account page shows (`GET /account`), and whether the password changed on another device since this computer
    /// looked. Not signed in: the link is read again (the window learns whether the space it is in has an account).
    fn refresh(&self, state: &State) -> std::result::Result<(), AccountError> {
        let link = &state.link;
        self.run(state, Secret::Password, || {
            let Ok((a, d, _)) = mine(link) else {
                let _ = link.refresh();
                return Ok(());
            };
            let b = match call(link, "GET", "/account", Some(&d.auth()), Some(&a.space_id), None) {
                Ok(b) => b,
                // Not in that space any more: the link forgets it (and says "signed out" once).
                Err(e) if code_of(&e) == Some("revoked") => {
                    let _ = link.refresh();
                    return Ok(());
                }
                // The space has no account any more: this computer stays linked, signed in to nothing. After its own deletion
                // whose answer was lost, that is the deletion landed (half way: the space stayed): it is finished here, said so.
                Err(e) if code_of(&e) == Some("no_account") => {
                    let _op = link.op();
                    if link.kept().ending == Some(OwnEnding::Delete) {
                        let _ = link.confirm_delete_locked(&d, &a.space_id);
                        return Ok(());
                    }
                    link.with_kept(|k| {
                        if k.account.as_ref().is_some_and(|now| now.space_id == a.space_id) {
                            k.account = None;
                        }
                    });
                    return Ok(());
                }
                Err(e) => return Err(e),
            };
            // Compared with the record as it is in the lock, not as it was before the request: a field written meanwhile came
            // from a newer answer than this one, and is kept.
            patch(link, &a.space_id, |now| {
                let mut next = now.clone();
                let said = num(&b["pwChangedAt"]);
                let pw = said.unwrap_or(now.pw_changed_at);
                let adopt = now.adopt_pw_changed_at && said.is_some();
                let key_epoch = num(&b["keyEpoch"]);
                let stale = key_epoch.is_some_and(|k| k != now.key_epoch) && now.pending.is_none() && now.key_epoch == a.key_epoch;
                next.record = if now.record != a.record { now.record.clone() } else { RecordChoice::read(&b["record"]) };
                next.recovery =
                    if now.recovery != a.recovery || now.key_epoch != a.key_epoch { now.recovery } else { b["recovery"] == true };
                if let Some(t) = num(&b["createdAt"]).filter(|t| *t > 0) {
                    next.created_at = Some(t);
                }
                if let Some(t) = num(&b["expiresAt"]).filter(|t| *t > 0) {
                    next.expires_at = Some(t);
                }
                if adopt {
                    next.pw_changed_at = pw.max(now.pw_changed_at);
                    next.adopt_pw_changed_at = false;
                } else if pw > now.pw_changed_at {
                    next.pw_changed_at = pw;
                    next.password_changed = true;
                }
                if stale {
                    next.stale = true;
                }
                next
            });
            Ok(())
        })
    }

    /// Sets a new password: no old one is needed, as this computer holds the account's key. The salt stays (the recovery
    /// code's proof is derived with it); memory and passes are the account's or today's defaults, whichever is larger.
    fn set_password(&self, state: &State, password: &str) -> std::result::Result<(), AccountError> {
        let link = &state.link;
        let base = self.kdf_base();
        self.run(state, Secret::Password, || {
            let (first, _, _) = mine(link)?;
            check_password(password, &first.name)?;
            if first.stale {
                return Err(stale());
            }
            let has = start(link, &first.name)?;
            let kdf = Kdf { m: has.m.max(base.0), t: has.t.max(base.1), ..has };
            // Argon2id outside the lock; the check, the seal and the request in one step of it.
            let keys = derive_password(password, &kdf)?;
            let _op = link.op();
            let (a, d, _) = mine(link)?;
            let cur = current(link, &a, &d)?;
            let vault_pw = seal_vault(&keys.wrap_key, &unb64(&cur.pkcs8)?, &cur.name, VaultKind::Password)?;
            let body = SecretBody(json!({ "kdf": kdf, "authKey": b64u(&keys.auth_key), "vaultPw": vault_pw }));
            let r = call(link, "PUT", "/account/password", Some(&d.auth()), Some(&cur.space_id), Some(&body))?;
            // This computer's own change: the time is kept, so it isn't read back as "changed on another device".
            let at = num(&r["pwChangedAt"]).unwrap_or_else(|| link.server_now());
            put_account(
                link,
                &AccountRecord {
                    pw_changed_at: at.max(cur.pw_changed_at),
                    must_set_password: false,
                    password_changed: false,
                    adopt_pw_changed_at: false,
                    ..cur
                },
            );
            Ok(())
        })
    }

    /// The listening choice (stored with the account; nothing is sent anywhere yet: the service is phase A3).
    fn set_record(&self, state: &State, on: bool) -> std::result::Result<(), AccountError> {
        let link = &state.link;
        self.run(state, Secret::Password, || {
            let (a, d, _) = mine(link)?;
            let r = call(link, "PUT", "/account/record", Some(&d.auth()), Some(&a.space_id), Some(&json!({ "on": on, "wording": RECORD_WORDING })))?;
            let record = RecordChoice::read(&r["record"]).unwrap_or(RecordChoice { on, wording: RECORD_WORDING.into(), at: None });
            patch(link, &a.space_id, |now| AccountRecord { record: Some(record), ..now.clone() });
            Ok(())
        })
    }

    /// Sign out everywhere (sync-v1 §11.5): a new account key pair, a new salt, the password vault made again, every other
    /// device removed, then the rotation now due. The recovery code is not replaced: the account has none after it, and a new
    /// one is offered as at sign-up. `hadCode`: the account had one (the server's word), which no longer works.
    ///
    /// The new key pair is stored (pending) before the request goes, and every later try sends that same pair until one is
    /// answered (§3.4 fix 1): a reset whose answer is lost may have landed, and then only this computer holds its private half.
    fn everywhere(&self, state: &State, password: &str) -> std::result::Result<bool, AccountError> {
        let link = &state.link;
        let base = self.kdf_base();
        self.run(state, Secret::Password, || {
            let (first, d, _) = mine(link)?;
            check_password(password, &first.name)?;
            if first.stale {
                return Err(stale());
            }
            // Asked before anything changes: a code another device registered is one this record may not know of.
            let before = call(link, "GET", "/account", Some(&d.auth()), Some(&first.space_id), None)?;
            let had_code = before["recovery"] == true;
            // The account is on a key this computer doesn't hold, and no reset of its own explains it: sign in again first.
            let on_key = num(&before["keyEpoch"]);
            if on_key.is_some_and(|k| k != first.key_epoch) && first.pending.is_none() {
                patch(link, &first.space_id, |now| AccountRecord { stale: now.pending.is_none() || now.stale, ..now.clone() });
                return Err(stale());
            }
            let kdf = Kdf::new(base);
            let keys = derive_password(password, &kdf)?;
            // The pair this call made, while every try that sent it was refused outright: only then is it known that no server
            // holds it, and it can be dropped. None once a try went unanswered, or when the pair is an earlier call's.
            let mut made: Option<KeyPair> = None;
            for i in 0.. {
                // The envelope below must be of the space's current epoch.
                let _ = link.refresh();
                let tried = {
                    let _op = link.op();
                    self.reset_once(link, &kdf, &keys, &mut made, i)
                };
                match tried {
                    Ok(()) => break,
                    Err(e) if i < 2 && matches!(code_of(&e), Some("epoch" | "rotation_due")) => continue,
                    Err(e) => return Err(e),
                }
            }
            // Every other device is gone and a rotation is due: this computer makes it now, sealed to the new account key.
            let _ = link.refresh();
            Ok(had_code)
        })
    }

    /// One try of the reset. The caller holds the sync lock.
    fn reset_once(&self, link: &Link, kdf: &Kdf, keys: &PasswordKeys, made: &mut Option<KeyPair>, i: usize) -> Result<()> {
        let (a, d, s) = mine(link)?;
        if a.stale {
            return Err(stale());
        }
        let k = s.key_at(s.epoch).ok_or_else(failed)?;
        let mut rec = a;
        match &rec.pending {
            None => {
                // Kept before the request goes, or the request doesn't go: a reset that lands holds the account's only key.
                let pair = made.get_or_insert_with(KeyPair::generate);
                rec.pending = Some(PendingKey { public: b64u(&pair.public), pkcs8: b64u(&pair.to_pkcs8()), unsure: false });
                link.try_with_kept(|k| k.account = Some(rec.clone()))?;
            }
            Some(p) if made.as_ref().map(|m| b64u(&m.public)).as_deref() != Some(p.public.as_str()) => *made = None,
            Some(_) => {}
        }
        let pending = rec.pending.clone().expect("set above");
        let account = account_key_from_pkcs8(&unb64(&pending.pkcs8)?)?;
        let body = SecretBody(json!({
            "pub": b64u(&account.public),
            "kdf": kdf,
            "authKey": b64u(&keys.auth_key),
            "vaultPw": seal_vault(&keys.wrap_key, &account.to_pkcs8(), &rec.name, VaultKind::Password)?,
            // The current key, sealed to the new account key: a sign-in can open the space before this computer rotated.
            "envelope": seal_account_key(&k, &s.id, s.epoch, std::slice::from_ref(&d.id), &account)?,
            "keep": d.id,
        }));
        let r = match call(link, "POST", "/account/reset", Some(&d.auth()), Some(&s.id), Some(&body)) {
            Ok(r) => r,
            Err(e) => {
                // A refusal is an answer: nothing changed. No answer (or a 5xx: the account's half may have landed and the
                // space's not) leaves the pair possibly the account's: kept, marked so.
                let refused = is_answer(&e);
                let retried = i < 2 && matches!(code_of(&e), Some("epoch" | "rotation_due"));
                if !refused {
                    *made = None;
                }
                let how = if refused && !retried && made.is_some() {
                    Pending::Drop
                } else if refused {
                    Pending::Keep
                } else {
                    Pending::Unsure
                };
                settle_pending(link, &pending.public, how);
                return Err(e);
            }
        };
        let Some(key_epoch) = num(&r["keyEpoch"]).filter(|e| *e > 0) else {
            // It landed but says no epoch: the pair is the account's, and the space says at which epoch.
            *made = None;
            settle_pending(link, &pending.public, Pending::Unsure);
            return Err(failed());
        };
        // The reset's own time is kept, so this computer's change is not taken for one made elsewhere; an answer that doesn't
        // say is adopted from the next report, without the note.
        put_account(link, &promoted(&rec, key_epoch, num(&r["pwChangedAt"])));
        Ok(())
    }

    /// Deletes the account (sync-v1 §11.3), with the password's proof: the account and its online copy go, the name is held
    /// for 30 days. This computer's library stays as it is. Never "signed out on another device" (§3.4 fix 4).
    fn delete(&self, state: &State, password: &str) -> std::result::Result<(), AccountError> {
        let link = &state.link;
        self.run(state, Secret::Password, || {
            let (a, _, _) = mine(link)?;
            let kdf = start(link, &a.name)?;
            let keys = derive_password(password, &kdf)?;
            let _own = EndingOwn::new(link);
            let _op = link.op();
            let (a, d, _) = mine(link)?;
            // Marked before it goes: if its answer is lost and the link ends later, that is this deletion, said as such. A
            // refusal changed nothing: the mark goes back to what it was (an earlier try's answer may still be lost).
            let before = link.kept().ending;
            link.mark_own_ending(OwnEnding::Delete)?;
            let body = SecretBody(json!({ "authKey": b64u(&keys.auth_key) }));
            match call(link, "DELETE", "/account", Some(&d.auth()), Some(&a.space_id), Some(&body)) {
                Ok(_) => {}
                // No account behind the space any more: an earlier try stopped half way (the account went, the space stayed). The
                // deletion is done; this computer leaves the space, as the deletion would have taken it.
                Err(e) if code_of(&e) == Some("no_account") => {
                    let _ = call(link, "DELETE", &format!("/spaces/{}/devices/me", a.space_id), Some(&d.auth()), None, None);
                }
                Err(e) => {
                    if is_answer(&e) {
                        link.own_ending(before);
                    }
                    if code_of(&e) == Some("denied") {
                        return Err(AccountError::new("denied", "That password doesn't match.").into());
                    }
                    return Err(e);
                }
            }
            link.forget(false);
            Ok(())
        })?;
        // The mirror's state goes now, not when its thread next looks (after the sync lock: a run takes the mirror first).
        crate::mirror::forget_if_left(state);
        Ok(())
    }

    /// Signs out of this computer: it leaves the space (another device rotates the key) and forgets the account's key. The
    /// library stays. Never "signed out on another device" (§3.4 fix 4).
    fn sign_out(&self, state: &State) -> std::result::Result<(), AccountError> {
        let link = &state.link;
        self.run(state, Secret::Password, || {
            let _own = EndingOwn::new(link);
            let left = link.unlink_own(OwnEnding::SignOut);
            if let Err(e) = &left
                && e.downcast_ref::<NotKept>().is_some()
            {
                return left;
            }
            if left.is_err() || link.linked().is_some() {
                return Err(AccountError::new("failed", "Couldn't sign out. Try again.").into());
            }
            link.with_kept(|k| k.account = None);
            Ok(())
        })?;
        // The mirror's state (and every playlist's mirror id) goes now, not when its thread next looks.
        crate::mirror::forget_if_left(state);
        Ok(())
    }

    fn password_changed_seen(&self, state: &State) {
        let _op = state.link.op();
        state.link.with_kept(|k| {
            if let Some(a) = k.account.as_mut() {
                a.password_changed = false;
            }
        });
    }

    // -------------------------------------------------------------------------------------------- the view

    /// What the window shows: signed in or not, and what the account page needs. The Stash name is only for that page.
    pub(crate) fn view(&self, state: &State) -> Value {
        let link = &state.link;
        if !link.accounts_on() {
            return json!({ "available": false });
        }
        let mut kept = link.kept();
        // An account record without its space (the link was dropped another way) is no sign-in, and nothing to keep: it holds
        // the account's private key. Looked at again in the lock.
        if kept.account.as_ref().is_some_and(|a| kept.space.as_ref().map(|s| &s.id) != Some(&a.space_id)) {
            let _op = link.op();
            link.with_kept(|k| {
                if k.account.as_ref().is_some_and(|a| k.space.as_ref().map(|s| &s.id) != Some(&a.space_id)) {
                    k.account = None;
                }
            });
            kept = link.kept();
        }
        let info = link.account_info();
        let a = kept.account.as_ref();
        let phone = kept.space.as_ref().and_then(|s| s.roster.values().find(|r| r.kind == "phone").map(|r| r.name.clone()));
        json!({
            "available": true,
            "offline": state.offline.load(Ordering::Relaxed),
            "busy": self.busy.load(Ordering::SeqCst),
            "signedIn": a.is_some(),
            "name": a.map(|a| a.name.clone()),
            "record": a.and_then(|a| a.record.as_ref()).map(|r| json!({ "on": r.on, "wording": r.wording })),
            "recovery": a.is_some_and(|a| a.recovery),
            "expiresAt": a.and_then(|a| a.expires_at),
            "mustSetPassword": a.is_some_and(|a| a.must_set_password),
            "passwordChanged": a.is_some_and(|a| a.password_changed),
            "stale": a.is_some_and(|a| a.stale),
            "unfinished": a.is_some_and(|a| a.pending.is_some()),
            "linked": kept.space.is_some(),
            // Linked the old way, to a space with no account (as last read): signing in here ends that link (D17).
            "linkedOldWay": a.is_none() && kept.space.is_some() && info.is_none(),
            "phoneName": phone,
            // In an account's space by a phone's code, not signed in here: "Sign in to finish", the name filled in.
            "spaceAccount": if a.is_none() { info.map(|i| i.name) } else { None },
            "codeShown": self.shown.lock().unwrap().is_some(),
        })
    }
}

/// The recovery code as a file holds it (the web's words; the Stash name inside, not in the file's name). Made in room taken at
/// the start (never moved, its old copy left behind, as it grows), wiped as it drops.
pub(crate) fn code_text(name: &str, code: &str) -> Zeroizing<String> {
    use std::fmt::Write as _;
    let advice = "Keep this somewhere safe. With your Stash name, it opens your Stash if you forget your password. Anyone who has it can open your Stash too.";
    let written = written_code(code);
    let mut out = Zeroizing::new(String::with_capacity(64 + name.len() + written.len() + advice.len()));
    let _ = write!(out, "Stash recovery code\n\nStash name: {name}\nRecovery code: {}\n\n{advice}\n", written.as_str());
    out
}

// ------------------------------------------------------------------------------------------------ routes

pub(crate) fn route(state: &State, request: &mut Request, path: &str) -> Result<Option<Reply>> {
    if path != "/api/account" && !path.starts_with("/api/account/") {
        return Ok(None);
    }
    let accounts = &state.account;
    let method = request.method().clone();
    if !state.link.accounts_on() {
        // Off: one answer, so the window knows to show nothing of accounts.
        return Ok(match (method, path) {
            (Method::Get, "/api/account") => Some(reply_json(200, json!({ "available": false }))),
            _ => None,
        });
    }
    let view = |extra: Value| {
        let mut v = accounts.view(state);
        if let (Value::Object(v), Value::Object(extra)) = (&mut v, extra) {
            v.extend(extra);
        }
        reply_json(200, v)
    };
    let answer = |done: std::result::Result<(), AccountError>| match done {
        Ok(()) => view(json!({})),
        Err(e) => e.reply(),
    };
    let text = |body: &Value, field: &str| body[field].as_str().unwrap_or_default().to_string();
    Ok(Some(match (method, path) {
        (Method::Get, "/api/account") => view(json!({})),
        (Method::Post, "/api/account/create") => {
            let body = crate::serve::secret_body(request)?;
            let password = Zeroizing::new(text(&body, "password"));
            let done = accounts.create(state, &text(&body, "name"), &password, body["share"] == true);
            if done.is_ok() {
                // A new Stash mirrors at once (this computer's likes, plays and playlists go up).
                state.mirror.soon();
            }
            answer(done)
        }
        (Method::Post, "/api/account/discard") => {
            accounts.discard();
            view(json!({}))
        }
        (Method::Post, "/api/account/recovery/new") => {
            // The reply carries the code to the window: the one copy here not wiped.
            let code = accounts.new_code();
            view(json!({ "code": code.as_str() }))
        }
        (Method::Post, "/api/account/recovery/save") => {
            let body = crate::serve::secret_body(request)?;
            let typed = body["code"].as_str().map(|c| Zeroizing::new(c.to_string()));
            answer(accounts.save_code(state, typed.as_deref().map(String::as_str)))
        }
        (Method::Post, "/api/account/recovery/file") => {
            let Some(text) = accounts.code_file(state) else {
                return Ok(Some(AccountError::new("failed", FAILED).reply()));
            };
            let saved = match accounts.code_file_target() {
                Some(file) => std::fs::write(file, text.as_bytes()).is_ok(),
                None => false,
            };
            view(json!({ "saved": saved }))
        }
        (Method::Post, "/api/account/signin") => {
            let body = crate::serve::secret_body(request)?;
            let password = body["password"].as_str().map(|p| Zeroizing::new(p.to_string()));
            let code = body["code"].as_str().map(|c| Zeroizing::new(c.to_string()));
            let done = accounts.sign_in(
                state,
                &text(&body, "name"),
                password.as_deref().map(String::as_str),
                code.as_deref().map(String::as_str),
            );
            if done.is_ok() {
                // Signed in: the first merge (and its question, when one is asked) comes now.
                state.mirror.soon();
            }
            answer(done)
        }
        (Method::Post, "/api/account/password") => {
            let body = crate::serve::secret_body(request)?;
            let password = Zeroizing::new(text(&body, "password"));
            answer(accounts.set_password(state, &password))
        }
        (Method::Post, "/api/account/record") => {
            let body = crate::serve::body_json(request)?;
            answer(accounts.set_record(state, body["on"] == true))
        }
        (Method::Post, "/api/account/everywhere") => {
            let body = crate::serve::secret_body(request)?;
            let password = Zeroizing::new(text(&body, "password"));
            match accounts.everywhere(state, &password) {
                Ok(had_code) => view(json!({ "hadCode": had_code })),
                Err(e) => e.reply(),
            }
        }
        (Method::Post, "/api/account/delete") => {
            let body = crate::serve::secret_body(request)?;
            let password = Zeroizing::new(text(&body, "password"));
            answer(accounts.delete(state, &password))
        }
        (Method::Post, "/api/account/signout") => answer(accounts.sign_out(state)),
        (Method::Post, "/api/account/refresh") => answer(accounts.refresh(state)),
        (Method::Post, "/api/account/password-changed/seen") => {
            accounts.password_changed_seen(state);
            view(json!({}))
        }
        _ => return Ok(None),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wait_is_said_in_words() {
        assert_eq!(wait_text(1), "1 second");
        assert_eq!(wait_text(45), "45 seconds");
        assert_eq!(wait_text(60), "1 minute");
        assert_eq!(wait_text(61), "2 minutes");
        assert_eq!(wait_text(3600), "1 hour");
        assert_eq!(wait_text(3601), "2 hours");
    }

    #[test]
    fn the_code_file_holds_the_name_and_the_written_code() {
        let text = code_text("listener_one", "ABCDEFGHIJKLMNOPQRSTUVWX");
        assert!(text.contains("Stash name: listener_one\nRecovery code: ABCD-EFGH-IJKL-MNOP-QRST-UVWX\n"));
    }

    #[test]
    fn the_codes_and_bodies_that_hold_secrets_are_wiped() {
        // The code on screen, as it is written: each a copy that wipes itself.
        let accounts = Accounts::default();
        let written: Zeroizing<String> = accounts.new_code();
        let shown: Zeroizing<String> = accounts.shown.lock().unwrap().clone().unwrap();
        assert_eq!(written.as_str(), written_code(&shown).as_str());
        assert_eq!(written.len(), 29);
        // A body with a password: every string wiped as it goes, keys aside.
        let mut body = crate::serve::SecretBody(json!({ "name": "listener_one", "password": "tulip-lantern-42", "deep": [{ "code": "ABCD" }], "share": true }));
        crate::serve::wipe_strings(&mut body.0);
        assert_eq!(*body, json!({ "name": "", "password": "", "deep": [{ "code": "" }], "share": true }));
    }

    #[test]
    fn refusals_read_as_the_web_says_them() {
        let refused = |status: u16, code: &str, retry: Option<u64>| {
            anyhow::Error::new(Refused { status, code: code.into(), message: String::new(), body: Value::Null, retry_after: retry })
        };
        assert_eq!(mapped(refused(401, "denied", None), Secret::Code).message, "That name and recovery code don't match.");
        let wait = mapped(refused(429, "wait", Some(120)), Secret::Password);
        assert_eq!((wait.code, wait.message.as_str(), wait.retry_after), ("wait", "Too many tries. Try again in 2 minutes.", Some(120)));
        assert_eq!(mapped(refused(409, "has_account", None), Secret::Password).code, "linked");
        assert_eq!(mapped(refused(503, "unavailable", None), Secret::Password).code, "failed");
        assert_eq!(mapped(anyhow::Error::new(Unreached("x".into())), Secret::Password).code, "offline");
        assert_eq!(mapped(AccountCryptoError("kdf out of bounds").into(), Secret::Password).code, "unsupported");
    }
}
