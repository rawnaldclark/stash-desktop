//! "Your Stash": a Stash account on this computer (stash-player `docs/sync-v1.md` §11; MP3APK design 2026-11-28 §4; the
//! desktop plan 2026-11-29 §3). An account is a name and a password that open a sync space, so most of it is the link's
//! ([`crate::link`]): this module keeps the account's record beside the link's device and space (one sealed file, one write),
//! and tells the link what the account allows. On in a build made with `STASH_ACCOUNTS=1` (the release build script sets it); off in any other build unless the environment it runs in says so.
//!
//! What stays on this computer: the account's key pair, so it can seal a new vault and prove a rotation without the password.
//! What never does: the password and the keys derived from it, and a recovery code once it was shown.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use stash_core::link::account::{account_key_from_pkcs8, seal_account_key};
use stash_core::link::crypto::{Envelope, unb64};

use crate::link::Kept;

mod service;
pub(crate) use service::{Accounts, route};

/// Whether this build has Stash accounts: `STASH_ACCOUNTS=1` when it was built, or in the environment it runs in (tests,
/// local runs). Off, nothing of accounts answers and the link behaves as before them.
pub(crate) fn built_on() -> bool {
    option_env!("STASH_ACCOUNTS") == Some("1") || std::env::var("STASH_ACCOUNTS").as_deref() == Ok("1")
}

/// The listening choice as the account stores it (phase A3 acts on it; nothing is sent anywhere yet).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct RecordChoice {
    pub(crate) on: bool,
    pub(crate) wording: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) at: Option<i64>,
}

impl RecordChoice {
    /// The choice as an answer names it, rebuilt from its known fields.
    pub(crate) fn read(x: &Value) -> Option<RecordChoice> {
        Some(RecordChoice {
            on: x.get("on")?.as_bool()?,
            wording: x.get("wording")?.as_str()?.to_string(),
            at: x.get("at").and_then(Value::as_i64),
        })
    }
}

/// A "sign out everywhere" this computer sent whose answer it never heard: the new account key pair, stored before the
/// request went. The server may hold its public half now, sealed in the only vaults it has, so this may be the only copy of
/// the private half. Every later try sends this same pair (the web's `pending`, `store.ts`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PendingKey {
    #[serde(rename = "pub")]
    pub(crate) public: String,
    pub(crate) pkcs8: String,
    /// A try with it went unanswered: it may be the account's key now, and is never dropped on a later refusal.
    #[serde(default)]
    pub(crate) unsure: bool,
}

/// The Stash account this computer is signed in to: its name (for the account page only), the space it opens, and the
/// account's key pair, pinned with the `keyEpoch` it was current at (the web's `AccountRecord`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AccountRecord {
    pub(crate) name: String,
    pub(crate) space_id: String,
    pub(crate) key_epoch: i64,
    /// The account's public key, base64url.
    #[serde(rename = "pub")]
    pub(crate) public: String,
    /// Its private key as PKCS#8, base64url.
    pub(crate) pkcs8: String,
    /// The newest `pwChangedAt` this computer has seen or set: a later one means another device changed the password.
    pub(crate) pw_changed_at: i64,
    /// This computer changed the password itself (a "sign out everywhere") and the answer didn't say when: the next time read
    /// is taken as it is, with no "changed on another device".
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) adopt_pw_changed_at: bool,
    pub(crate) record: Option<RecordChoice>,
    /// The account has a recovery code.
    pub(crate) recovery: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) created_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) expires_at: Option<i64>,
    /// Signed in with the recovery code: a new password comes before anything else.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) must_set_password: bool,
    /// "Password changed on another device", until dismissed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) password_changed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) pending: Option<PendingKey>,
    /// The space names another account key than this record holds, and no pending key explains it: nothing is sealed with
    /// the key held here (a vault or a rotation) until a sign-in writes the account's current key.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) stale: bool,
}

/// What a space says about its account in `GET /spaces/{sid}` (sync-v1 §11.4). Kept with the space as last read, so what the
/// window is told of it (linked the old way, or in an account's space by a phone's code) is right from the start, before the
/// space is read again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AccountInfo {
    pub(crate) name: String,
    pub(crate) key_epoch: i64,
    pub(crate) pw_changed_at: i64,
}

impl AccountInfo {
    /// Rebuilt from its known fields; None when the space has no account.
    pub(crate) fn read(x: &Value) -> Option<AccountInfo> {
        Some(AccountInfo {
            name: x.get("name")?.as_str()?.to_string(),
            key_epoch: x.get("keyEpoch")?.as_i64()?,
            pw_changed_at: x.get("pwChangedAt")?.as_i64()?,
        })
    }
}

/// The pending key of a "sign out everywhere" becomes the account's key at `key_epoch`: that reset took. The account has no
/// recovery code after it (the old code's vault held the old key). `pw_changed_at`: the time the reset's answer said;
/// without it (the reset was seen through the space) the next time reported is adopted with no "changed on another device".
pub(crate) fn promoted(a: &AccountRecord, key_epoch: i64, pw_changed_at: Option<i64>) -> AccountRecord {
    let pending = a.pending.clone().expect("a pending key to promote");
    let mut next = a.clone();
    next.pending = None;
    next.stale = false;
    next.key_epoch = key_epoch;
    next.public = pending.public;
    next.pkcs8 = pending.pkcs8;
    next.recovery = false;
    next.must_set_password = false;
    next.password_changed = false;
    match pw_changed_at {
        None => next.adopt_pw_changed_at = true,
        Some(t) => {
            next.pw_changed_at = a.pw_changed_at.max(t);
            next.adopt_pw_changed_at = false;
        }
    }
    next
}

/// What the `keyEpoch` a space names means for this computer's record (sync-v1 §11.2 "Pinned"; the web's `reconciled`): the
/// record as it must now be, or None when nothing changes. Only "sign out everywhere" moves a space's `keyEpoch`, and it
/// removes every device but the one that asked. So while this computer can still read its space, a newer `keyEpoch` is its
/// own reset, whose answer was lost: the pending key is that reset's, and it is taken up. A newer one with no pending key,
/// or an older one, is a key this computer doesn't hold: the record is stale until a sign-in writes the account's key.
///
/// The space's word, not the account's: when a reset's second half (the space's) failed, the account is ahead of the space,
/// and taking the key up then would leave the space naming a key this computer no longer holds.
pub(crate) fn reconciled(a: &AccountRecord, key_epoch: i64) -> Option<AccountRecord> {
    if key_epoch == a.key_epoch {
        if !a.stale {
            return None;
        }
        let mut next = a.clone();
        next.stale = false;
        return Some(next);
    }
    if key_epoch > a.key_epoch && a.pending.is_some() {
        return Some(promoted(a, key_epoch, None));
    }
    if a.stale {
        None
    } else {
        let mut next = a.clone();
        next.stale = true;
        Some(next)
    }
}

/// The record after what the space says of the account's key (a pending key taken up, or the record found stale).
fn settled<'k>(kept: &'k mut Kept, space_id: &str, key_epoch: i64) -> Option<&'k AccountRecord> {
    let a = kept.account.as_ref().filter(|a| a.space_id == space_id)?;
    if let Some(next) = reconciled(a, key_epoch) {
        kept.account = Some(next);
    }
    kept.account.as_ref()
}

/// Whether this computer holds the account key of `key_epoch` for that space: only then may it rotate there (D20).
pub(crate) fn holds(kept: &mut Kept, space_id: &str, key_epoch: i64) -> bool {
    settled(kept, space_id, key_epoch).is_some_and(|a| !a.stale && a.key_epoch == key_epoch)
}

/// The new space key sealed to the account (`envelopes.acct`), or None when this computer can't seal to it: only with the
/// key it holds, and only while that is the account's current one.
pub(crate) fn seal(
    kept: &Kept,
    space_id: &str,
    epoch: i64,
    k: &[u8],
    members: &[String],
    key_epoch: i64,
) -> anyhow::Result<Option<Envelope>> {
    let Some(a) = kept.account.as_ref().filter(|a| a.space_id == space_id && !a.stale && a.key_epoch == key_epoch) else {
        return Ok(None);
    };
    let account = account_key_from_pkcs8(&unb64(&a.pkcs8)?)?;
    Ok(Some(seal_account_key(k, space_id, epoch, members, &account)?))
}

/// What the space said about its account when the device list was read: a pending key taken up, a stale record, or a
/// password changed on another device (said once; never for this computer's own change).
pub(crate) fn seen(kept: &mut Kept, space_id: &str, info: Option<&AccountInfo>) {
    let Some(info) = info else { return };
    if settled(kept, space_id, info.key_epoch).is_none() {
        return;
    }
    let a = kept.account.as_mut().expect("settled above");
    if a.adopt_pw_changed_at {
        a.pw_changed_at = a.pw_changed_at.max(info.pw_changed_at);
        a.adopt_pw_changed_at = false;
        return;
    }
    if info.pw_changed_at > a.pw_changed_at {
        a.pw_changed_at = info.pw_changed_at;
        a.password_changed = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record() -> AccountRecord {
        AccountRecord {
            name: "listener_one".into(),
            space_id: "s_x".into(),
            key_epoch: 1,
            public: "old".into(),
            pkcs8: "old".into(),
            pw_changed_at: 0,
            adopt_pw_changed_at: false,
            record: None,
            recovery: true,
            created_at: None,
            expires_at: None,
            must_set_password: false,
            password_changed: false,
            pending: None,
            stale: false,
        }
    }

    #[test]
    fn the_space_s_key_epoch_takes_a_pending_key_up_or_finds_the_record_stale() {
        let a = record();
        assert_eq!(reconciled(&a, 1), None);
        // A newer key and none pending: a key this computer doesn't hold.
        let stale = reconciled(&a, 2).unwrap();
        assert!(stale.stale);
        assert_eq!(reconciled(&stale, 2), None, "said once");
        assert!(!reconciled(&stale, 1).unwrap().stale, "back on its own key");
        // A newer key with a pending one: this computer's own reset, whose answer was lost.
        let mut waiting = record();
        waiting.pending = Some(PendingKey { public: "new".into(), pkcs8: "newkey".into(), unsure: true });
        let took = reconciled(&waiting, 2).unwrap();
        assert_eq!((took.key_epoch, took.public.as_str(), took.pkcs8.as_str()), (2, "new", "newkey"));
        assert!(took.pending.is_none() && !took.recovery && took.adopt_pw_changed_at);
        // An older key than the record's is not one it holds either.
        assert!(reconciled(&took, 1).unwrap().stale);
    }

    #[test]
    fn a_password_changed_elsewhere_is_said_once_and_this_computer_s_own_is_adopted() {
        let mut kept = Kept { account: Some(record()), ..Kept::default() };
        let info = |t| AccountInfo { name: "listener_one".into(), key_epoch: 1, pw_changed_at: t };
        seen(&mut kept, "s_x", Some(&info(0)));
        assert!(!kept.account.as_ref().unwrap().password_changed, "0 means never changed");
        seen(&mut kept, "s_x", Some(&info(500)));
        assert!(kept.account.as_ref().unwrap().password_changed);
        kept.account.as_mut().unwrap().password_changed = false;
        seen(&mut kept, "s_x", Some(&info(500)));
        assert!(!kept.account.as_ref().unwrap().password_changed, "once");
        kept.account.as_mut().unwrap().adopt_pw_changed_at = true;
        seen(&mut kept, "s_x", Some(&info(900)));
        let a = kept.account.as_ref().unwrap();
        assert!(!a.password_changed && !a.adopt_pw_changed_at && a.pw_changed_at == 900, "its own change: no note");
        // Another space's word changes nothing.
        seen(&mut kept, "s_other", Some(&info(2000)));
        assert_eq!(kept.account.as_ref().unwrap().pw_changed_at, 900);
        assert!(!holds(&mut kept, "s_other", 1));
        assert!(holds(&mut kept, "s_x", 1));
        assert!(!holds(&mut kept, "s_x", 2), "a newer key with none pending");
        assert!(kept.account.as_ref().unwrap().stale);
    }
}
