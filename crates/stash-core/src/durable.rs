//! Writes that survive the computer going off: a file's bytes on the disk before it is named, and the naming itself on the
//! disk before the caller goes on. For the files that are written beside another name and then renamed over it (what this
//! computer keeps of the sync service, a library's safety copy): without these, a power cut after the rename could leave
//! the new name pointing at bytes the disk never got.

use std::path::Path;

/// The file's bytes on the disk. Opened for writing (Windows flushes only a handle that may write), nothing written.
pub fn sync_file(path: &Path) -> std::io::Result<()> {
    std::fs::OpenOptions::new().write(true).open(path)?.sync_all()
}

/// Renames `from` over `to` and returns once the rename is on the disk: on Windows with `MOVEFILE_WRITE_THROUGH`, elsewhere
/// with the folder synced after. The caller has synced `from`'s bytes ([`sync_file`]) first.
pub fn rename(from: &Path, to: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt as _;
        use windows::Win32::Storage::FileSystem::{MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW};
        let wide = |p: &Path| p.as_os_str().encode_wide().chain(std::iter::once(0)).collect::<Vec<u16>>();
        let (f, t) = (wide(from), wide(to));
        // SAFETY: both are NUL-terminated wide strings that outlive the call.
        unsafe {
            MoveFileExW(windows::core::PCWSTR(f.as_ptr()), windows::core::PCWSTR(t.as_ptr()), MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)
        }
        .map_err(|e| std::io::Error::from_raw_os_error(e.code().0 & 0xFFFF))
    }
    #[cfg(not(windows))]
    {
        std::fs::rename(from, to)?;
        match to.parent().filter(|p| !p.as_os_str().is_empty()) {
            Some(folder) => std::fs::File::open(folder)?.sync_all(),
            None => std::fs::File::open(".")?.sync_all(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_synced_file_renamed_over_another_replaces_it_whole() {
        let dir = std::env::temp_dir().join(format!("stash-durable-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (part, file) = (dir.join("kept.dat.part"), dir.join("kept.dat"));
        std::fs::write(&file, b"old").unwrap();
        std::fs::write(&part, b"new bytes").unwrap();
        sync_file(&part).unwrap();
        rename(&part, &file).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"new bytes");
        assert!(!part.exists());
        // Nothing to rename: an error, and the file is as it was.
        assert!(rename(&part, &file).is_err());
        assert!(sync_file(&part).is_err());
        assert_eq!(std::fs::read(&file).unwrap(), b"new bytes");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
