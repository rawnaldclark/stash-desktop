//! Which of the library's playlists each playlist of a file is.
//!
//! One playlist goes by several ids. The phone's library file calls it by its number there (`app-12`), which another phone,
//! or the same one after Stash was installed again, gives to another playlist; by cable the phone sends it under an id of its
//! own (`custom_…`); and one that came through the listener's Stash account has an id made here (`desk-…`), which no file
//! names. Told apart by those ids alone, every playlist of someone who signed in before bringing the phone's library in would
//! be there twice, on every device, and a second phone's file would pour its songs into whichever playlists have its numbers.

use std::collections::{HashMap, HashSet};

use rusqlite::{Connection, OptionalExtension};

use super::Playlist;
use crate::Result;
use crate::identity::{fold, match_occurrences};
use crate::link::mirror::library::{phone_list, playlist_songs};
use crate::link::mirror::record::copies_of_lists;
use crate::link::mirror::song::MSong;

/// Whether `id` is a phone's number for a playlist (`app-12`). Any other id is the same playlist's in every file.
pub(super) fn is_number(id: &str) -> bool {
    id.strip_prefix("app-").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// The id a phone's playlist goes by when its number is another playlist's here: its number and when it was made. None when the
/// file doesn't say when.
pub(super) fn number_and_time(p: &Playlist) -> Option<String> {
    p.created_at_ms.filter(|_| is_number(&p.external_id)).map(|made| format!("{}-{made}", p.external_id))
}

/// A playlist's name as two are compared: folded, or as written when nothing of it is a letter or a digit ("🖤" is not "🌙").
fn name_key(name: &str) -> String {
    let folded = fold(name);
    if folded.is_empty() { name.trim().to_string() } else { folded }
}

/// A playlist here.
struct Here {
    id: i64,
    /// Its name ([`name_key`]).
    name: String,
    external_id: Option<String>,
    created_at_ms: Option<i64>,
    /// The account has it too.
    mirrored: bool,
    /// Its songs are its own: no shared mix, no smart playlist, not a source's list.
    plain: bool,
}

/// By the file's id for it, the playlist here that each of `theirs` is: all the file's playlists, with all their songs. One that
/// is none of those here isn't in it.
///
/// - Its id says so, or the shared mix it follows. The phone calls a playlist it got from the account by its mirror id
///   (`custom_sync_…`), and the account's settings name the copy another computer made of a list the phone keeps from a
///   service (sync-v1 §5.2 `from`).
/// - A number ([`is_number`]) says so only with when the playlist was made, or with its name, or with at least half of the
///   file's songs in the playlist (the last two are the phone's own rule for its files).
/// - The account's playlist of that name is it when at least half of all the songs of the two are in both: the file or the
///   account may be the newer. One that is in no account, when their songs are the same.
///
/// A list the phone keeps from a service ([`phone_list`], or in `kept_there`) is never the listener's own by its name: its songs
/// would take the place of theirs. The surest go together first, then the closest, each once: of two with one name each finds its
/// own, and a library that has a playlist twice already ("Night drive" and "Night drive (computer)") gets no third.
pub(super) fn playlists(conn: &Connection, theirs: &[Playlist], kept_there: &HashSet<String>) -> Result<HashMap<String, i64>> {
    let by = |column: &str, value: &str| -> Result<Option<i64>> {
        let sql = format!("SELECT id FROM playlists WHERE {column} = ?1 ORDER BY id LIMIT 1");
        Ok(conn.prepare_cached(&sql)?.query_row([value], |r| r.get(0)).optional()?)
    };
    let copies = copies_of_lists(conn)?;
    let mut found: HashMap<String, i64> = HashMap::new();
    let mut taken: HashSet<i64> = HashSet::new();
    for p in theirs {
        let id = p.external_id.as_str();
        let mut here = match &p.follow_id {
            Some(mix) => by("follow_id", mix)?,
            None => None,
        };
        if here.is_none() && let Some(id) = number_and_time(p) {
            here = by("external_id", &id)?;
        } else if here.is_none() && !is_number(id) {
            here = by("external_id", id)?;
            let mirror_ids = id.strip_prefix("custom_sync_").into_iter();
            for mirror_id in mirror_ids.chain(copies.iter().filter(|(_, list)| *list == id).map(|(mid, _)| mid.as_str())) {
                if here.is_none() {
                    here = by("mirror_id", mirror_id)?;
                }
            }
        }
        if let Some(here) = here {
            found.insert(p.external_id.clone(), here);
            taken.insert(here);
        }
    }

    let all: Vec<Here> = conn
        .prepare(
            "SELECT id, name, external_id, created_at_ms, mirror_id IS NOT NULL,
                    follow_id IS NULL AND rules IS NULL AND source_list IS NULL
             FROM playlists ORDER BY position, id",
        )?
        .query_map([], |r| {
            Ok(Here {
                id: r.get(0)?,
                name: name_key(&r.get::<_, String>(1)?),
                external_id: r.get(2)?,
                created_at_ms: r.get(3)?,
                mirrored: r.get(4)?,
                plain: r.get(5)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    // Whether it is sure (the number, when it was made and the name all say so), how alike the two are (1: the same songs), and
    // whether they have one name.
    type Pair<'p> = ((bool, f64, bool), &'p str, i64);
    let mut pairs: Vec<Pair<'_>> = Vec::new();
    let mut songs: HashMap<i64, Vec<MSong>> = HashMap::new();
    for p in theirs.iter().filter(|p| !found.contains_key(&p.external_id)) {
        let id = p.external_id.as_str();
        let own = p.follow_id.is_none() && p.rules.is_none() && !phone_list(id) && !kept_there.contains(id);
        let name = name_key(&p.name);
        for here in all.iter().filter(|h| !taken.contains(&h.id)) {
            let (named, numbered) = (here.name == name, here.external_id.as_deref() == Some(id));
            if !numbered && !(named && own && here.plain) {
                continue;
            }
            if !songs.contains_key(&here.id) {
                songs.insert(here.id, playlist_songs(conn, here.id)?);
            }
            let held = &songs[&here.id];
            let both = match_occurrences(held, &p.items).iter().flatten().count();
            let either = held.len() + p.items.len() - both;
            let made_then = numbered && p.created_at_ms.is_some() && here.created_at_ms == p.created_at_ms;
            let is_it = if numbered {
                made_then || named || (both > 0 && both * 2 >= p.items.len())
            } else if here.mirrored {
                both * 2 >= either
            } else {
                both == either
            };
            if is_it {
                let alike = if either == 0 { 1.0 } else { both as f64 / either as f64 };
                pairs.push(((made_then && named, alike, named), id, here.id));
            }
        }
    }
    // Stable: of equals, the file's first with the library's first.
    pairs.sort_by(|(a, ..), (b, ..)| b.partial_cmp(a).expect("never NaN"));
    for (_, id, here) in pairs {
        if !found.contains_key(id) && taken.insert(here) {
            found.insert(id.to_string(), here);
        }
    }
    Ok(found)
}
