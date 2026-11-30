//! Linking Stash on this computer with the Stash app on the listener's phone (and their browsers), over the sync service
//! `https://sync.stashfm.app` (stash-player `docs/sync-v1.md`, MP3APK `infra/sync-worker`). This computer is a device of type
//! `desktop`: it shows a QR code, the phone answers it, both screens show the same six digits, and the computer joins the phone's
//! space. Every document is sealed on the device; the server sees ids, keys' public halves, sizes and times.
//!
//! - [`crypto`]: base64url, HKDF, AES-GCM, gzip and envelopes.
//! - [`keys`]: device keys, labels, the QR link, Kpair and the code, key envelopes.
//! - [`account`]: a Stash account's secrets: Argon2id, the recovery code, vaults, the account's key envelope.
//! - [`passwords`]: the password rules.
//! - [`mirror`]: the mirror's rules (clocks first).
//! - [`remote`]: what this computer says it plays, and the phone's commands.
//! - [`transport`]: one call to the sync service, and the clock samples.

pub mod account;
pub mod crypto;
pub mod keys;
pub mod mirror;
pub mod passwords;
pub mod remote;
pub mod transport;
