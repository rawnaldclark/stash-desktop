//! The system's real key store not answering, on Linux: there is no session bus to find one on, as in a session without a
//! keyring. In a program of its own, with one test: the store is asked once a run, and how is read from the environment.

#![cfg(target_os = "linux")]

use stash_core::secrets::{SecretsError, read, seal, unseal};

#[test]
fn what_the_silent_store_s_key_may_open_is_not_taken_for_another_computer_s() {
    // SAFETY: the only test of this program, before anything else reads the environment.
    unsafe {
        std::env::remove_var("STASH_SEAL_STORE");
        std::env::set_var("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent/stash-test-bus");
    }
    let dir = std::env::temp_dir().join(format!("stash-key-store-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // Sealed at an earlier start, with the key the store keeps: the mark, a nonce, then the sealed bytes and their tag.
    let file = dir.join("stash-sync.dat");
    std::fs::write(&file, [&b"stash-seal-1\0"[..], &[7u8; 60]].concat()).unwrap();
    let why = read(&file).unwrap_err();
    assert!(!matches!(why, SecretsError::Unreadable(_)), "{why}");
    // What this run seals goes under a key file and opens again. That key isn't the store's: the file before still waits.
    let mine = seal(b"kept in this run").unwrap();
    assert!(dir.join("seal.key").exists());
    assert_eq!(unseal(&mine).unwrap().as_slice(), b"kept in this run");
    let why = read(&file).unwrap_err();
    assert!(!matches!(why, SecretsError::Unreadable(_)), "{why}");
    // What no key could open is damaged, whatever the store says.
    assert!(matches!(unseal(b"stash-seal-1\0short"), Err(SecretsError::Unreadable(_))));
    let _ = std::fs::remove_dir_all(&dir);
}
