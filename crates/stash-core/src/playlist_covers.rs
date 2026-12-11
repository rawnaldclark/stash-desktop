//! A playlist's own cover picture: one JPEG a playlist, kept in `playlist_covers` (V31). The mirror carries it through a Stash
//! account (sync-v1 §12, `link/mirror/covers.rs`); a window shows it where the playlist's tile shows (in place of the mosaic of
//! its songs' covers), and the listener changes or removes it on the playlist's page.
//!
//! A picture here is a JPEG the mirror carries: at most [`MAX_COVER_BYTES`] and passing [`jpeg_size`]'s check (the window makes a
//! 512 px one at quality 85). Setting or removing one is not an edit of the playlist's songs or name: the playlist's edit time
//! stays, so the cover never changes what the mirror says of the playlist itself.

use rusqlite::{OptionalExtension, params};

use crate::link::crypto::{b64u, sha256};
use crate::link::mirror::covers::{MAX_COVER_BYTES, carried_size};
use crate::{Library, Result};

/// A playlist's cover as kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaylistCover {
    pub jpeg: Vec<u8>,
    /// base64url(SHA-256(jpeg)): the hash the mirror's records name it by.
    pub sha: String,
    pub w: u32,
    pub h: u32,
}

/// What setting a cover did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoverSet {
    /// Kept (or it was this very picture already: `changed` false).
    Set { sha: String, changed: bool },
    /// No such playlist.
    NoPlaylist,
    /// Not a picture the mirror carries (not a JPEG this check passes, or over the size): said so, nothing changed.
    NotCarried,
}

impl Library {
    /// The picture of playlist `id`, when it has one.
    pub fn playlist_cover(&self, id: i64) -> Result<Option<PlaylistCover>> {
        Ok(self
            .conn
            .query_row("SELECT jpeg, sha, w, h FROM playlist_covers WHERE playlist_id = ?1", [id], |r| {
                Ok(PlaylistCover { jpeg: r.get(0)?, sha: r.get(1)?, w: r.get(2)?, h: r.get(3)? })
            })
            .optional()?)
    }

    /// The hash of playlist `id`'s picture, with its size, without reading the picture.
    pub fn playlist_cover_info(&self, id: i64) -> Result<Option<(String, u32, u32)>> {
        Ok(self
            .conn
            .query_row("SELECT sha, w, h FROM playlist_covers WHERE playlist_id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .optional()?)
    }

    /// Gives playlist `id` this picture, in place of its own and of the mosaic. Nothing else of the playlist changes.
    pub fn set_playlist_cover(&mut self, id: i64, jpeg: &[u8]) -> Result<CoverSet> {
        let Some((w, h)) = carried_size(jpeg).filter(|_| jpeg.len() <= MAX_COVER_BYTES) else { return Ok(CoverSet::NotCarried) };
        let sha = b64u(&sha256(jpeg));
        let tx = self.conn.transaction()?;
        let exists: Option<i64> = tx.query_row("SELECT id FROM playlists WHERE id = ?1", [id], |r| r.get(0)).optional()?;
        if exists.is_none() {
            return Ok(CoverSet::NoPlaylist);
        }
        let had: Option<String> = tx.query_row("SELECT sha FROM playlist_covers WHERE playlist_id = ?1", [id], |r| r.get(0)).optional()?;
        if had.as_deref() == Some(sha.as_str()) {
            return Ok(CoverSet::Set { sha, changed: false });
        }
        tx.execute(
            "INSERT INTO playlist_covers(playlist_id, jpeg, sha, w, h) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(playlist_id) DO UPDATE SET jpeg = ?2, sha = ?3, w = ?4, h = ?5",
            params![id, jpeg, sha, w, h],
        )?;
        tx.commit()?;
        Ok(CoverSet::Set { sha, changed: true })
    }

    /// Whether playlist `id` is here, and its picture's hash and size when it has one: `None` no such playlist, `Some(None)` no
    /// picture. What the mirror reads of a playlist's cover on a run, without reading the picture.
    pub fn playlist_cover_state(&self, id: i64) -> Result<Option<Option<(String, u32, u32)>>> {
        let here: Option<i64> = self.conn.query_row("SELECT id FROM playlists WHERE id = ?1", [id], |r| r.get(0)).optional()?;
        if here.is_none() {
            return Ok(None);
        }
        Ok(Some(self.playlist_cover_info(id)?))
    }

    /// Takes playlist `id`'s own picture away (its songs' covers show again). False when it had none.
    pub fn remove_playlist_cover(&mut self, id: i64) -> Result<bool> {
        Ok(self.conn.execute("DELETE FROM playlist_covers WHERE playlist_id = ?1", [id])? > 0)
    }
}
