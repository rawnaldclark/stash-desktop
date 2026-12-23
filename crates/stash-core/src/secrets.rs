//! What this computer keeps of the sync service, at rest (MP3APK design 2026-11-28 §4; the desktop plan 2026-11-29 §3.8): the
//! device's token and key, the space keys and a Stash account's key pair, as one document. On Windows it is sealed with DPAPI
//! (`CryptProtectData`, the current user, with Stash's own entropy), so another Windows user or a copied disk can't read it; a
//! program running as the listener can, as it can do what the window does. Elsewhere it is sealed with AES-256-GCM under a key
//! the system keeps for this user (the macOS Keychain, the Secret Service on Linux; where there is none, a key file beside the
//! library that only its owner can read), and the file itself is its owner's only. A file kept before there was a seal there
//! reads as it is, and is sealed when it is next written.
//!
//! A file that can't be opened here (another user's, a copied disk, after an administrator reset the password) reads as
//! [`SecretsError::Unreadable`]: the caller treats it as "not linked, not signed in" and keeps the library as it is. One that
//! may open at another start, as the system's key store didn't answer at this one (a keyring that stayed locked, a refused
//! Keychain question), reads as [`SecretsError::NoAnswer`]: the caller leaves it as it is, and writes nothing over it.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use zeroize::Zeroizing;

/// Mixed into the seal: a blob another program sealed for this user doesn't open as Stash's, nor Stash's as another's.
pub const ENTROPY: &[u8] = b"Stash sync at rest v1";

#[derive(Debug, thiserror::Error)]
pub enum SecretsError {
    /// There is a file and it doesn't open here.
    #[error("the file doesn't open on this computer: {0}")]
    Unreadable(String),
    /// It doesn't open with the keys at hand, and the system's key store, which may keep the one it is sealed with, didn't
    /// answer: it may open at the next start.
    #[error("the system's key store didn't answer: {0}")]
    NoAnswer(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// What the listener reads for [`SecretsError::NoAnswer`]: nothing is lost, and what to do.
pub const NO_ANSWER: &str = "This computer's keychain or keyring didn't answer, so Stash can't open your sign-ins. Make sure it is running and unlocked, then start Stash again.";

#[cfg(windows)]
mod dpapi {
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    };
    use windows::core::w;
    use zeroize::Zeroizing;

    fn blob(b: &[u8]) -> CRYPT_INTEGER_BLOB {
        CRYPT_INTEGER_BLOB { cbData: b.len() as u32, pbData: b.as_ptr() as *mut u8 }
    }

    /// Takes the bytes DPAPI allocated, wiping them (`wipe`) before they are given back.
    fn take(out: CRYPT_INTEGER_BLOB, wipe: bool) -> Zeroizing<Vec<u8>> {
        if out.pbData.is_null() {
            return Zeroizing::new(Vec::new());
        }
        // SAFETY: DPAPI answered `cbData` bytes at `pbData`, ours until LocalFree.
        let bytes = Zeroizing::new(unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize) }.to_vec());
        unsafe {
            if wipe {
                std::ptr::write_bytes(out.pbData, 0, out.cbData as usize);
            }
            let _ = LocalFree(Some(HLOCAL(out.pbData as _)));
        }
        bytes
    }

    pub fn seal(plain: &[u8], entropy: &[u8]) -> Result<Vec<u8>, String> {
        let (input, extra) = (blob(plain), blob(entropy));
        let mut out = CRYPT_INTEGER_BLOB::default();
        // SAFETY: the blobs point at slices that outlive the call; `out` is DPAPI's to fill.
        unsafe { CryptProtectData(&input, w!("Stash"), Some(&extra), None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out) }
            .map_err(|e| e.message())?;
        Ok(take(out, false).to_vec())
    }

    pub fn unseal(sealed: &[u8], entropy: &[u8]) -> Result<Zeroizing<Vec<u8>>, String> {
        let (input, extra) = (blob(sealed), blob(entropy));
        let mut out = CRYPT_INTEGER_BLOB::default();
        // SAFETY: as in `seal`.
        unsafe { CryptUnprotectData(&input, None, Some(&extra), None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out) }
            .map_err(|e| e.message())?;
        Ok(take(out, true))
    }
}

/// Off Windows: AES-256-GCM under one key per user, which the system keeps (the macOS Keychain, the Secret Service on Linux).
/// Where the system keeps none (a Linux without a keyring running), the key is a file only its owner can read, in the
/// library's folder: the library file alone, copied or sent somewhere, then still gives no login away.
///
/// A sealed blob is [`keyed::MAGIC`], the nonce, then the sealed bytes and their tag. Anything without the magic was written
/// before there was a seal here, and reads as it is.
#[cfg(not(windows))]
mod keyed {
    use std::path::{Path, PathBuf};
    use std::sync::{Mutex, OnceLock};

    use ring::aead::{AES_256_GCM, Aad, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
    use zeroize::Zeroizing;

    use super::SecretsError;

    pub const MAGIC: &[u8] = b"stash-seal-1\0";
    const SERVICE: &str = "Stash";
    const ACCOUNT: &str = "library seal key";
    const KEY_FILE: &str = "seal.key";
    const KEY_LEN: usize = 32;

    type Key = Zeroizing<[u8; KEY_LEN]>;

    /// Where the key file goes when the system keeps no key: the first library folder this run opened.
    static FOLDER: OnceLock<PathBuf> = OnceLock::new();
    /// The keys this run has read, the system's first: a blob sealed under either opens.
    static KEYS: Mutex<Vec<Key>> = Mutex::new(Vec::new());
    /// Why the system's store didn't answer, when it didn't: what doesn't open in this run may be sealed with the key it keeps.
    /// It isn't asked again until the next start, as each ask may put its question to the listener once more.
    static SILENT: OnceLock<String> = OnceLock::new();

    pub fn keep_key_in(folder: &Path) {
        let _ = FOLDER.set(folder.to_path_buf());
    }

    /// The system's own store, unless the build is a unit test or `STASH_SEAL_STORE=file` says to keep the key in the file.
    fn system_store() -> bool {
        !cfg!(test) && std::env::var_os("STASH_SEAL_STORE").is_none_or(|v| v != "file")
    }

    fn as_key(bytes: &[u8]) -> Option<Key> {
        let array: [u8; KEY_LEN] = bytes.try_into().ok()?;
        Some(Zeroizing::new(array))
    }

    /// The system's key: `Ok(None)` when it keeps none yet, `Err` when it can't be asked (locked, refused, not running).
    fn system_key() -> Result<Option<Key>, String> {
        if !system_store() {
            return Err("not asked".into());
        }
        if let Some(why) = SILENT.get() {
            return Err(why.clone());
        }
        match keyring::Entry::new(SERVICE, ACCOUNT).and_then(|e| e.get_secret()) {
            Ok(bytes) => as_key(&bytes).map(Some).ok_or_else(|| "the system keeps a key of the wrong size".into()),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(SILENT.get_or_init(|| e.to_string()).clone()),
        }
    }

    /// The folder for the key file. In a unit test, one of the test run's own for the whole run: tests open libraries in
    /// scratch folders they delete, and the key must outlive them.
    fn folder() -> Option<PathBuf> {
        if cfg!(test) {
            return Some(std::env::temp_dir().join(format!("stash-seal-test-{}", std::process::id())));
        }
        FOLDER.get().cloned()
    }

    fn file_key() -> Option<Key> {
        let file = folder()?.join(KEY_FILE);
        as_key(&std::fs::read(file).ok()?)
    }

    fn new_key() -> Result<Key, String> {
        let mut key = Zeroizing::new([0u8; KEY_LEN]);
        getrandom::fill(&mut key[..]).map_err(|e| e.to_string())?;
        Ok(key)
    }

    /// Writes `key` as the key file, its owner's only; never over one there is.
    fn write_file_key(key: &Key) -> Result<(), String> {
        use std::io::Write as _;
        use std::os::unix::fs::OpenOptionsExt as _;
        let folder = folder().ok_or("no folder for the key yet")?;
        std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(folder.join(KEY_FILE))
            .map_err(|e| e.to_string())?;
        f.write_all(&key[..]).and_then(|()| f.sync_all()).map_err(|e| e.to_string())
    }

    /// Every key this computer has for Stash, the one to seal with first. With `make`, one is made when there is none: kept
    /// by the system when it will, else in the key file.
    fn keys(make: bool) -> Result<Vec<Key>, String> {
        let mut known = KEYS.lock().unwrap_or_else(|e| e.into_inner());
        if !known.is_empty() {
            return Ok(known.clone());
        }
        let system = system_key();
        let mut found: Vec<Key> = Vec::new();
        if let Ok(Some(key)) = &system {
            found.push(key.clone());
        }
        if let Some(key) = file_key() {
            found.push(key);
        }
        if found.is_empty() {
            if !make {
                return Err(match system {
                    Err(e) => format!("the system's key store didn't answer: {e}"),
                    Ok(_) => "this computer has no key for it".into(),
                });
            }
            let key = new_key()?;
            let kept_by_system = matches!(system, Ok(None))
                && keyring::Entry::new(SERVICE, ACCOUNT).and_then(|e| e.set_secret(&key[..])).is_ok();
            if !kept_by_system {
                // A store that is there but won't answer may hold a key: the file's is a second one, and both open.
                write_file_key(&key).or_else(|e| file_key().map(|_| ()).ok_or(e))?;
                // Another run may have written the file first: its key is the one.
                found.push(file_key().unwrap_or(key));
            } else {
                found.push(key);
            }
        }
        *known = found.clone();
        Ok(found)
    }

    fn cipher(key: &Key) -> LessSafeKey {
        LessSafeKey::new(UnboundKey::new(&AES_256_GCM, &key[..]).expect("a 32-byte key"))
    }

    pub fn seal(plain: &[u8], entropy: &[u8]) -> Result<Vec<u8>, String> {
        let keys = keys(true)?;
        let mut nonce = [0u8; NONCE_LEN];
        getrandom::fill(&mut nonce).map_err(|e| e.to_string())?;
        let mut sealed = plain.to_vec();
        cipher(&keys[0])
            .seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce), Aad::from(entropy), &mut sealed)
            .map_err(|_| "sealing failed".to_string())?;
        let mut out = Vec::with_capacity(MAGIC.len() + NONCE_LEN + sealed.len());
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&sealed);
        Ok(out)
    }

    pub fn unseal(sealed: &[u8], entropy: &[u8]) -> Result<Zeroizing<Vec<u8>>, SecretsError> {
        let Some(rest) = sealed.strip_prefix(MAGIC) else {
            // Kept before there was a seal here.
            return Ok(Zeroizing::new(sealed.to_vec()));
        };
        let damaged = || SecretsError::Unreadable("damaged".into());
        if rest.len() < NONCE_LEN {
            return Err(damaged());
        }
        let (nonce, body) = rest.split_at(NONCE_LEN);
        let keys = keys(false);
        for key in keys.iter().flatten() {
            let mut buf = Zeroizing::new(body.to_vec());
            let nonce = Nonce::try_assume_unique_for_key(nonce).map_err(|_| damaged())?;
            if let Ok(plain) = cipher(key).open_in_place(nonce, Aad::from(entropy), buf.as_mut_slice()) {
                return Ok(Zeroizing::new(plain.to_vec()));
            }
        }
        // The key file, when there is one, isn't the only key there may be: an earlier start like this one made it.
        if let Some(why) = SILENT.get() {
            return Err(SecretsError::NoAnswer(why.clone()));
        }
        Err(SecretsError::Unreadable(
            keys.err().unwrap_or_else(|| "sealed with a key this computer doesn't have, or damaged".into()),
        ))
    }

    #[cfg(test)]
    pub fn forget_keys() {
        KEYS.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

/// Where the seal's key is kept when the system keeps none (off Windows): the library's folder. Called as a library opens.
pub fn keep_key_in(folder: &Path) {
    #[cfg(not(windows))]
    keyed::keep_key_in(folder);
    #[cfg(windows)]
    let _ = folder;
}

/// `plain` sealed for this user: DPAPI on Windows, the key the system keeps elsewhere (see the `keyed` module).
pub fn seal(plain: &[u8]) -> Result<Vec<u8>, SecretsError> {
    #[cfg(windows)]
    {
        dpapi::seal(plain, ENTROPY).map_err(|e| SecretsError::Io(std::io::Error::other(e)))
    }
    #[cfg(not(windows))]
    {
        keyed::seal(plain, ENTROPY).map_err(|e| SecretsError::Io(std::io::Error::other(e)))
    }
}

/// What [`seal`] sealed, when it opens here.
pub fn unseal(sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>, SecretsError> {
    if SILENCED.load(Ordering::SeqCst) {
        return Err(SecretsError::NoAnswer("a test's".into()));
    }
    #[cfg(windows)]
    {
        dpapi::unseal(sealed, ENTROPY).map_err(SecretsError::Unreadable)
    }
    #[cfg(not(windows))]
    {
        keyed::unseal(sealed, ENTROPY)
    }
}

static SILENCED: AtomicBool = AtomicBool::new(false);

/// Tests only: nothing sealed opens from now on, as in a start the system's key store doesn't answer at, or it does again.
#[doc(hidden)]
pub fn silence(on: bool) {
    SILENCED.store(on, Ordering::SeqCst);
}

/// Seals `plain` into `path` in one step: written beside it first (`.part`, on the disk), then renamed over it with the rename
/// on the disk before this returns, so a crash or a power cut leaves the old file or the new one, never half of one, and a
/// write said done stays done. Elsewhere than Windows the file is its owner's only.
pub fn write(path: &Path, plain: &[u8]) -> Result<(), SecretsError> {
    if let Some(folder) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        keep_key_in(folder);
    }
    let sealed = seal(plain)?;
    let mut part = path.as_os_str().to_owned();
    part.push(".part");
    let part = std::path::PathBuf::from(part);
    write_private(&part, &sealed)?;
    if let Err(e) = crate::durable::rename(&part, path) {
        let _ = std::fs::remove_file(&part);
        return Err(e.into());
    }
    Ok(())
}

#[cfg(unix)]
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    use std::os::unix::fs::OpenOptionsExt as _;
    let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path)?;
    f.write_all(bytes)?;
    f.sync_all()
}

#[cfg(not(unix))]
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    let mut f = std::fs::File::create(path)?;
    f.write_all(bytes)?;
    f.sync_all()
}

/// The document sealed at `path`: None when there is no file, [`SecretsError::Unreadable`] when there is one that doesn't open,
/// [`SecretsError::NoAnswer`] when it may open at the next start.
pub fn read(path: &Path) -> Result<Option<Zeroizing<Vec<u8>>>, SecretsError> {
    if let Some(folder) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        keep_key_in(folder);
    }
    let sealed = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    unseal(&sealed).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("stash-secrets-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn what_is_sealed_opens_again_and_nothing_is_left_half_written() {
        let dir = scratch("round");
        let file = dir.join("stash-sync.dat");
        assert!(read(&file).unwrap().is_none(), "no file: nothing kept");
        let doc = br#"{"device":{"token":"a-test-token-not-a-real-one"}}"#;
        write(&file, doc).unwrap();
        assert_eq!(read(&file).unwrap().unwrap().as_slice(), doc);
        assert!(!dir.join("stash-sync.dat.part").exists());
        // Written again: replaced whole.
        write(&file, b"{}").unwrap();
        assert_eq!(read(&file).unwrap().unwrap().as_slice(), b"{}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(not(windows))]
    #[test]
    fn elsewhere_the_file_is_sealed_with_the_key_and_a_plain_one_from_before_still_reads() {
        let dir = scratch("keyed");
        let file = dir.join("stash-sync.dat");
        // Kept before there was a seal here: read as it is, sealed at the next write.
        std::fs::write(&file, br#"{"device":{"token":"a-test-token-not-a-real-one"}}"#).unwrap();
        assert!(read(&file).unwrap().unwrap().starts_with(b"{\"device"));
        let doc = br#"{"device":{"token":"a-test-token-not-a-real-one"}}"#;
        write(&file, doc).unwrap();
        let bytes = std::fs::read(&file).unwrap();
        assert!(bytes.starts_with(keyed::MAGIC));
        assert!(!bytes.windows(10).any(|w| w == b"test-token"), "not in clear");
        assert_eq!(read(&file).unwrap().unwrap().as_slice(), doc);
        // Another program's entropy doesn't open it, and a damaged file doesn't either.
        assert!(keyed::unseal(&bytes, b"another program").is_err());
        let mut damaged = bytes.clone();
        let last = damaged.len() - 1;
        damaged[last] ^= 1;
        std::fs::write(&file, &damaged).unwrap();
        assert!(matches!(read(&file), Err(SecretsError::Unreadable(_))));
        std::fs::write(&file, [keyed::MAGIC, b"short"].concat()).unwrap();
        assert!(matches!(read(&file), Err(SecretsError::Unreadable(_))));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(not(windows))]
    #[test]
    fn the_key_is_kept_once_and_the_next_run_opens_what_this_one_sealed() {
        let sealed = seal(b"kept across runs").unwrap();
        // A new run: nothing in memory, the key read again from where it is kept.
        keyed::forget_keys();
        assert_eq!(unseal(&sealed).unwrap().as_slice(), b"kept across runs");
        // Two seals of the same thing differ (a new nonce each time).
        assert_ne!(seal(b"x").unwrap(), seal(b"x").unwrap());
    }

    #[cfg(windows)]
    #[test]
    fn on_windows_the_file_is_sealed_for_this_user_and_stash() {
        let dir = scratch("sealed");
        let file = dir.join("stash-sync.dat");
        let doc = br#"{"device":{"token":"a-test-token-not-a-real-one"}}"#;
        write(&file, doc).unwrap();
        let bytes = std::fs::read(&file).unwrap();
        assert!(!bytes.windows(10).any(|w| w == b"test-token"), "not in clear");
        // Another program's entropy doesn't open it, and a damaged file doesn't either.
        assert!(dpapi::unseal(&bytes, b"another program").is_err());
        let mut damaged = bytes.clone();
        let last = damaged.len() - 1;
        damaged[last] ^= 1;
        std::fs::write(&file, &damaged).unwrap();
        assert!(matches!(read(&file), Err(SecretsError::Unreadable(_))));
        std::fs::write(&file, b"not a sealed file").unwrap();
        assert!(matches!(read(&file), Err(SecretsError::Unreadable(_))));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
