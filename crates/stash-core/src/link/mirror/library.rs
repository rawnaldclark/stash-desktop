//! The library as the mirror reads and writes it (plan §2.4; the phone's `MirrorLibrary` / `RoomMirrorLibrary`).
//!
//! - A song is a `tracks` row: found as an import finds one (`import::same_song`: the ISRC, else the words with ISRCs that
//!   agree), else added as a described row. Every song is held, repeats too, so nothing is left out of a mirrored playlist.
//!   Written out as the library file writes a song, then read back through the web's own reader ([`song_in`]), so it is keyed
//!   exactly as every other device keys it.
//! - A like is `tracks.liked_at_ms`, where it was made `tracks.liked_on` (NULL unknown: [`crate::liked_on`]). A song's
//!   origins are those of every liked row read as it, together. A like received gives every liked row of its song the
//!   record's origins; an unlike clears every liked row of that song.
//! - This computer's own plays are `plays` and `heard`; another device's go into `mirror_plays` (History shows them "on
//!   ‹device›", and Statistics counts them; nothing that reads `plays` ever sees them).
//! - A playlist is a plain playlist or a followed shared mix: never a smart playlist (rules, not songs) nor one that follows a
//!   source's list (a service's, matched by its own id later).
//!
//! Every write is one transaction.

use std::collections::{HashMap, HashSet};

use rusqlite::{OptionalExtension, params};
use serde_json::{Map, Value, json};

use super::first::{MAX_PLAYLIST_NAME, cut_units};
use super::merge::{Follow, Origins, PlayRec, counts_as, newest_first};
use super::record::song_keep;
use super::song::{MSong, song_in};
use super::wire::{MAX_PL_ITEMS, is_list_id};
use crate::identity::{SongLike, fold, isrc_of, match_occurrences, text_key, words_key};
use crate::import::{Playlist, Song};
use crate::{Library, Result};

/// One of this computer's playlists as the mirror sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalPlaylist {
    pub id: i64,
    pub name: String,
    pub created_at: i64,
    pub follow: Option<Follow>,
    pub songs: usize,
    /// The list of a phone's it was taken from ([`phone_list`]), when it is a copy of one.
    pub from: Option<String>,
}

/// `external_id` when it names a list the phone it came from never sends to a space itself, as the phone's file names them: one
/// a service keeps, a mix, a saved album or a Stash Mix. Such a playlist is a copy here, which that phone must not take for
/// another playlist (sync-v1 §5.2 `from`). Not one made in Stash on the phone (`custom_…`), here (`desk-…`) or on the web, and
/// not an id the settings can't carry: said on every run, it would be read on none.
fn phone_list(external_id: &str) -> bool {
    let kept_there = ["spotify-", "youtube-", "soundcloud-", "stash-mix-", "qobuz-album-", "album-h"];
    kept_there.iter().any(|p| external_id.starts_with(p)) && is_list_id(external_id)
}

/// The playlists here that the account mirrors and no file brought (they came through the account, or were made here), by their
/// folded name: what an import looks through for a playlist none of its ids find. Someone who signs in first and then brings
/// the phone's library in has the phone's playlists here already, under ids no file knows.
#[derive(Default)]
pub(crate) struct ThroughAccount(HashMap<String, Vec<i64>>);

impl ThroughAccount {
    /// Those here now, in the library's order. `known`: the ids the file names, whose playlists it finds itself.
    pub(crate) fn of(conn: &rusqlite::Connection, known: &HashSet<&str>) -> Result<Self> {
        let mut stmt = conn.prepare(
            "SELECT id, name, external_id FROM playlists
             WHERE mirror_id IS NOT NULL AND follow_id IS NULL AND rules IS NULL AND source_list IS NULL
               AND (external_id IS NULL OR external_id LIKE 'desk-%') ORDER BY position, id",
        )?;
        let mut by_name: HashMap<String, Vec<i64>> = HashMap::new();
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            if !r.get::<_, Option<String>>(2)?.is_some_and(|id| known.contains(id.as_str())) {
                by_name.entry(fold(&r.get::<_, String>(1)?)).or_default().push(r.get(0)?);
            }
        }
        Ok(Self(by_name))
    }

    /// The one that is the file's `playlist`, given once: the first with its name of which one holds all the other's songs, in
    /// any order (sync-v1 §7.4's "same songs = one", either way round: the file or the account may be the newer). None for a
    /// shared mix, a smart playlist, and a list the phone keeps from an account ([`phone_list`]), which is never one of these.
    pub(crate) fn take(&mut self, conn: &rusqlite::Connection, playlist: &Playlist) -> Result<Option<i64>> {
        if playlist.follow_id.is_some() || playlist.rules.is_some() || phone_list(&playlist.external_id) {
            return Ok(None);
        }
        let Some(ids) = self.0.get_mut(&fold(&playlist.name)) else { return Ok(None) };
        for at in 0..ids.len() {
            let here: Vec<MSong> = playlist_rows(conn, ids[at])?.0.into_iter().filter_map(|(_, song)| song).collect();
            let all = |pairs: Vec<Option<usize>>| pairs.iter().all(Option::is_some);
            if all(match_occurrences(&here, &playlist.items)) || all(match_occurrences(&playlist.items, &here)) {
                return Ok(Some(ids.remove(at)));
            }
        }
        Ok(None)
    }
}

/// A playlist's content now.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LocalVersion {
    pub name: String,
    pub items: Vec<MSong>,
    pub follow: Option<Follow>,
    /// When it was last changed here (this computer's clock), 0 when unknown: the edit's stamp (sync-v1 §7.3).
    pub updated_at: i64,
    /// Rows here the mirror doesn't carry (not in `items`): songs it can't describe (a file with no tags), and songs past
    /// the [`MAX_PL_ITEMS`] it carries. They stay here when another device's version is written, and such a playlist is
    /// never "the same songs" as one in the space. 0 for a version that comes from elsewhere.
    pub held: usize,
    /// Some of the held rows are songs past the [`MAX_PL_ITEMS`] the mirror carries: a song moved past it would read as
    /// removed, so such a playlist is not sent while it is that long.
    pub over_cap: bool,
}

/// What a mirrored playlist is called here: trimmed, "Playlist" when empty, at most 100 UTF-16 units.
pub fn name_of(name: &str) -> String {
    let t = name.trim();
    cut_units(if t.is_empty() { "Playlist" } else { t }, MAX_PLAYLIST_NAME)
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

const SONG: &str = "t.id, t.title, a.name, al.title, t.duration_ms, t.isrc, t.art_url, t.added_at, t.origin";
const JOINS: &str = "JOIN artists a ON a.id = t.artist_id LEFT JOIN albums al ON al.id = t.album_id";

/// A song as the library file writes it (`Library::export`), read back by the web's reader: None for a file with no tags
/// (another device could not find it) or words that clean to nothing.
fn song_of_row(row: &rusqlite::Row<'_>, refs: &mut rusqlite::CachedStatement<'_>) -> rusqlite::Result<Option<(i64, MSong)>> {
    let (id, title, artist): (i64, String, String) = (row.get(0)?, row.get(1)?, row.get(2)?);
    let origin: String = row.get(8)?;
    if origin == "file" && artist == crate::scan::UNKNOWN_ARTIST {
        return Ok(None);
    }
    let mut item = Map::new();
    item.insert("title".into(), json!(title));
    item.insert("artist".into(), json!(artist));
    if let Some(album) = row.get::<_, Option<String>>(3)? {
        item.insert("album".into(), json!(album));
    }
    let duration_ms: i64 = row.get(4)?;
    if duration_ms > 0 {
        item.insert("durationMs".into(), json!(duration_ms));
    }
    if let Some(isrc) = row.get::<_, Option<String>>(5)? {
        item.insert("isrc".into(), json!(isrc));
    }
    let mut named = Map::new();
    let mut rows = refs.query([id])?;
    while let Some(r) = rows.next()? {
        named.insert(r.get::<_, String>(0)?, json!(r.get::<_, String>(1)?));
    }
    if !named.is_empty() {
        item.insert("refs".into(), Value::Object(named));
    }
    if let Some(cover) = row.get::<_, Option<String>>(6)?.filter(|c| c.starts_with("https://")) {
        item.insert("artwork".into(), json!([{ "url": cover }]));
    }
    item.insert("addedAt".into(), json!(row.get::<_, i64>(7)? * 1000));
    Ok(song_in(&Value::Object(item), 0).map(|s| (id, s)))
}

/// A playlist's rows in order: each row's song and the song as the mirror carries it, None for a row it doesn't (a song it
/// can't describe; any past the first [`MAX_PL_ITEMS`] it does). And whether a song it could describe is past that cap.
fn playlist_rows(conn: &rusqlite::Connection, id: i64) -> rusqlite::Result<(Vec<(i64, Option<MSong>)>, bool)> {
    let sql = format!("SELECT {SONG} FROM playlist_items i JOIN tracks t ON t.id = i.track_id {JOINS} WHERE i.playlist_id = ?1 ORDER BY i.position");
    let mut stmt = conn.prepare(&sql)?;
    let mut refs = conn.prepare_cached("SELECT source, ref FROM track_refs WHERE track_id = ?1 ORDER BY source")?;
    let mut rows = stmt.query([id])?;
    let (mut out, mut carried, mut over_cap) = (Vec::new(), 0usize, false);
    while let Some(row) = rows.next()? {
        let track: i64 = row.get(0)?;
        let song = song_of_row(row, &mut refs)?.map(|(_, s)| s);
        let song = match song {
            Some(s) if carried < MAX_PL_ITEMS => {
                carried += 1;
                Some(s)
            }
            Some(_) => {
                over_cap = true;
                None
            }
            None => None,
        };
        out.push((track, song));
    }
    Ok((out, over_cap))
}

/// This computer's own plays that started at `?1` (in `plays`, with the song's stored words key, or in `heard`): its words key
/// when stored, title, artist.
const OWN_PLAYS_AT: &str = "SELECT t.words_key, t.title, a.name FROM plays p JOIN tracks t ON t.id = p.track_id JOIN artists a ON a.id = t.artist_id
     WHERE p.played_at_ms = ?1
     UNION ALL SELECT NULL, title, artist FROM heard WHERE played_at_ms = ?1";

/// Whether an own play (its stored words key, title and artist) is the play of the words `words` at its start: sync-v1 §7.2
/// identifies a play by its words and when it started.
fn own_play_is(words: &str, key: Option<&str>, title: &str, artist: &str) -> bool {
    key == Some(words) || words_key(title, artist) == words
}

/// Drops the other devices' plays that are this computer's own (same words and start as a play in `plays` or `heard`): what
/// a build before [`Library::mirror_add_plays`] skipped them took in when the library mirrored under a new device id (V30),
/// and what an import brought after the account did. How many went.
pub(crate) fn drop_own_mirrored_plays(conn: &rusqlite::Connection) -> rusqlite::Result<usize> {
    let mirrored: Vec<(i64, String, i64)> = conn
        .prepare(
            "SELECT m.id, m.words_key, m.played_at_ms FROM mirror_plays m
             WHERE EXISTS (SELECT 1 FROM plays p WHERE p.played_at_ms = m.played_at_ms)
                OR EXISTS (SELECT 1 FROM heard h WHERE h.played_at_ms = m.played_at_ms)",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut own = conn.prepare(OWN_PLAYS_AT)?;
    let mut drop = conn.prepare("DELETE FROM mirror_plays WHERE id = ?1")?;
    let mut dropped = 0;
    for (id, words, at) in mirrored {
        let mine = own
            .query_map([at], |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?
            .into_iter()
            .any(|(key, title, artist)| own_play_is(&words, key.as_deref(), &title, &artist));
        if mine {
            dropped += drop.execute([id])?;
        }
    }
    Ok(dropped)
}

/// The songs a version from elsewhere names (`tracks`, this library's rows) with the rows here the mirror doesn't carry kept
/// (`rows`: the playlist now, each row and whether it is carried): each goes right after the carried row it followed when
/// that row is still in, else after the nearest carried one before it that is, else first. A song in the playlist more than
/// once is matched copy by copy, in order: the second copy here is the second in `tracks` (a row that followed it stays after
/// it, never moves to the first).
fn keep_held(tracks: &[i64], rows: &[(i64, bool)]) -> Vec<i64> {
    if rows.iter().all(|(_, carried)| *carried) {
        return tracks.to_vec();
    }
    let mut copies_at: HashMap<i64, Vec<usize>> = HashMap::new();
    for (i, t) in tracks.iter().enumerate() {
        copies_at.entry(*t).or_default().push(i);
    }
    // after[0]: first; after[i + 1]: right after tracks[i].
    let mut after: Vec<Vec<i64>> = vec![Vec::new(); tracks.len() + 1];
    let mut slot = 0usize;
    let mut copies_seen: HashMap<i64, usize> = HashMap::new();
    for (t, carried) in rows {
        if *carried {
            let copy = copies_seen.entry(*t).or_insert(0);
            if let Some(i) = copies_at.get(t).and_then(|at| at.get(*copy)) {
                slot = i + 1;
            }
            *copy += 1;
        } else {
            after[slot].push(*t);
        }
    }
    let mut out = Vec::with_capacity(tracks.len() + rows.len());
    out.append(&mut after[0]);
    for (i, t) in tracks.iter().enumerate() {
        out.push(*t);
        out.append(&mut after[i + 1]);
    }
    out
}

/// The library file's song (`import::Song`) for a mirrored one: what a new described row is made from.
fn import_song(s: &MSong) -> Song {
    Song {
        title: s.title.clone(),
        artist: s.artist.clone(),
        album: s.album.clone(),
        duration_ms: s.duration_ms.filter(|d| *d > 0).map(|d| d as u64),
        isrc: isrc_of(s),
        explicit: None,
        refs: s.refs.clone(),
        art_url: s.artwork.first().map(|a| a.url.clone()),
        added_at_ms: (s.added_at > 0).then_some(s.added_at),
    }
}

/// The liked rows as the songs [`Library::mirror_liked`] reads them: in its order, each row joins the first song listed
/// before it that it is the same song as ([`crate::identity::SongIndex`]), else is a song of its own. An unlike finds its song
/// the same way and clears that song's rows: every row read as it, never a row read as another song. ("Same song" doesn't
/// carry over: a song with no ISRC is the same as two recordings of its words with different ISRCs, which are two songs.)
#[derive(Default)]
struct LikedSongs {
    index: crate::identity::SongIndex<usize>,
    rows: Vec<Vec<i64>>,
}

impl LikedSongs {
    fn of(liked: &[(i64, MSong, Option<Origins>)]) -> LikedSongs {
        let mut out = LikedSongs::default();
        for (id, s, _) in liked {
            match out.index.find(s).copied() {
                Some(song) => out.rows[song].push(*id),
                None => {
                    out.index.add(s, out.rows.len());
                    out.rows.push(vec![*id]);
                }
            }
        }
        out
    }
    fn rows_of(&self, s: &impl SongLike) -> &[i64] {
        self.index.find(s).map(|song| self.rows[*song].as_slice()).unwrap_or_default()
    }
}

/// Every liked row with its song (repeats of one song too) and its origins, newest like first.
fn liked_rows(conn: &rusqlite::Connection) -> rusqlite::Result<Vec<(i64, MSong, Option<Origins>)>> {
    let sql = format!("SELECT {SONG}, t.liked_on FROM tracks t {JOINS} WHERE t.liked_at_ms IS NOT NULL ORDER BY t.liked_at_ms DESC, t.id");
    let mut stmt = conn.prepare(&sql)?;
    let mut refs = conn.prepare_cached("SELECT source, ref FROM track_refs WHERE track_id = ?1 ORDER BY source")?;
    let mut rows = stmt.query([])?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        let o = row.get::<_, Option<i64>>(9)?.map(Origins::from_bits);
        if let Some((id, s)) = song_of_row(row, &mut refs)? {
            out.push((id, s, o));
        }
    }
    Ok(out)
}

/// Two rows' origins as one song's: unknown when both are, else together, an unknown one counting as made in Stash.
fn together(a: Option<Origins>, b: Option<Origins>) -> Option<Origins> {
    match (a, b) {
        (None, None) => None,
        _ => Some(counts_as(a).with(counts_as(b))),
    }
}

impl Library {
    /// Liked songs, newest like first, one per song, each with its row.
    pub fn mirror_liked(&self) -> Result<Vec<(i64, MSong)>> {
        Ok(self.mirror_liked_on()?.into_iter().map(|(id, s, _)| (id, s)).collect())
    }

    /// Liked songs as [`Self::mirror_liked`] reads them, each with where it was liked: the origins of every liked row read
    /// as that song ([`LikedSongs`]) together, a row's unknown ones counting as made in Stash; unknown when every row's are.
    pub fn mirror_liked_on(&self) -> Result<Vec<(i64, MSong, Option<Origins>)>> {
        let mut index: crate::identity::SongIndex<usize> = crate::identity::SongIndex::new();
        let mut out: Vec<(i64, MSong, Option<Origins>)> = Vec::new();
        for (id, s, o) in self.mirror_liked_rows()? {
            match index.find(&s).copied() {
                Some(i) => out[i].2 = together(out[i].2, o),
                None => {
                    index.add(&s, out.len());
                    out.push((id, s, o));
                }
            }
        }
        Ok(out)
    }

    /// Likes `on` with their origins (sync-v1 §7.1 rule 8: a song not liked here is liked at `at`, added as a described row
    /// when the library lacks it; the song's liked rows, every one read as it, take the record's origins in place of their
    /// own, `None` unknown) and unlikes `off` (every liked row read as that song: [`LikedSongs`]), in one transaction. Says
    /// how many rows changed.
    pub fn mirror_set_likes(&mut self, on: &[(MSong, Option<Origins>)], off: &[MSong], at: i64) -> Result<usize> {
        let tx = self.conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let mut changed = 0;
        // The liked rows by song, read once when needed: an unlike, or a like whose song has another liked row.
        let mut songs: Option<LikedSongs> = None;
        if !on.is_empty() {
            let wanted: Vec<Song> = on.iter().map(|(s, _)| import_song(s)).collect();
            let ids = crate::import::adopt_in(&tx, &wanted)?;
            let mut like = tx.prepare_cached(
                "UPDATE tracks SET liked_at_ms = COALESCE(liked_at_ms, ?2), liked_on = ?3
                 WHERE id = ?1 AND (liked_at_ms IS NULL OR liked_on IS NOT ?3)",
            )?;
            // Another liked row that may be read as the same song (its words or its ISRC): only then are rows read by song.
            let mut others = tx.prepare_cached(
                "SELECT EXISTS (SELECT 1 FROM tracks t JOIN tracks o ON o.id <> t.id AND o.liked_at_ms IS NOT NULL
                                  AND (o.words_key = t.words_key OR (o.isrc IS NOT NULL AND o.isrc = t.isrc))
                                WHERE t.id = ?1)",
            )?;
            let mut done = HashSet::new();
            for ((s, o), id) in on.iter().zip(ids) {
                let bits = o.map(Origins::bits);
                if done.insert(id) {
                    changed += like.execute(params![id, at, bits])?;
                }
                if !others.query_row([id], |r| r.get::<_, bool>(0))? {
                    continue;
                }
                if songs.is_none() {
                    songs = Some(LikedSongs::of(&liked_rows(&tx)?));
                }
                for row in songs.as_ref().map(|g| g.rows_of(s)).unwrap_or_default() {
                    if done.insert(*row) {
                        changed += like.execute(params![row, at, bits])?;
                    }
                }
            }
        }
        if !off.is_empty() {
            let songs = match songs {
                Some(g) => g,
                None => LikedSongs::of(&liked_rows(&tx)?),
            };
            let mut clear =
                tx.prepare_cached("UPDATE tracks SET liked_at_ms = NULL, liked_on = NULL WHERE id = ?1 AND liked_at_ms IS NOT NULL")?;
            let mut done = HashSet::new();
            for s in off {
                for id in songs.rows_of(s) {
                    if done.insert(*id) {
                        changed += clear.execute([id])?;
                    }
                }
            }
        }
        tx.commit()?;
        Ok(changed)
    }

    /// Origins read again (sync-v1 §7.1 rules 4 and 10, a fill): each song's liked rows whose origins are unknown take the
    /// ones given; a row whose origins are known keeps them, and a song not liked here is left as it is. Says how many rows
    /// changed.
    pub fn mirror_fill_likes(&mut self, fills: &[(MSong, Origins)]) -> Result<usize> {
        if fills.is_empty() {
            return Ok(0);
        }
        let tx = self.conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let songs = LikedSongs::of(&liked_rows(&tx)?);
        let mut changed = 0;
        {
            let mut fill =
                tx.prepare_cached("UPDATE tracks SET liked_on = ?2 WHERE id = ?1 AND liked_at_ms IS NOT NULL AND liked_on IS NULL")?;
            for (s, o) in fills {
                for id in songs.rows_of(s) {
                    changed += fill.execute(params![id, o.bits()])?;
                }
            }
        }
        tx.commit()?;
        Ok(changed)
    }

    /// Every liked row with its song (repeats of one song too) and its origins, in [`Self::mirror_liked`]'s order.
    fn mirror_liked_rows(&self) -> Result<Vec<(i64, MSong, Option<Origins>)>> {
        Ok(liked_rows(&self.conn)?)
    }

    /// This computer's own plays (the library's songs' and the ones heard from a source) that started at or after `since`,
    /// newest first, at most `limit`.
    pub fn mirror_own_plays(&self, since: i64, limit: usize) -> Result<Vec<PlayRec<MSong>>> {
        let mut out = Vec::new();
        {
            let sql = format!(
                "SELECT {SONG}, p.played_at_ms FROM plays p JOIN tracks t ON t.id = p.track_id {JOINS}
                 WHERE p.played_at_ms >= ?1 ORDER BY p.played_at_ms DESC, t.id LIMIT ?2"
            );
            let mut stmt = self.conn.prepare(&sql)?;
            let mut refs = self.conn.prepare_cached("SELECT source, ref FROM track_refs WHERE track_id = ?1 ORDER BY source")?;
            let mut rows = stmt.query(params![since, limit as i64])?;
            while let Some(row) = rows.next()? {
                if let Some((_, s)) = song_of_row(row, &mut refs)? {
                    out.push(PlayRec { s, played_at: row.get(9)?, origin: None });
                }
            }
        }
        {
            let mut stmt = self.conn.prepare(
                "SELECT source, ref, title, artist, album, duration_ms, art_url, played_at_ms FROM heard
                 WHERE played_at_ms >= ?1 ORDER BY played_at_ms DESC LIMIT ?2",
            )?;
            let mut rows = stmt.query(params![since, limit as i64])?;
            while let Some(row) = rows.next()? {
                let mut item = json!({ "title": row.get::<_, String>(2)?, "artist": row.get::<_, String>(3)? });
                let (source, theirs): (String, String) = (row.get(0)?, row.get(1)?);
                item["refs"] = Value::Object(Map::from_iter([(source, json!(theirs))]));
                if let Some(album) = row.get::<_, Option<String>>(4)? {
                    item["album"] = json!(album);
                }
                if let Some(d) = row.get::<_, Option<i64>>(5)?.filter(|d| *d > 0) {
                    item["durationMs"] = json!(d);
                }
                if let Some(cover) = row.get::<_, Option<String>>(6)?.filter(|c| c.starts_with("https://")) {
                    item["artwork"] = json!([{ "url": cover }]);
                }
                if let Some(s) = song_in(&item, 0) {
                    out.push(PlayRec { s, played_at: row.get(7)?, origin: None });
                }
            }
        }
        newest_first(&mut out, |p| p.played_at);
        out.truncate(limit);
        Ok(out)
    }

    /// When the `n`-th newest own play started (1-based), or 0 when there are fewer.
    pub fn mirror_own_play_at(&self, n: usize) -> Result<i64> {
        if n < 1 {
            return Ok(0);
        }
        let at: Option<i64> = self
            .conn
            .query_row(
                "SELECT played_at_ms FROM (SELECT played_at_ms FROM plays UNION ALL SELECT played_at_ms FROM heard)
                 ORDER BY played_at_ms DESC LIMIT 1 OFFSET ?1",
                [(n - 1) as i64],
                |r| r.get(0),
            )
            .optional()?;
        Ok(at.unwrap_or(0))
    }

    /// Plays from other devices (`origin` set), into `mirror_plays`; one already here (same words and start) is skipped, and
    /// so is one this computer played itself (in `plays` or `heard`): its own plays, sent under the device id it had before a
    /// sign-out, come back from the space under that id and are never another device's. Linked to the library's row when it
    /// has the song; nothing is added to the library for it.
    pub fn mirror_add_plays(&mut self, plays: &[PlayRec<MSong>]) -> Result<usize> {
        if plays.is_empty() {
            return Ok(0);
        }
        let tx = self.conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let mut added = 0;
        {
            let mut put = tx.prepare_cached(
                "INSERT OR IGNORE INTO mirror_plays(track_id, words_key, played_at_ms, device, title, artist, album, duration_ms,
                                                    art_url, source, ref, song)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            )?;
            let mut own = tx.prepare_cached(OWN_PLAYS_AT)?;
            for p in plays {
                let Some(device) = p.origin.as_deref() else { continue };
                let s = &p.s;
                let words = words_key(&s.title, &s.artist);
                let played_here = own
                    .query_map([p.played_at], |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?
                    .collect::<rusqlite::Result<Vec<_>>>()?
                    .into_iter()
                    .any(|(key, title, artist)| own_play_is(&words, key.as_deref(), &title, &artist));
                if played_here {
                    continue;
                }
                let track = crate::import::same_song(&tx, &words, isrc_of(s).as_deref())?;
                let (source, theirs) = match s.refs.first() {
                    Some((k, v)) => (Some(k.as_str()), Some(v.as_str())),
                    None => (None, None),
                };
                added += put.execute(params![
                    track,
                    text_key(&s.title, &s.artist),
                    p.played_at,
                    device,
                    s.title,
                    s.artist,
                    s.album,
                    s.duration_ms,
                    s.artwork.first().map(|a| a.url.as_str()),
                    source,
                    theirs,
                    song_keep(s).to_string(),
                ])?;
            }
        }
        tx.commit()?;
        Ok(added)
    }

    /// Drops the plays that came from `origin` and started before `before`.
    pub fn mirror_drop_plays_from(&mut self, origin: &str, before: i64) -> Result<usize> {
        Ok(self.conn.execute("DELETE FROM mirror_plays WHERE device = ?1 AND played_at_ms < ?2", params![origin, before])?)
    }

    /// Drops every other device's plays that started before `before`; never this computer's own.
    pub fn mirror_drop_others_before(&mut self, before: i64) -> Result<usize> {
        Ok(self.conn.execute("DELETE FROM mirror_plays WHERE played_at_ms < ?1", [before])?)
    }

    /// "Clear on all your devices" from another device: every other device's play before `before`, and this computer's own from
    /// `floor` on (the plays the mirror covers). A song's play count goes down by the plays it lost.
    pub fn mirror_drop_plays_before(&mut self, before: i64, floor: i64) -> Result<()> {
        let tx = self.conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        tx.execute("DELETE FROM mirror_plays WHERE played_at_ms < ?1", [before])?;
        if before > floor {
            let lost: Vec<(i64, i64)> = tx
                .prepare("SELECT track_id, COUNT(*) FROM plays WHERE played_at_ms >= ?1 AND played_at_ms < ?2 GROUP BY track_id")?
                .query_map(params![floor, before], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?;
            tx.execute("DELETE FROM plays WHERE played_at_ms >= ?1 AND played_at_ms < ?2", params![floor, before])?;
            tx.execute("DELETE FROM heard WHERE played_at_ms >= ?1 AND played_at_ms < ?2", params![floor, before])?;
            let mut fix = tx.prepare_cached(
                "UPDATE tracks SET play_count = MAX(play_count - ?2, 0),
                                   last_played_at = (SELECT MAX(played_at_ms) / 1000 FROM plays WHERE track_id = ?1)
                 WHERE id = ?1",
            )?;
            for (id, n) in lost {
                fix.execute(params![id, n])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// The playlists the mirror can carry: plain ones and followed shared mixes, in the library's order. Never a smart playlist
    /// nor one that follows a source's list.
    pub fn mirror_playlists(&self) -> Result<Vec<LocalPlaylist>> {
        let mut stmt = self.conn.prepare(
            "SELECT p.id, p.name, p.created_at_ms, p.follow_id, p.follow_version,
                    (SELECT COUNT(*) FROM playlist_items i WHERE i.playlist_id = p.id), p.external_id
             FROM playlists p WHERE p.rules IS NULL AND p.source_list IS NULL ORDER BY p.position, p.id",
        )?;
        let rows = stmt.query_map([], |r| {
            let follow = match r.get::<_, Option<String>>(3)? {
                Some(id) => Some(Follow { id, version: r.get::<_, Option<i64>>(4)?.unwrap_or(1).max(1) }),
                None => None,
            };
            Ok(LocalPlaylist {
                id: r.get(0)?,
                name: name_of(&r.get::<_, String>(1)?),
                created_at: r.get::<_, Option<i64>>(2)?.unwrap_or(0),
                follow,
                songs: r.get::<_, i64>(5)? as usize,
                from: r.get::<_, Option<String>>(6)?.filter(|id| phone_list(id)),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Playlist `id`'s content now, or None when it is gone or not one the mirror carries.
    pub fn mirror_playlist(&self, id: i64) -> Result<Option<LocalVersion>> {
        // name, follow id and version, updated at
        type Head = (String, Option<String>, Option<i64>, Option<i64>);
        let head: Option<Head> = self
            .conn
            .query_row(
                "SELECT name, follow_id, follow_version, updated_at_ms FROM playlists
                 WHERE id = ?1 AND rules IS NULL AND source_list IS NULL",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        let Some((name, follow_id, follow_version, updated_at)) = head else { return Ok(None) };
        let (rows, over_cap) = playlist_rows(&self.conn, id)?;
        let held = rows.iter().filter(|(_, s)| s.is_none()).count();
        Ok(Some(LocalVersion {
            name: name_of(&name),
            items: rows.into_iter().filter_map(|(_, s)| s).collect(),
            follow: follow_id.map(|id| Follow { id, version: follow_version.unwrap_or(1).max(1) }),
            updated_at: updated_at.unwrap_or(0),
            held,
            over_cap,
        }))
    }

    /// Writes a mirrored playlist in one transaction: `id`'s name, follow and songs (a song the library lacks is added as a
    /// described row), or a new playlist (the next position, in no folder) when `id` is None or gone. The playlist then mirrors
    /// as `mirror_id`. Its id.
    pub fn mirror_put_playlist(&mut self, id: Option<i64>, mirror_id: &str, v: &LocalVersion) -> Result<i64> {
        let now = now_ms();
        let name = name_of(&v.name);
        let tx = self.conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let songs: Vec<Song> = v.items.iter().map(import_song).collect();
        let tracks = crate::import::adopt_in(&tx, &songs)?;
        let carried = "rules IS NULL AND source_list IS NULL";
        let existing: Option<i64> = match id {
            Some(id) => tx.query_row(&format!("SELECT id FROM playlists WHERE id = ?1 AND {carried}"), [id], |r| r.get(0)).optional()?,
            None => None,
        };
        let existing = match existing {
            Some(id) => Some(id),
            None => tx
                .query_row(&format!("SELECT id FROM playlists WHERE mirror_id = ?1 AND {carried}"), [mirror_id], |r| r.get(0))
                .optional()?,
        };
        let pid = match existing {
            Some(pid) => pid,
            None => {
                let next: i64 = tx.query_row("SELECT IFNULL(MAX(id), 0) + 1 FROM playlists", [], |r| r.get(0))?;
                tx.execute(
                    "INSERT INTO playlists(id, external_id, name, created_at_ms, updated_at_ms, position)
                     VALUES (?1, ?2, ?3, ?4, ?4, (SELECT IFNULL(MAX(position), 0) + 1 FROM playlists))",
                    params![next, format!("desk-{now}-{next}"), name, now],
                )?;
                next
            }
        };
        tx.execute("UPDATE playlists SET mirror_id = NULL WHERE mirror_id = ?1 AND id <> ?2", params![mirror_id, pid])?;
        let (follow_id, follow_version) = match &v.follow {
            Some(f) => (Some(f.id.as_str()), Some(f.version)),
            None => (None, None),
        };
        let changed = tx.execute(
            "UPDATE playlists SET name = ?2, follow_id = ?3, follow_version = ?4, mirror_id = ?5
             WHERE id = ?1 AND (name <> ?2 OR follow_id IS NOT ?3 OR follow_version IS NOT ?4 OR mirror_id IS NOT ?5)",
            params![pid, name, follow_id, follow_version, mirror_id],
        )?;
        // The rows the mirror doesn't carry stay where they were (a file with no tags is never another device's to remove).
        let (rows, _) = playlist_rows(&tx, pid)?;
        let rows: Vec<(i64, bool)> = rows.into_iter().map(|(t, s)| (t, s.is_some())).collect();
        let had: Vec<i64> = rows.iter().map(|(t, _)| *t).collect();
        let tracks = keep_held(&tracks, &rows);
        if had != tracks {
            tx.execute("DELETE FROM playlist_items WHERE playlist_id = ?1", [pid])?;
            let mut put = tx.prepare_cached("INSERT INTO playlist_items(playlist_id, position, track_id) VALUES (?1, ?2, ?3)")?;
            for (i, t) in tracks.iter().enumerate() {
                put.execute(params![pid, i as i64, t])?;
            }
        }
        if changed > 0 || had != tracks {
            tx.execute("UPDATE playlists SET updated_at_ms = ?2 WHERE id = ?1", params![pid, now])?;
        }
        tx.commit()?;
        Ok(pid)
    }

    /// A page of other devices' plays, newest first: what History merges with this computer's own. Each with the library's
    /// row for its song when it has one (played as that row), else as it was described.
    pub fn mirrored_plays_at(&self, offset: usize, limit: usize) -> Result<Vec<MirroredPlay>> {
        let sql = "SELECT m.device, m.played_at_ms, m.title, m.artist, m.album, m.duration_ms, m.art_url, m.source, m.ref, m.track_id
                   FROM mirror_plays m ORDER BY m.played_at_ms DESC, m.id LIMIT ?1 OFFSET ?2";
        let plays: Vec<(MirroredPlay, Option<i64>)> = self
            .conn
            .prepare(sql)?
            .query_map(params![limit as i64, offset as i64], |r| {
                Ok((
                    MirroredPlay {
                        device: r.get(0)?,
                        played_at_ms: r.get(1)?,
                        title: r.get(2)?,
                        artist: r.get(3)?,
                        album: r.get(4)?,
                        duration_ms: r.get::<_, Option<i64>>(5)?.map(|d| d.max(0) as u64),
                        art: r.get(6)?,
                        source: r.get(7)?,
                        source_ref: r.get(8)?,
                        row: None,
                    },
                    r.get(9)?,
                ))
            })?
            .collect::<rusqlite::Result<_>>()?;
        let one = format!(
            "SELECT {} FROM tracks t {} WHERE t.id = ?1",
            crate::library::TRACK_COLUMNS,
            crate::library::TRACK_JOINS
        );
        let mut row_of = self.conn.prepare_cached(&one)?;
        let mut out = Vec::with_capacity(plays.len());
        for (mut p, track) in plays {
            if let Some(id) = track {
                p.row = row_of.query_row([id], crate::library::track_row).optional()?.map(|mut row| {
                    row.played_at_ms = Some(p.played_at_ms);
                    row
                });
            }
            out.push(p);
        }
        Ok(out)
    }
}

/// A play from another device, as History shows it: "on ‹device›" (the window names the device).
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MirroredPlay {
    pub device: String,
    pub played_at_ms: i64,
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub duration_ms: Option<u64>,
    pub art: Option<String>,
    /// Where a source finds it, when it named one.
    pub source: Option<String>,
    #[serde(rename = "ref")]
    pub source_ref: Option<String>,
    /// The library's row for the song, when it has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub row: Option<crate::library::TrackRow>,
}
