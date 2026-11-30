//! What this computer keeps of the sync service, at rest (MP3APK design 2026-11-28 §4; the desktop plan 2026-11-29 §3.8): the
//! device's token and key, the space keys and a Stash account's key pair, as one document. On Windows it is sealed with DPAPI
//! (`CryptProtectData`, the current user, with Stash's own entropy), so another Windows user or a copied disk can't read it; a
//! program running as the listener can, as it can do what the window does. Elsewhere the file is plain, readable by its owner
//! only.
//!
//! A file Windows can't open (another user's, a copied disk, after an administrator reset the password) reads as
//! [`SecretsError::Unreadable`]: the caller treats it as "not linked, not signed in" and keeps the library as it is.

use std::path::Path;

use zeroize::Zeroizing;

/// Mixed into the seal: a blob another program sealed for this user doesn't open as Stash's, nor Stash's as another's.
pub const ENTROPY: &[u8] = b"Stash sync at rest v1";

#[derive(Debug, thiserror::Error)]
pub enum SecretsError {
    /// There is a file and it doesn't open here.
    #[error("the file doesn't open on this computer: {0}")]
    Unreadable(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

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

/// `plain` sealed for this Windows user (elsewhere: as it is).
pub fn seal(plain: &[u8]) -> Result<Vec<u8>, SecretsError> {
    #[cfg(windows)]
    {
        dpapi::seal(plain, ENTROPY).map_err(|e| SecretsError::Io(std::io::Error::other(e)))
    }
    #[cfg(not(windows))]
    {
        Ok(plain.to_vec())
    }
}

/// What [`seal`] sealed, when it opens here.
pub fn unseal(sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>, SecretsError> {
    #[cfg(windows)]
    {
        dpapi::unseal(sealed, ENTROPY).map_err(SecretsError::Unreadable)
    }
    #[cfg(not(windows))]
    {
        Ok(Zeroizing::new(sealed.to_vec()))
    }
}

/// Seals `plain` into `path` in one step: written beside it first (`.part`, on the disk), then renamed over it with the rename
/// on the disk before this returns, so a crash or a power cut leaves the old file or the new one, never half of one, and a
/// write said done stays done. Elsewhere than Windows the file is its owner's only.
pub fn write(path: &Path, plain: &[u8]) -> Result<(), SecretsError> {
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

/// The document sealed at `path`: None when there is no file, [`SecretsError::Unreadable`] when there is one that doesn't open.
pub fn read(path: &Path) -> Result<Option<Zeroizing<Vec<u8>>>, SecretsError> {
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
