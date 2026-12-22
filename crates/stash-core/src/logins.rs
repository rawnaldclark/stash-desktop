//! The logins the library holds, sealed: a library file that is read by anything but Stash, as this user, gives none of them
//! away. They are sealed with [`crate::secrets`]: DPAPI on Windows, a key the system keeps elsewhere (the macOS Keychain, the
//! Secret Service on Linux, else a key file beside the library that only its owner can read).
//!
//! Every one is written through [`seal`] and read through [`open`]: the settings named in [`SETTINGS`] (by
//! [`crate::Library::setting`] and `set_setting`, so a caller has nothing to do), the scrobbling services' tokens, the cloud
//! accounts' sign-ins and the add-ons' links (which can carry the listener's own key). A value without [`MARK`] was kept by a
//! version before this and is read as it is, so an update signs nobody out; [`seal_kept`] then seals those where they lie.
//!
//! Sealed for one user on one computer: a library carried to another computer keeps its songs, and its services are signed in
//! to again there.

use std::path::Path;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD_NO_PAD as B64;
use rusqlite::Connection;

use crate::{Error, Result, secrets};

/// What a sealed value starts with. No token, cookie or link does.
pub const MARK: &str = "sealed:1:";

/// The settings that are logins: the YouTube session, the supporter token, the key phones away from home reach this computer
/// with, this install's pass for Stash's Tidal and the link that carries it, the Community key, the passwords of the phones that reach the library, and the
/// key the Mornye add-ons' own logins are sealed with.
pub const SETTINGS: [&str; 8] = [
    "youtube.login",
    "supporter.token",
    "away.key",
    "stash.tidal.pass",
    "tidal.found",
    "community.key",
    "lan.devices",
    "mornye.seal",
];

/// The columns that are logins.
const COLUMNS: [(&str, &str); 3] = [("scrobble_targets", "token"), ("cloud_accounts", "token"), ("addons", "link")];

/// Set once nothing unsealed is left in the file's free space either.
const SWEPT: &str = "logins.swept";

/// `plain` as the library keeps it. Nothing stays nothing.
pub fn seal(plain: &str) -> Result<String> {
    if plain.is_empty() {
        return Ok(plain.to_string());
    }
    let sealed = secrets::seal(plain.as_bytes())
        .map_err(|_| Error::Refused("This computer could not encrypt that sign-in, so it was not kept. Restart the computer and try again.".into()))?;
    Ok(format!("{MARK}{}", B64.encode(sealed)))
}

/// What `kept` holds: None when it was sealed for another user or computer, or is damaged (signed in to again then). An error
/// when the system's key store didn't answer in this run: it may open at the next start, so nothing is made in its place.
pub fn open(kept: &str) -> Result<Option<String>> {
    let Some(sealed) = kept.strip_prefix(MARK) else { return Ok(Some(kept.to_string())) };
    let Ok(sealed) = B64.decode(sealed) else { return Ok(None) };
    match secrets::unseal(&sealed) {
        Ok(plain) => Ok(String::from_utf8(plain.to_vec()).ok()),
        Err(secrets::SecretsError::NoAnswer(_)) => Err(Error::Refused(secrets::NO_ANSWER.into())),
        Err(_) => Ok(None),
    }
}

/// Seals what a version before this kept readable in the library at `path` (open as `conn`) and in the safety copies beside it.
/// Never fails an open: what could not be sealed works as it did, and is tried again at the next one.
pub(crate) fn seal_kept(conn: &mut Connection, path: &Path, copies: &[std::path::PathBuf]) {
    if let Err(e) = seal_all(conn) {
        eprintln!("stash: the logins in {} are not all sealed yet: {e}", path.display());
    }
    for copy in copies {
        let done = Connection::open_with_flags(copy, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)
            .map_err(Error::from)
            .and_then(|mut c| seal_all(&mut c));
        if let Err(e) = done {
            eprintln!("stash: the logins in {} are not all sealed yet: {e}", copy.display());
        }
    }
}

fn has_table(conn: &Connection, table: &str) -> Result<bool> {
    Ok(conn.query_row("SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)", [table], |r| r.get(0))?)
}

fn seal_all(conn: &mut Connection) -> Result<()> {
    if !has_table(conn, "settings")? {
        // A copy from before there were settings: before there were logins to keep in them, and it has no place for the mark.
        return Ok(());
    }
    let names = SETTINGS.map(|s| format!("'{s}'")).join(", ");
    let mut places = vec![("settings", "value", format!("key IN ({names}) AND "))];
    for (table, column) in COLUMNS {
        if has_table(conn, table)? {
            places.push((table, column, String::new()));
        }
    }
    let mut readable = Vec::new();
    for (table, column, only) in &places {
        let sql = format!("SELECT DISTINCT {column} FROM {table} WHERE {only}{column} IS NOT NULL AND {column} <> '' AND {column} NOT LIKE '{MARK}%'");
        let mut stmt = conn.prepare(&sql)?;
        for plain in stmt.query_map([], |r| r.get::<_, String>(0))? {
            readable.push((*table, *column, only.as_str(), plain?));
        }
    }
    let swept: bool = conn.query_row("SELECT EXISTS (SELECT 1 FROM settings WHERE key = ?1 AND value = '1')", [SWEPT], |r| r.get(0))?;
    if readable.is_empty() && swept {
        return Ok(());
    }
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    tx.execute("DELETE FROM settings WHERE key = ?1", [SWEPT])?;
    for (table, column, only, plain) in &readable {
        // By its value (`settings` has no rowid): what another connection wrote since is left alone.
        tx.execute(&format!("UPDATE {table} SET {column} = ?2 WHERE {only}{column} = ?1"), rusqlite::params![plain, seal(plain)?])?;
    }
    tx.commit()?;
    // What was there before lies in the file's free space, and in the write-ahead log, until both are written anew.
    conn.execute_batch("VACUUM")?;
    conn.execute("INSERT INTO settings(key, value) VALUES (?1, '1') ON CONFLICT(key) DO UPDATE SET value = '1'", [SWEPT])?;
    conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Library;

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("stash-logins-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Whether `text` can be read anywhere in the library's files.
    fn readable(dir: &Path, text: &str) -> Vec<String> {
        std::fs::read_dir(dir)
            .unwrap()
            .flatten()
            .filter(|e| std::fs::read(e.path()).unwrap().windows(text.len()).any(|w| w == text.as_bytes()))
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect()
    }

    #[test]
    fn a_login_is_sealed_and_opens_again() {
        let sealed = seal("SAPISID=abc").unwrap();
        assert!(sealed.starts_with(MARK) && !sealed.contains("SAPISID"));
        assert_eq!(open(&sealed).unwrap().as_deref(), Some("SAPISID=abc"));
        assert_eq!(open("kept-before").unwrap().as_deref(), Some("kept-before"));
        assert_eq!(seal("").unwrap(), "");
        assert_eq!(open(&format!("{MARK}{}", B64.encode([&b"stash-seal-1\0"[..], &[7u8; 40]].concat()))).unwrap(), None);
    }

    #[test]
    fn every_login_the_library_is_given_is_sealed_in_its_file() {
        let dir = scratch("new");
        let db = dir.join("library.db");
        let mut library = Library::open(&db).unwrap();
        for key in SETTINGS {
            library.set_setting(key, &format!("SECRET-{key}")).unwrap();
        }
        library.set_setting("volume", "40").unwrap();
        let brainz = library.add_scrobble_target("listenbrainz", "https://lb.test", "SECRET-brainz", None, 1).unwrap();
        let drive = library.keep_cloud_account(crate::cloud::Kind::Dropbox, "r", "Me", None, "SECRET-cloud", 1).unwrap();
        library.save_addon("a", "https://add.on/SECRET-link/manifest.json", "{}").unwrap();

        for key in SETTINGS {
            assert_eq!(library.setting(key).unwrap(), Some(format!("SECRET-{key}")));
        }
        assert_eq!(library.setting("volume").unwrap().as_deref(), Some("40"));
        assert_eq!(library.scrobble_token(brainz).unwrap().unwrap().2, "SECRET-brainz");
        assert_eq!(library.cloud_token(drive).unwrap().as_deref(), Some("SECRET-cloud"));
        library.set_cloud_token(drive, Some("SECRET-cloud-2")).unwrap();
        assert_eq!(library.cloud_token(drive).unwrap().as_deref(), Some("SECRET-cloud-2"));
        assert_eq!(library.addons().unwrap()[0].link, "https://add.on/SECRET-link/manifest.json");
        // What compares a login compares what it is, not how it is sealed.
        assert!(library.replace_addon("a", "https://add.on/SECRET-link/manifest.json", "{}", "https://add.on/SECRET-3", "{}").unwrap());
        assert!(!library.replace_addon("a", "https://add.on/SECRET-link/manifest.json", "{}", "x", "{}").unwrap());
        library.scrobble_trouble(brainz, "no", Some("SECRET-other"), 2).unwrap();
        assert!(!library.scrobble_targets().unwrap()[0].refused);
        library.scrobble_trouble(brainz, "no", Some("SECRET-brainz"), 2).unwrap();
        assert!(library.scrobble_targets().unwrap()[0].refused);
        assert_eq!(readable(&dir, "SECRET-"), Vec::<String>::new());
        drop(library);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn logins_kept_readable_by_a_version_before_are_sealed_in_the_library_and_its_copies() {
        let dir = scratch("old");
        let db = dir.join("library.db");
        drop(Library::open(&db).unwrap());
        let cookie = format!("SECRET-cookie-{}", "x".repeat(9000)); // longer than a page
        {
            let old = Connection::open(&db).unwrap();
            old.execute("DELETE FROM settings WHERE key = ?1", [SWEPT]).unwrap();
            for value in ["SECRET-earlier-session", &cookie] {
                old.execute("INSERT OR REPLACE INTO settings(key, value) VALUES ('youtube.login', ?1)", [value]).unwrap();
            }
            old.execute("INSERT INTO scrobble_targets(kind, url, token, added_at_ms) VALUES ('lastfm', 'u', 'SECRET-fm', 1)", []).unwrap();
            old.execute("INSERT INTO addons(id, link, manifest, position, added_at) VALUES ('a', 'https://h/SECRET-link', '{}', 1, 1)", []).unwrap();
        }
        let copy = dir.join("library.before-v31.db");
        Connection::open(&db).unwrap().execute("VACUUM INTO ?1", [copy.to_string_lossy()]).unwrap();
        assert!(readable(&dir, "SECRET-").contains(&"library.before-v31.db".to_string()));

        let library = Library::open(&db).unwrap();
        assert_eq!(library.setting("youtube.login").unwrap(), Some(cookie.clone()));
        assert_eq!(library.scrobble_token(1).unwrap().unwrap().2, "SECRET-fm");
        assert_eq!(library.addons().unwrap()[0].link, "https://h/SECRET-link");
        assert_eq!(readable(&dir, "SECRET-"), Vec::<String>::new());
        drop(library);
        // The copy put back is the library it was.
        std::fs::rename(&copy, dir.join("back.db")).unwrap();
        let back = Library::open(&dir.join("back.db")).unwrap();
        assert_eq!(back.setting("youtube.login").unwrap(), Some(cookie));
        drop(back);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_login_sealed_for_someone_else_reads_as_signed_out_and_the_library_opens() {
        let dir = scratch("other");
        let db = dir.join("library.db");
        let mut library = Library::open(&db).unwrap();
        // Sealed with a key this computer doesn't have (DPAPI refuses it too).
        let foreign = format!("{MARK}{}", B64.encode([&b"stash-seal-1\0"[..], &[7u8; 40]].concat()));
        library.conn.execute("INSERT INTO settings(key, value) VALUES ('youtube.login', ?1)", [&foreign]).unwrap();
        library.conn.execute("INSERT INTO addons(id, link, manifest, position, added_at) VALUES ('a', ?1, '{}', 1, 1)", [&foreign]).unwrap();
        assert_eq!(library.setting("youtube.login").unwrap(), None);
        assert_eq!(library.addons().unwrap()[0].link, "");
        library.set_setting("youtube.login", "again").unwrap();
        assert_eq!(library.setting("youtube.login").unwrap().as_deref(), Some("again"));
        drop(library);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
