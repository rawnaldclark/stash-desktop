//! Bringing a library in from another Stash: the Android app or the web player.
//!
//! What comes in are descriptions of songs (title, artist, album, length, ISRC, and the ids other sources know them
//! by), with the listener's likes, playlists and plays. No audio travels. A song the library already has, as a file
//! or from an earlier import, is recognised by [`crate::identity`] and gains what the import knows about it; a song
//! it does not have becomes a row of its own, which plays through the listener's add-ons.
//!
//! Importing adds. It never removes, reorders or un-likes, so the same file can be imported twice, and a newer one
//! after an older one.

pub mod android;
mod same_playlist;
pub mod web_library;

use std::collections::{BTreeSet, HashMap, HashSet};

use rusqlite::{OptionalExtension, params};
use serde::Serialize;

use crate::identity::{SongIndex, SongWords, isrcs_agree, words_key};
use crate::library::{Library, NewTrack, Origin, Writer};
use crate::liked_on::{Origins, counts_as};
use crate::link::mirror::library::{drop_own_mirrored_plays, phone_list};
use crate::link::mirror::record::are_copies;

/// A song as an import describes it. Already cleaned by the reader that made it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Song {
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    /// The recording's own length, when the writer could vouch for it.
    pub duration_ms: Option<u64>,
    pub isrc: Option<String>,
    pub explicit: Option<bool>,
    /// What other sources call this song: (source id, that source's id for it).
    pub refs: Vec<(String, String)>,
    /// A cover on the web (https).
    pub art_url: Option<String>,
    pub added_at_ms: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Playlist {
    /// The writer's own id for the playlist: importing again merges into it (`same_playlist` says which one here it is).
    pub external_id: String,
    pub name: String,
    pub items: Vec<Song>,
    pub created_at_ms: Option<i64>,
    pub updated_at_ms: Option<i64>,
    /// Set for a shared mix someone else owns: its share id.
    pub follow_id: Option<String>,
    pub follow_version: Option<i64>,
    pub follow_shared_by: Option<String>,
    /// A smart playlist's rules (another desktop Stash wrote it): it is made with them and without its songs.
    pub rules: Option<crate::smart::Rules>,
}

/// Everything one file holds.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Incoming {
    /// What kind of file it was: "web-library" (the shared library file) or "android-library" (the app's database
    /// or its backup archive).
    pub source: &'static str,
    /// Who wrote it, in the file's own words.
    pub generator: Option<String>,
    /// Each like: the song, when it was liked, and where it was made (sync-v1 §7.1; `None` when the file does not say).
    pub likes: Vec<(Song, i64, Option<Origins>)>,
    pub playlists: Vec<Playlist>,
    /// Plays that counted, with when each started.
    pub plays: Vec<(Song, i64)>,
    /// Songs of the library that are in none of the above.
    pub songs: Vec<Song>,
    /// Songs the listener chose not to play there (the app's blocklist): title, artist, and when.
    pub blocked: Vec<(String, String, i64)>,
}

/// What an import changed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Summary {
    /// Songs the library did not have.
    pub songs_added: usize,
    /// Songs it had already (as a file, or from before).
    pub songs_already: usize,
    pub likes_added: usize,
    pub likes_already: usize,
    pub playlists_added: usize,
    /// Playlists that were here and gained the songs they lacked.
    pub playlists_merged: usize,
    pub playlist_songs_added: usize,
    pub plays_added: usize,
    pub plays_already: usize,
    /// Songs chosen not to be played there that were not here yet.
    pub blocks_added: usize,
}

/// Why a file was not imported, in words for the listener.
#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    #[error("That file is not a Stash library file")]
    NotStash,
    #[error("That file comes from a newer Stash than this one")]
    Newer,
    #[error("That file is too big to be a Stash library file")]
    TooBig,
    #[error("{0}")]
    Unreadable(String),
    #[error(transparent)]
    Library(#[from] crate::Error),
}

impl From<rusqlite::Error> for ImportError {
    fn from(e: rusqlite::Error) -> Self {
        ImportError::Library(e.into())
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Reads whatever kind of Stash library `bytes` is: the shared library file, the Android app's backup archive, or
/// the app's database itself.
pub fn read_bytes(bytes: &[u8]) -> Result<Incoming, ImportError> {
    if bytes.starts_with(android::SQLITE_MAGIC) {
        android::read_database_bytes(bytes, now_ms())
    } else if bytes.starts_with(b"PK") {
        android::read_backup(std::io::Cursor::new(bytes), now_ms())
    } else {
        web_library::read(bytes, now_ms())
    }
}

/// Reads the Stash library in the file at `path`, whatever kind it is. A database is read with the files beside it
/// that hold its newest writes.
pub fn read_file(path: &std::path::Path) -> Result<Incoming, ImportError> {
    use std::io::Read;
    let unreadable =
        |e: std::io::Error| ImportError::Unreadable(format!("That file could not be read ({e})"));
    let mut file = std::fs::File::open(path).map_err(unreadable)?;
    let mut head = [0u8; 16];
    let got = file.read(&mut head).map_err(unreadable)?;
    if head[..got].starts_with(android::SQLITE_MAGIC) {
        android::read_database(path, now_ms())
    } else if head[..got].starts_with(b"PK") {
        android::read_backup(std::fs::File::open(path).map_err(unreadable)?, now_ms())
    } else {
        web_library::read(&std::fs::read(path).map_err(unreadable)?, now_ms())
    }
}

/// The library's row that is the song known by `words` (its [`words_key`]) and `isrc`, when it has one: by the ISRC, else
/// by the words (one song, unless both have an ISRC and they differ). A file here before one gone missing, and a file
/// before a description.
pub(crate) fn same_song(
    conn: &rusqlite::Connection,
    words: &str,
    isrc: Option<&str>,
) -> crate::Result<Option<i64>> {
    if let Some(isrc) = isrc {
        let found = conn
            .prepare_cached(
                "SELECT id FROM tracks WHERE isrc = ?1
                 ORDER BY (origin = 'file' AND missing_since IS NULL) DESC, origin = 'file' DESC, id LIMIT 1",
            )?
            .query_row([isrc], |r| r.get(0))
            .optional()?;
        if found.is_some() {
            return Ok(found);
        }
    }
    let mut same_words = conn.prepare_cached(
        "SELECT id, isrc FROM tracks WHERE words_key = ?1
         ORDER BY (origin = 'file' AND missing_since IS NULL) DESC, origin = 'file' DESC, id",
    )?;
    let mut rows = same_words.query([words])?;
    while let Some(row) = rows.next()? {
        let theirs: Option<String> = row.get(1)?;
        if isrcs_agree(theirs.as_deref(), isrc) {
            return Ok(Some(row.get(0)?));
        }
    }
    Ok(None)
}

/// [`Library::adopt_songs`] inside a transaction the caller holds (and commits).
pub(crate) fn adopt_in(tx: &rusqlite::Transaction<'_>, songs: &[Song]) -> crate::Result<Vec<i64>> {
    let now_s = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let mut merger = Merger {
        tx,
        writer: Writer::new(tx)?,
        met: HashMap::new(),
        new_rows: HashSet::new(),
        played: HashSet::new(),
        found: same_playlist::Found::default(),
        all: &[],
        phone_s: false,
        now_s,
        summary: Summary::default(),
    };
    songs.iter().map(|song| merger.track(song)).collect()
}

/// Where `settings` has the songs that the last cable brought into a playlist: under this and the playlist's own id. Kept on this computer
/// only, and for the next cable, which tells by them the songs the listener put in ([`Merger::last_brought`]).
const BROUGHT: &str = "cable.songs:";

/// Songs as [`BROUGHT`] has them: title, artist and ISRC. By these a song is known in another row, too, when a file has taken its place.
type Brought = BTreeSet<(String, String, Option<String>)>;

/// These songs, to look one up in.
fn index_of(songs: impl Iterator<Item = SongWords>) -> SongIndex<()> {
    let mut index = SongIndex::new();
    songs.for_each(|song| index.add(&song, ()));
    index
}

fn words_of(song: &Song) -> SongWords {
    SongWords { title: song.title.clone(), artist: song.artist.clone(), isrc: song.isrc.clone(), key: None }
}

struct Merger<'t> {
    tx: &'t rusqlite::Transaction<'t>,
    writer: Writer<'t>,
    /// Songs met in this import, by ISRC or by words, to their rows.
    met: HashMap<String, i64>,
    /// Rows this import added.
    new_rows: HashSet<i64>,
    /// Rows whose plays changed.
    played: HashSet<i64>,
    /// The playlists here that the file's are.
    found: same_playlist::Found,
    /// All of the file's playlists with all their songs, of which only some may come in.
    all: &'t [Playlist],
    /// The phone's app wrote it, so its playlists are as the phone has them. In one that the web player or a computer wrote, the
    /// listener may have changed them since.
    phone_s: bool,
    now_s: i64,
    summary: Summary,
}

impl Merger<'_> {
    /// The library's row for `song`: the one it has, with what the import adds to it, or a new one.
    fn track(&mut self, song: &Song) -> crate::Result<i64> {
        let words = words_key(&song.title, &song.artist);
        let met_as = match &song.isrc {
            Some(isrc) => format!("isrc:{isrc}"),
            None => words.clone(),
        };
        if let Some(id) = self.met.get(&met_as) {
            return Ok(*id);
        }
        let found = same_song(self.tx, &words, song.isrc.as_deref())?;
        let id = match found {
            Some(id) => {
                // It gains what it lacked; nothing it has is changed.
                self.tx
                    .prepare_cached(
                        "UPDATE tracks SET isrc = COALESCE(isrc, ?2),
                                           duration_ms = CASE WHEN duration_ms = 0 THEN ?3 ELSE duration_ms END,
                                           explicit = COALESCE(explicit, ?4),
                                           art_url = COALESCE(art_url, ?5)
                         WHERE id = ?1",
                    )?
                    .execute(params![
                        id,
                        song.isrc,
                        song.duration_ms.unwrap_or(0) as i64,
                        song.explicit,
                        song.art_url
                    ])?;
                if !self.new_rows.contains(&id) {
                    self.summary.songs_already += 1;
                }
                id
            }
            None => {
                let id = self.writer.insert(&NewTrack {
                    title: song.title.clone(),
                    artist: song.artist.clone(),
                    album_artist: None,
                    album: song.album.clone(),
                    year: None,
                    disc_no: 1,
                    track_no: 0,
                    duration_ms: song.duration_ms.unwrap_or(0),
                    isrc: song.isrc.clone(),
                    origin: Origin::Described,
                    addon_id: None,
                    locator: String::new(),
                    codec: None,
                    sample_rate: None,
                    bit_depth: None,
                    added_at: song.added_at_ms.map(|ms| ms / 1000).unwrap_or(self.now_s),
                    file_size: None,
                    file_mtime: None,
                })?;
                self.tx
                    .prepare_cached("UPDATE tracks SET explicit = ?2, art_url = ?3 WHERE id = ?1")?
                    .execute(params![id, song.explicit, song.art_url])?;
                self.new_rows.insert(id);
                self.summary.songs_added += 1;
                id
            }
        };
        for (source, theirs) in &song.refs {
            self.tx
                .prepare_cached(
                    "INSERT OR IGNORE INTO track_refs(track_id, source, ref) VALUES (?1, ?2, ?3)",
                )?
                .execute(params![id, source, theirs])?;
        }
        self.met.insert(met_as, id);
        Ok(id)
    }

    /// A like: a song not liked here is liked at the file's time with the file's origins (unknown when it does not say);
    /// one liked here already keeps its time and gains the origins the file names, its own unknown ones counting as
    /// made in Stash then (sync-v1 §7.1 rule 8: no heart is lost).
    fn like(&mut self, song: &Song, liked_at_ms: i64, liked_on: Option<Origins>) -> crate::Result<()> {
        let id = self.track(song)?;
        let changed = self
            .tx
            .prepare_cached(
                "UPDATE tracks SET liked_at_ms = ?2, liked_on = ?3 WHERE id = ?1 AND liked_at_ms IS NULL",
            )?
            .execute(params![id, liked_at_ms, liked_on.map(Origins::bits)])?;
        if changed > 0 {
            self.summary.likes_added += 1;
        } else {
            if let Some(o) = liked_on {
                let held: Option<i64> = self
                    .tx
                    .prepare_cached("SELECT liked_on FROM tracks WHERE id = ?1")?
                    .query_row([id], |r| r.get(0))?;
                let held = held.map(Origins::from_bits);
                let now = counts_as(held).with(o);
                if Some(now) != held {
                    self.tx
                        .prepare_cached("UPDATE tracks SET liked_on = ?2 WHERE id = ?1 AND liked_at_ms IS NOT NULL")?
                        .execute(params![id, now.bits()])?;
                }
            }
            self.summary.likes_already += 1;
        }
        Ok(())
    }

    /// Whether playlist `id` is a smart one, and whether it is a shared mix someone else owns.
    fn smart_or_followed(&self, id: i64) -> crate::Result<(bool, bool)> {
        let mut of = self.tx.prepare_cached("SELECT rules IS NOT NULL, follow_id IS NOT NULL FROM playlists WHERE id = ?1")?;
        Ok(of.query_row([id], |r| Ok((r.get(0)?, r.get(1)?)))?)
    }

    /// Whether a playlist here follows the shared mix `follow_id`.
    fn follows(&self, follow_id: &str) -> crate::Result<bool> {
        Ok(self.tx.prepare_cached("SELECT 1 FROM playlists WHERE follow_id = ?1")?.exists([follow_id])?)
    }

    /// Playlist `id` is `theirs` of a phone's: when the phone says it was made finds it from now on, however it has changed. Not when
    /// it was made before that (the phone got it from the account), nor when it has another phone's id or time, by which that phone
    /// finds it. It goes by the phone's own id for it when all it had was a phone's number, or when the phone keeps the list
    /// (`kept`), as that id says so; one made here keeps its id, which this computer's files have.
    fn is_theirs(&self, id: i64, theirs: &Playlist, kept: bool) -> crate::Result<()> {
        let to = theirs.external_id.as_str();
        let number = |id: &str| same_playlist::number(id).is_some();
        let its_own = kept || to.starts_with("custom_");
        if !self.phone_s && !its_own && !number(to) {
            return Ok(());
        }
        let (has, made): (Option<String>, Option<i64>) = self
            .tx
            .prepare_cached("SELECT external_id, created_at_ms FROM playlists WHERE id = ?1")?
            .query_row([id], |r| Ok((r.get(0)?, r.get(1)?)))?;
        if has.as_deref().zip(made).is_none_or(|(has, made)| same_playlist::made_with_its_id(has, made)) {
            self.tx
                .prepare_cached("UPDATE playlists SET created_at_ms = COALESCE(MIN(created_at_ms, ?2), ?2, created_at_ms) WHERE id = ?1")?
                .execute(params![id, theirs.created_at_ms])?;
        }
        if !its_own || number(to) || to.starts_with("custom_sync_") || !(kept || has.as_deref().is_none_or(number)) {
            return Ok(());
        }
        if has.as_deref() != Some(to) {
            self.let_go_of(to)?;
            // A list that was here before a cable brought it stays known as one ([`Library::was_here_whole`]).
            self.tx
                .prepare_cached("UPDATE playlists SET external_id = ?2, source_checked_ms = IFNULL(source_checked_ms, 0) WHERE id = ?1")?
                .execute(params![id, to])?;
        }
        Ok(())
    }

    /// The playlist that goes by `external_id`, if any, is another one than the file means: it gets an id made here instead.
    fn let_go_of(&self, external_id: &str) -> crate::Result<()> {
        self.tx
            .prepare_cached("UPDATE playlists SET external_id = 'desk-' || ?2 || '-' || id WHERE external_id = ?1")?
            .execute(params![external_id, now_ms()])?;
        Ok(())
    }

    /// The songs of playlist `id`, in order: each one's row, and what it is.
    fn songs_in(&self, id: i64) -> crate::Result<Vec<(i64, SongWords)>> {
        let mut songs = self.tx.prepare_cached(
            "SELECT t.id, t.title, a.name, t.isrc FROM playlist_items i JOIN tracks t ON t.id = i.track_id JOIN artists a ON a.id = t.artist_id
             WHERE i.playlist_id = ?1 ORDER BY i.position",
        )?;
        let songs = songs.query_map([id], |r| Ok((r.get(0)?, SongWords { title: r.get(1)?, artist: r.get(2)?, isrc: r.get(3)?, key: None })))?;
        Ok(songs.collect::<rusqlite::Result<_>>()?)
    }

    /// The ids that song `track` has at the services.
    fn refs_of(&self, track: i64) -> crate::Result<Vec<(String, String)>> {
        let mut refs = self.tx.prepare_cached("SELECT source, ref FROM track_refs WHERE track_id = ?1")?;
        let refs = refs.query_map([track], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(refs.collect::<rusqlite::Result<_>>()?)
    }

    /// The songs that the last cable brought into playlist `id`, the phone's list `theirs`: any other is one the listener put in, and
    /// stays. None when every song is the phone's, to be replaced: the list changes by itself, or a cable made it here before that was
    /// kept, or nobody has changed it since the phone had it so (it is as the phone's file brought it, or was last changed when the
    /// phone's was). Of one that came in any other way nothing says whose its songs are, so all are taken for the listener's.
    fn last_brought(&self, id: i64, theirs: &Playlist) -> crate::Result<Option<Brought>> {
        if same_playlist::changes_by_itself(&theirs.external_id) {
            return Ok(None);
        }
        let kept: Option<String> = self
            .tx
            .prepare_cached("SELECT value FROM settings WHERE key = ?2 || (SELECT external_id FROM playlists WHERE id = ?1)")?
            .query_row(params![id, BROUGHT], |r| r.get(0))
            .optional()?;
        if let Some(kept) = kept.and_then(|kept| serde_json::from_str(&kept).ok()) {
            return Ok(Some(kept));
        }
        let as_the_phone_had_it: bool = self
            .tx
            .prepare_cached("SELECT IFNULL(updated_at_ms IN (NULLIF(source_checked_ms, 0), ?2), 0) FROM playlists WHERE id = ?1")?
            .query_row(params![id, theirs.updated_at_ms], |r| r.get(0))?;
        Ok((!as_the_phone_had_it && was_here_whole(self.tx, id, &theirs.external_id)?).then(Brought::new))
    }

    /// Keeps what the cable has just brought into playlist `id`, the phone's `list`, for [`Self::last_brought`]: every song the list has
    /// there, downloaded or not, and those here as they are called here, which a file's tags may say otherwise.
    fn keep_brought(&self, id: i64, list: &Playlist) -> crate::Result<()> {
        let songs = list.items.iter().map(words_of).chain(self.songs_in(id)?.into_iter().map(|(_, song)| song));
        let songs: Brought = songs.map(|song| (song.title, song.artist, song.isrc)).collect();
        self.tx
            .prepare_cached(
                "INSERT INTO settings(key, value) SELECT ?2 || external_id, ?3 FROM playlists WHERE id = ?1 AND external_id IS NOT NULL
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            )?
            .execute(params![id, BROUGHT, serde_json::json!(songs).to_string()])?;
        Ok(())
    }

    /// `mirror`: one that is here already takes the file's songs in place of its own (see [`Library::import_mirroring`]).
    fn playlist(&mut self, playlist: &Playlist, mirror: bool) -> crate::Result<()> {
        if self.found.copies.contains(&playlist.external_id) {
            return Ok(());
        }
        let here = self.found.here.get(&playlist.external_id).copied();
        if let Some(id) = here {
            self.is_theirs(id, playlist, mirror || phone_list(&playlist.external_id))?;
        } else if let Some(mix) = &playlist.follow_id
            && self.follows(mix)?
        {
            // A shared mix that the file has twice is followed once.
            return Ok(());
        }
        let add_item =
            "INSERT INTO playlist_items(playlist_id, position, track_id) VALUES (?1, ?2, ?3)";
        let (smart, followed) = here.map(|id| self.smart_or_followed(id)).transpose()?.unwrap_or_default();
        let whole = self.all.iter().find(|p| p.external_id == playlist.external_id).unwrap_or(playlist);
        match here {
            // A new one is added whole, in its order.
            None => {
                // A phone's number that another playlist here has (another phone's) stays with that one: this one goes by its
                // number and when it was made. Any other id is this playlist's.
                if same_playlist::number(&playlist.external_id).is_none() {
                    self.let_go_of(&playlist.external_id)?;
                }
                let mut taken = self.tx.prepare_cached("SELECT 1 FROM playlists WHERE external_id = ?1")?;
                let external_id = if !taken.exists([&playlist.external_id])? {
                    playlist.external_id.clone()
                } else if let Some(id) = same_playlist::number_and_time(playlist)
                    && !taken.exists([&id])?
                {
                    id
                } else {
                    let next: i64 =
                        self.tx.query_row("SELECT IFNULL(MAX(id), 0) + 1 FROM playlists", [], |r| r.get(0))?;
                    format!("desk-{}-{next}", now_ms())
                };
                // `source_checked_ms`, for a playlist: what brought it. The phone's file: when it was last changed there, which
                // `updated_at_ms` says too until it is changed here. Another app's file: 0, as it may be changed there since the phone
                // had it so. The cable, for a list the phone keeps: nothing.
                let brought = match (mirror, self.phone_s) {
                    (true, _) => None,
                    (_, true) => Some(playlist.updated_at_ms.unwrap_or(0)),
                    _ => Some(0),
                };
                self.tx
                    .prepare_cached(
                        "INSERT INTO playlists(external_id, name, created_at_ms, updated_at_ms, source_checked_ms, follow_id,
                                               follow_version, follow_shared_by, rules, position)
                         VALUES (?1, ?2, ?3, ?4, ?9, ?5, ?6, ?7, ?8, (SELECT IFNULL(MAX(position), 0) + 1 FROM playlists))",
                    )?
                    .execute(params![
                        external_id,
                        playlist.name,
                        playlist.created_at_ms,
                        playlist.updated_at_ms,
                        playlist.follow_id,
                        playlist.follow_version,
                        playlist.follow_shared_by,
                        playlist.rules.as_ref().map(crate::smart::Rules::to_json),
                        brought
                    ])?;
                let id = self.tx.last_insert_rowid();
                for (position, song) in playlist.items.iter().enumerate() {
                    let track = self.track(song)?;
                    // A smart playlist's songs come into the library for its rules to find, not into the playlist.
                    if playlist.rules.is_none() {
                        self.tx.prepare_cached(add_item)?.execute(params![
                            id,
                            position as i64,
                            track
                        ])?;
                    }
                }
                if mirror {
                    self.keep_brought(id, whole)?;
                }
                self.summary.playlists_added += 1;
            }
            // A shared mix someone else owns that is here already is left as it is, also when the phone has it as a playlist of its own
            // (its owner stopped sharing it, which this computer finds out by itself).
            Some(_) if playlist.follow_id.is_some() || followed => {}
            // So is a smart playlist, here or in the file: this one's rules stay, and the songs come into the library
            // for them to find.
            Some(_) if playlist.rules.is_some() || smart => {
                for song in &playlist.items {
                    self.track(song)?;
                }
            }
            // One mirrored is what the file says it is now: its songs, in their order, and its name. After them come those that the
            // listener put in here, in the order they have here.
            Some(id) if mirror => {
                let (here, last) = (self.songs_in(id)?, self.last_brought(id, playlist)?);
                let had: HashSet<i64> = here.iter().map(|(track, _)| *track).collect();
                // The phone's songs that weren't in the library, by their ids at the services.
                let mut new: HashSet<(String, String)> = HashSet::new();
                self.tx
                    .prepare_cached("DELETE FROM playlist_items WHERE playlist_id = ?1")?
                    .execute([id])?;
                for (position, song) in playlist.items.iter().enumerate() {
                    let track = self.track(song)?;
                    if self.new_rows.contains(&track) {
                        new.extend(song.refs.iter().cloned());
                    }
                    self.tx
                        .prepare_cached(add_item)?
                        .execute(params![id, position as i64, track])?;
                    if !had.contains(&track) {
                        self.summary.playlist_songs_added += 1;
                    }
                }
                self.keep_brought(id, whole)?;
                let mut changed_at = playlist.updated_at_ms;
                if let Some(last) = last {
                    // The whole list's: a song that isn't downloaded, and so doesn't come in, is still the phone's.
                    let last = last.into_iter().map(|(title, artist, isrc)| SongWords { title, artist, isrc, key: None });
                    let phone_s = index_of(whole.items.iter().map(words_of).chain(last));
                    let mut position = playlist.items.len() as i64;
                    for (track, _) in here.iter().filter(|(_, song)| !phone_s.has(song)) {
                        // One with the id of a song that wasn't in the library is that song, under a title the listener corrected.
                        if !new.is_empty() && self.refs_of(*track)?.iter().any(|id| new.contains(id)) {
                            continue;
                        }
                        self.tx.prepare_cached(add_item)?.execute(params![id, position, track])?;
                        position += 1;
                        // It was last changed when the listener put the song in, and says so in this library's file: on another
                        // computer, one last changed when the phone's was is the phone's (`last_brought`).
                        changed_at = None;
                    }
                }
                self.tx
                    .prepare_cached(
                        "UPDATE playlists SET name = ?2, updated_at_ms = COALESCE(?3, updated_at_ms) WHERE id = ?1",
                    )?
                    .execute(params![id, playlist.name, changed_at])?;
                self.summary.playlists_merged += 1;
            }
            // One that is here gains the songs it does not have, at the end.
            Some(id) => {
                let mut has: HashSet<i64> = self
                    .tx
                    .prepare_cached("SELECT track_id FROM playlist_items WHERE playlist_id = ?1")?
                    .query_map([id], |r| r.get(0))?
                    .collect::<rusqlite::Result<_>>()?;
                let mut next: i64 = self.tx.query_row(
                    "SELECT IFNULL(MAX(position), -1) + 1 FROM playlist_items WHERE playlist_id = ?1",
                    [id],
                    |r| r.get(0),
                )?;
                let had = next;
                for song in &playlist.items {
                    let track = self.track(song)?;
                    if has.insert(track) {
                        self.tx
                            .prepare_cached(add_item)?
                            .execute(params![id, next, track])?;
                        next += 1;
                        self.summary.playlist_songs_added += 1;
                    }
                }
                // Songs that another app's file has beyond those here are the listener's: put in there, as if here.
                if next > had && !self.phone_s {
                    self.tx
                        .prepare_cached("UPDATE playlists SET updated_at_ms = ?2 WHERE id = ?1")?
                        .execute(params![id, now_ms()])?;
                }
                self.summary.playlists_merged += 1;
            }
        }
        Ok(())
    }

    fn play(&mut self, song: &Song, played_at_ms: i64) -> crate::Result<()> {
        // One this computer kept as heard (the song was not in its library) that the phone got through the account.
        let words = words_key(&song.title, &song.artist);
        if heard_then(self.tx, played_at_ms)?.iter().any(|(_, heard)| *heard == words) {
            self.summary.plays_already += 1;
            return Ok(());
        }
        let id = self.track(song)?;
        let added = self
            .tx
            .prepare_cached("INSERT OR IGNORE INTO plays(track_id, played_at_ms) VALUES (?1, ?2)")?
            .execute(params![id, played_at_ms])?;
        if added > 0 {
            self.summary.plays_added += 1;
            self.played.insert(id);
        } else {
            self.summary.plays_already += 1;
        }
        Ok(())
    }
}

/// The plays kept as heard that started at `at_ms`: each one's source and that source's id for the song, and the song's words.
#[allow(clippy::type_complexity)]
fn heard_then(conn: &rusqlite::Connection, at_ms: i64) -> crate::Result<Vec<((String, String), String)>> {
    let mut stmt = conn.prepare_cached("SELECT source, ref, title, artist FROM heard WHERE played_at_ms = ?1")?;
    let rows = stmt.query_map([at_ms], |r| {
        Ok(((r.get(0)?, r.get(1)?), words_key(&r.get::<_, String>(2)?, &r.get::<_, String>(3)?)))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Drops the plays kept as heard that `plays` has too (same words and start): earlier imports brought them back from the phone,
/// and each counted twice.
fn drop_heard_twice(conn: &rusqlite::Connection) -> crate::Result<()> {
    let twice: Vec<(i64, String, String)> = conn
        .prepare(
            "SELECT p.played_at_ms, t.title, a.name FROM plays p JOIN tracks t ON t.id = p.track_id JOIN artists a ON a.id = t.artist_id
             WHERE EXISTS (SELECT 1 FROM heard h WHERE h.played_at_ms = p.played_at_ms)",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut drop = conn.prepare("DELETE FROM heard WHERE source = ?1 AND ref = ?2 AND played_at_ms = ?3")?;
    for (at_ms, title, artist) in twice {
        let words = words_key(&title, &artist);
        for ((source, theirs), heard) in heard_then(conn, at_ms)? {
            if heard == words {
                drop.execute(params![source, theirs, at_ms])?;
            }
        }
    }
    Ok(())
}

/// [`Library::was_here_whole`].
fn was_here_whole(conn: &rusqlite::Connection, id: i64, theirs: &str) -> crate::Result<bool> {
    let sql = "SELECT external_id, source_checked_ms IS NOT NULL FROM playlists WHERE id = ?1";
    let (has, stamped): (Option<String>, bool) = conn.prepare_cached(sql)?.query_row([id], |r| Ok((r.get(0)?, r.get(1)?)))?;
    // One that a cable made has the phone's id for it, or the number with when it was made where another here has that number.
    let number = same_playlist::number;
    let by_cable = has.is_some_and(|has| has == theirs || (number(&has).is_some() && number(&has) == number(theirs)));
    Ok(stamped || !by_cable)
}

impl Library {
    /// For each of `songs`, whether the library has it as a file already: the row [`Self::adopt_songs`] would find
    /// for it (by ISRC, then by its words), when that row is a file or saved as one. Changes nothing.
    pub fn songs_here(&self, songs: &[Song]) -> crate::Result<Vec<bool>> {
        songs
            .iter()
            .map(|song| {
                let words = words_key(&song.title, &song.artist);
                match same_song(&self.conn, &words, song.isrc.as_deref())? {
                    Some(id) => Ok(!self.wants_file(id)?),
                    None => Ok(false),
                }
            })
            .collect()
    }

    /// The library's rows for `songs`, in their order: for each the row the library has for that song, or a new one
    /// known by its description. Another connection writing (a scan's) is waited for, as it reads before it writes.
    pub fn adopt_songs(&mut self, songs: &[Song]) -> crate::Result<Vec<i64>> {
        // Writing from the start: one that only read first could not wait its turn to write (SQLite says busy at
        // once), so a scan writing meanwhile would fail it.
        let tx = self
            .conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let ids = adopt_in(&tx, songs)?;
        tx.commit()?;
        Ok(ids)
    }

    /// The library's playlists that a file's (`playlists`, all of them) are, by the file's ids: those an import adds to, where it
    /// makes the others. `kept_there`: those of the file's that a service or the phone keeps ([`Self::import_mirroring`]).
    /// Changes nothing.
    pub fn playlists_here(
        &self,
        playlists: &[Playlist],
        kept_there: &HashSet<String>,
    ) -> crate::Result<HashMap<String, i64>> {
        Ok(same_playlist::playlists(&self.conn, playlists, kept_there)?.here)
    }

    /// Whether playlist `id`, which is the list a phone calls `theirs` by cable, was here before a cable brought it: a file did, or the
    /// account. It came with every song, downloaded or not.
    pub fn was_here_whole(&self, id: i64, theirs: &str) -> crate::Result<bool> {
        was_here_whole(&self.conn, id, theirs)
    }

    /// Merges `incoming` into the library, all of it or (on an error) none of it.
    pub fn import(&mut self, incoming: &Incoming) -> crate::Result<Summary> {
        self.import_mirroring(incoming, &HashSet::new(), &incoming.playlists)
    }

    /// Merges `incoming` as [`Self::import`] does, but for the playlists `mirrored` names (by their `external_id`):
    /// one that is here already is made what the file says it is now, its songs in their order and its name, in place
    /// of gaining what it lacks. For a list a streaming service keeps (a Daily Mix changes its songs), which the file
    /// has as it is now. A shared mix someone else owns and a smart playlist are left as the import leaves them. All of
    /// it or none of it.
    ///
    /// The songs the listener put into such a list stay, after the file's: those here that are neither in the list now nor were in it when
    /// the last cable to this computer brought it. In one that changes by itself (a Daily Mix) none do. When two computers take turns with
    /// the cable, or a file or the account's older version comes between, a song that the service dropped can stay with them, and one that
    /// the listener put back after another computer's cable took it out goes once more.
    ///
    /// `all`: every playlist of the file with every song, of which `incoming` may have only some. Which ones here they are is
    /// told from these: one left out is still the one it is, and one with fewer songs coming in is still the same playlist. So is which of
    /// their songs are the listener's.
    pub fn import_mirroring(
        &mut self,
        incoming: &Incoming,
        mirrored: &HashSet<String>,
        all: &[Playlist],
    ) -> crate::Result<Summary> {
        let now_s = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        // Writing from the start, as in [`Self::adopt_songs`].
        let tx = self.conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        // What a cable brought into a playlist that has been deleted says nothing of one that comes in its place.
        tx.execute(
            "DELETE FROM settings WHERE substr(key, 1, length(?1)) = ?1
             AND NOT EXISTS (SELECT 1 FROM playlists WHERE external_id = substr(key, length(?1) + 1))",
            [BROUGHT],
        )?;
        let summary = {
            let mut merger = Merger {
                tx: &tx,
                writer: Writer::new(&tx)?,
                met: HashMap::new(),
                new_rows: HashSet::new(),
                played: HashSet::new(),
                found: same_playlist::playlists(&tx, all, mirrored)?,
                all,
                phone_s: incoming.source == "android-library"
                    || incoming.generator.as_deref().is_some_and(|who| who.starts_with("Stash for Android")),
                now_s,
                summary: Summary::default(),
            };
            for (song, liked_at_ms, liked_on) in &incoming.likes {
                merger.like(song, *liked_at_ms, *liked_on)?;
            }
            for playlist in &incoming.playlists {
                merger.playlist(playlist, mirrored.contains(&playlist.external_id))?;
            }
            let lists = incoming.playlists.iter().map(|p| &p.external_id).filter(|id| phone_list(id));
            are_copies(&tx, lists.filter_map(|id| merger.found.here.get(id).copied()))?;
            for (song, played_at_ms) in &incoming.plays {
                merger.play(song, *played_at_ms)?;
            }
            for song in &incoming.songs {
                merger.track(song)?;
            }
            // Songs the listener chose not to play there are not played here either.
            let mut block = tx.prepare(
                "INSERT INTO blocked(kind, key, title, artist, at_ms) VALUES ('song', ?1, ?2, ?3, ?4)
                 ON CONFLICT(kind, key) DO NOTHING",
            )?;
            for (title, artist, at_ms) in &incoming.blocked {
                if let Some(key) = crate::blocks::BlockKind::Song.key(title, artist) {
                    merger.summary.blocks_added +=
                        block.execute(rusqlite::params![key, title, artist, at_ms])?;
                }
            }
            // A song's count of plays is the plays the library holds for it.
            let mut recount = tx.prepare(
                "UPDATE tracks SET play_count = (SELECT COUNT(*) FROM plays WHERE track_id = ?1),
                                   last_played_at = (SELECT MAX(played_at_ms) / 1000 FROM plays WHERE track_id = ?1)
                 WHERE id = ?1",
            )?;
            for id in &merger.played {
                recount.execute([id])?;
            }
            // A play the account had brought from the phone is the library's own now: counted once, as when the file came first.
            if !incoming.plays.is_empty() {
                drop_own_mirrored_plays(&tx)?;
                drop_heard_twice(&tx)?;
            }
            merger.summary
        };
        tx.commit()?;
        Ok(summary)
    }
}
