//! Opening the library database and bringing its schema up to date.

use rusqlite::Connection;

use crate::{Error, Result};

/// The schema this build writes. A database with a higher number was written by a newer build and is refused:
/// a library is never opened by code that does not know its shape.
pub const SCHEMA_VERSION: i64 = 32;

/// How many safety copies (`<name>.before-v*.db`) are kept beside a library: the newest ones. Each migration of an existing
/// library makes one, since a library at a newer version is refused by a build that doesn't know it.
const COPIES_KEPT: usize = 2;

/// Settings for a library on a desktop disk: WAL so readers (the UI, a remote) never wait for a writer (a scan, an
/// import), `synchronous = NORMAL` (safe with WAL: a power cut can lose the last transaction, never corrupt the file).
/// A scan writes through a connection of its own; a writer that finds the other one writing waits its turn.
const PRAGMAS: &str = "
    PRAGMA journal_mode = WAL;
    PRAGMA synchronous = NORMAL;
    PRAGMA foreign_keys = ON;
    PRAGMA temp_store = MEMORY;
    PRAGMA cache_size = -65536;
    PRAGMA mmap_size = 268435456;
    PRAGMA busy_timeout = 5000;
";

const V1: &str = "
    CREATE TABLE artists(
        id        INTEGER PRIMARY KEY,
        name      TEXT NOT NULL,
        sort_key  TEXT NOT NULL
    );
    CREATE UNIQUE INDEX artists_name ON artists(name);
    CREATE INDEX artists_sort ON artists(sort_key, id);

    CREATE TABLE albums(
        id        INTEGER PRIMARY KEY,
        title     TEXT NOT NULL,
        artist_id INTEGER NOT NULL REFERENCES artists(id),
        year      INTEGER,
        sort_key  TEXT NOT NULL
    );
    CREATE INDEX albums_artist ON albums(artist_id);
    CREATE INDEX albums_sort ON albums(sort_key, id);

    -- One row per song the listener has, wherever it plays from. `origin` says where: a file on this computer, or a
    -- track an add-on serves. `locator` is the path, or the add-on's own id for the track.
    CREATE TABLE tracks(
        id             INTEGER PRIMARY KEY,
        title          TEXT NOT NULL,
        artist_id      INTEGER NOT NULL REFERENCES artists(id),
        album_id       INTEGER REFERENCES albums(id),
        disc_no        INTEGER NOT NULL DEFAULT 1,
        track_no       INTEGER NOT NULL DEFAULT 0,
        duration_ms    INTEGER NOT NULL DEFAULT 0,
        isrc           TEXT,
        origin         TEXT NOT NULL CHECK (origin IN ('file', 'addon')),
        addon_id       TEXT,
        locator        TEXT NOT NULL,
        codec          TEXT,
        sample_rate    INTEGER,
        bit_depth      INTEGER,
        added_at       INTEGER NOT NULL,
        play_count     INTEGER NOT NULL DEFAULT 0,
        last_played_at INTEGER,
        sort_key       TEXT NOT NULL
    );
    CREATE INDEX tracks_album ON tracks(album_id, disc_no, track_no);
    CREATE INDEX tracks_artist ON tracks(artist_id);
    CREATE INDEX tracks_sort ON tracks(sort_key, id);
    CREATE INDEX tracks_added ON tracks(added_at DESC, id);

    -- Full-text search over what a listener types: title, artist, album. rowid = tracks.id. The prefix indexes make
    -- search-as-you-type cheap from the second letter on.
    CREATE VIRTUAL TABLE tracks_fts USING fts5(
        title, artist, album,
        tokenize = 'unicode61 remove_diacritics 2',
        prefix = '2 3 4'
    );
";

/// Version 2: what a folder scan needs. A file's size and time tell a scan whether to read its tags again; a file
/// that is not found is marked missing, never deleted; and one file (or one add-on's track) is one row.
const V2: &str = "
    ALTER TABLE tracks ADD COLUMN file_size INTEGER;
    ALTER TABLE tracks ADD COLUMN file_mtime INTEGER;
    ALTER TABLE tracks ADD COLUMN missing_since INTEGER;
    CREATE UNIQUE INDEX tracks_locator ON tracks(origin, IFNULL(addon_id, ''), locator);
";

/// Version 3: the add-ons the listener added. `link` is the address of the add-on's manifest (it can carry the
/// listener's own key, so it is never shown whole); `manifest` is the manifest as last read, so the add-on is there
/// when the computer is offline; `position` is the listener's order: the first add-on is asked first.
const V3: &str = "
    CREATE TABLE addons(
        id        TEXT PRIMARY KEY,
        link      TEXT NOT NULL,
        manifest  TEXT NOT NULL,
        position  INTEGER NOT NULL,
        enabled   INTEGER NOT NULL DEFAULT 1,
        added_at  INTEGER NOT NULL
    );
";

/// Version 4: a library that holds more than files. A song can be here by its description alone (`origin` =
/// 'described': brought in from the phone or the web player, played through add-ons), so `tracks` is made again with
/// that third origin; the rule that one file is one row no longer covers described songs, which have no locator.
/// `words_key` is the song's identity by its words ([`crate::identity`]). `track_refs` holds what other sources call
/// a song. Likes, playlists and plays are the listener's own, with their times in milliseconds as the other Stash
/// apps keep them.
const V4: &str = "
    CREATE TABLE tracks_v4(
        id             INTEGER PRIMARY KEY,
        title          TEXT NOT NULL,
        artist_id      INTEGER NOT NULL REFERENCES artists(id),
        album_id       INTEGER REFERENCES albums(id),
        disc_no        INTEGER NOT NULL DEFAULT 1,
        track_no       INTEGER NOT NULL DEFAULT 0,
        duration_ms    INTEGER NOT NULL DEFAULT 0,
        isrc           TEXT,
        origin         TEXT NOT NULL CHECK (origin IN ('file', 'addon', 'described')),
        addon_id       TEXT,
        locator        TEXT NOT NULL,
        codec          TEXT,
        sample_rate    INTEGER,
        bit_depth      INTEGER,
        added_at       INTEGER NOT NULL,
        play_count     INTEGER NOT NULL DEFAULT 0,
        last_played_at INTEGER,
        sort_key       TEXT NOT NULL,
        file_size      INTEGER,
        file_mtime     INTEGER,
        missing_since  INTEGER,
        words_key      TEXT NOT NULL DEFAULT '',
        explicit       INTEGER,
        art_url        TEXT,
        liked_at_ms    INTEGER
    );
    INSERT INTO tracks_v4(id, title, artist_id, album_id, disc_no, track_no, duration_ms, isrc, origin, addon_id, locator,
                          codec, sample_rate, bit_depth, added_at, play_count, last_played_at, sort_key,
                          file_size, file_mtime, missing_since)
        SELECT id, title, artist_id, album_id, disc_no, track_no, duration_ms, isrc, origin, addon_id, locator,
               codec, sample_rate, bit_depth, added_at, play_count, last_played_at, sort_key,
               file_size, file_mtime, missing_since
        FROM tracks;
    DROP TABLE tracks;
    ALTER TABLE tracks_v4 RENAME TO tracks;
    CREATE INDEX tracks_album ON tracks(album_id, disc_no, track_no);
    CREATE INDEX tracks_artist ON tracks(artist_id);
    CREATE INDEX tracks_sort ON tracks(sort_key, id);
    CREATE INDEX tracks_added ON tracks(added_at DESC, id);
    CREATE UNIQUE INDEX tracks_locator ON tracks(origin, IFNULL(addon_id, ''), locator) WHERE origin <> 'described';
    CREATE INDEX tracks_words ON tracks(words_key);
    CREATE INDEX tracks_isrc ON tracks(isrc) WHERE isrc IS NOT NULL;
    CREATE INDEX tracks_liked ON tracks(liked_at_ms DESC, id) WHERE liked_at_ms IS NOT NULL;

    CREATE TABLE track_refs(
        track_id  INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
        source    TEXT NOT NULL,
        ref       TEXT NOT NULL,
        PRIMARY KEY (track_id, source)
    ) WITHOUT ROWID;

    CREATE TABLE playlists(
        id             INTEGER PRIMARY KEY,
        external_id    TEXT UNIQUE,
        name           TEXT NOT NULL,
        created_at_ms  INTEGER,
        updated_at_ms  INTEGER,
        follow_id      TEXT,
        position       INTEGER NOT NULL
    );
    CREATE TABLE playlist_items(
        playlist_id  INTEGER NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
        position     INTEGER NOT NULL,
        track_id     INTEGER NOT NULL REFERENCES tracks(id),
        PRIMARY KEY (playlist_id, position)
    ) WITHOUT ROWID;
    CREATE INDEX playlist_items_track ON playlist_items(track_id);

    CREATE TABLE plays(
        track_id      INTEGER NOT NULL REFERENCES tracks(id),
        played_at_ms  INTEGER NOT NULL,
        PRIMARY KEY (track_id, played_at_ms)
    ) WITHOUT ROWID;
    CREATE INDEX plays_time ON plays(played_at_ms DESC);
";

/// Version 5: a shared mix someone else owns keeps its version and who shared it, so it can be written out again as
/// the follow it is.
const V5: &str = "
    ALTER TABLE playlists ADD COLUMN follow_version INTEGER;
    ALTER TABLE playlists ADD COLUMN follow_shared_by TEXT;
";

/// Version 6: what the listener set (the volume, whether Stash takes the sound card for itself), and the music
/// folders they added, so "scan again" knows where to look.
const V6: &str = "
    CREATE TABLE settings(
        key    TEXT PRIMARY KEY,
        value  TEXT NOT NULL
    ) WITHOUT ROWID;
    CREATE TABLE folders(
        path           TEXT PRIMARY KEY,
        added_at       INTEGER NOT NULL,
        last_scan_at   INTEGER
    ) WITHOUT ROWID;
";

/// Whether a file has a picture (inside it or beside it): unknown until its picture is first asked for.
const V7: &str = "
    ALTER TABLE tracks ADD COLUMN cover INTEGER;
";

/// Lyrics found on the network, by song (its ISRC, else its words): the lyrics as JSON, or NULL for "none there",
/// where they came from, and when (Unix seconds), so a song is asked for once and a miss is asked again later.
const V8: &str = "
    CREATE TABLE lyrics_cache(
        key    TEXT PRIMARY KEY,
        body   TEXT,
        via    TEXT,
        at     INTEGER NOT NULL
    ) WITHOUT ROWID;
";

/// Songs to save as files, and saved: queued, saving, saved (`path`, from `addon` at `tier`, `bytes` long) or
/// failed (`error` in words). Times in Unix milliseconds.
const V9: &str = "
    CREATE TABLE downloads(
        track_id   INTEGER PRIMARY KEY REFERENCES tracks(id) ON DELETE CASCADE,
        state      TEXT NOT NULL CHECK (state IN ('queued', 'saving', 'saved', 'failed')),
        path       TEXT,
        addon      TEXT,
        tier       TEXT,
        bytes      INTEGER,
        error      TEXT,
        asked_at   INTEGER NOT NULL,
        saved_at   INTEGER
    );
    CREATE INDEX downloads_state ON downloads(state, asked_at);
";

/// Songs no add-on could find: every add-on that could be asked said it does not have the song. `aside_at` is when the
/// listener said none of an add-on's results is it: the song leaves the list and is still known not to play.
const V10: &str = "
    CREATE TABLE unfound(
        track_id  INTEGER PRIMARY KEY REFERENCES tracks(id) ON DELETE CASCADE,
        first_at  INTEGER NOT NULL,
        last_at   INTEGER NOT NULL,
        aside_at  INTEGER
    );
    CREATE INDEX unfound_last ON unfound(last_at);
";

/// Copies of songs as they were played from an add-on (`played.rs`): a file in the copies' folder, its size, where it
/// came from, and when it was kept and last played (the least recently played go first when room is short).
const V11: &str = "
    CREATE TABLE played_copies(
        track_id    INTEGER PRIMARY KEY REFERENCES tracks(id) ON DELETE CASCADE,
        file        TEXT NOT NULL,
        bytes       INTEGER NOT NULL,
        tier        TEXT,
        addon       TEXT,
        kept_at_ms  INTEGER NOT NULL,
        used_at_ms  INTEGER NOT NULL
    );
    CREATE INDEX played_copies_used ON played_copies(used_at_ms);
";

/// Each stream and download an add-on gave, with its time (`usage.rs`), kept for a week.
const V12: &str = "
    CREATE TABLE addon_events(
        addon  TEXT NOT NULL,
        kind   TEXT NOT NULL,
        at_ms  INTEGER NOT NULL
    );
    CREATE INDEX addon_events_at ON addon_events(at_ms);
";

/// Version 13: a smart playlist keeps its rules (`smart.rs`) and no songs of its own.
const V13: &str = "
    ALTER TABLE playlists ADD COLUMN rules TEXT;
";

/// Version 17: songs and artists the listener chose not to play (`blocks.rs`), each by its words: a song by its
/// `words_key`, an artist by its folded name.
const V17: &str = "
    CREATE TABLE blocked(
        kind   TEXT NOT NULL CHECK (kind IN ('song', 'artist')),
        key    TEXT NOT NULL,
        title  TEXT NOT NULL DEFAULT '',
        artist TEXT NOT NULL DEFAULT '',
        at_ms  INTEGER NOT NULL,
        PRIMARY KEY (kind, key)
    ) WITHOUT ROWID;
";

/// Version 18: playlist folders (`folders.rs`), this computer's own grouping of playlists. A folder deleted leaves its
/// playlists out of any.
const V18: &str = "
    CREATE TABLE playlist_folders(
        id        INTEGER PRIMARY KEY,
        name      TEXT NOT NULL,
        position  INTEGER NOT NULL,
        collapsed INTEGER NOT NULL DEFAULT 0
    );
    ALTER TABLE playlists ADD COLUMN folder_id INTEGER REFERENCES playlist_folders(id) ON DELETE SET NULL;
";

/// Version 19: what a song on the downloads has had of trouble that may be its own (`stashd`'s saving), kept across
/// starts: its tries that asked something (`asks`), those that count against it (`strikes`: an add-on gave another song
/// since its try before; a copy kept from playing one does not count), since when (`unsure_since`), and when it was last asked (`tried_at`). A song saved, or asked
/// for again, starts over; for a song saved, `tried_at` says when an add-on gave it (none when it was a copy kept from
/// playing it: no add-on was asked, so its save says nothing of the add-ons).
const V19: &str = "
    ALTER TABLE downloads ADD COLUMN strikes INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE downloads ADD COLUMN asks INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE downloads ADD COLUMN unsure_since INTEGER;
    ALTER TABLE downloads ADD COLUMN tried_at INTEGER;
";

/// Version 23: artists the listener follows (a source's artist page: "youtube", "UC…"), and the records found on their
/// pages (`releases`). A record found after the artist was followed is new (`new_at_ms`, when it was found); one that
/// was out before is kept with none, so it is not new when it is seen again.
const V23: &str = "
    CREATE TABLE followed_artists(
        source          TEXT NOT NULL,
        ref             TEXT NOT NULL,
        name            TEXT NOT NULL,
        art_url         TEXT,
        followed_at_ms  INTEGER NOT NULL,
        checked_ms      INTEGER,
        PRIMARY KEY (source, ref)
    ) WITHOUT ROWID;
    CREATE TABLE releases(
        source      TEXT NOT NULL,
        ref         TEXT NOT NULL,
        artist_ref  TEXT NOT NULL,
        title       TEXT NOT NULL,
        kind        TEXT NOT NULL,
        year        INTEGER,
        art_url     TEXT,
        new_at_ms   INTEGER,
        PRIMARY KEY (source, ref)
    ) WITHOUT ROWID;
    CREATE INDEX releases_new ON releases(new_at_ms DESC);
";

/// Version 24: Stash's mixes (`discover.rs`): what each mix looked for, by the song's words (`key`), and the YouTube
/// Music song it was found as (`song_id` and the rest; none when it was not found), and each mix's songs of the day (a
/// JSON list of song ids, in order).
const V24: &str = "
    CREATE TABLE discover_finds(
        mix          TEXT NOT NULL,
        key          TEXT NOT NULL,
        title        TEXT NOT NULL,
        artist       TEXT NOT NULL,
        seed         TEXT NOT NULL,
        found_at_ms  INTEGER NOT NULL,
        song_id      TEXT,
        song_title   TEXT,
        song_artist  TEXT,
        album        TEXT,
        duration_ms  INTEGER,
        art_url      TEXT,
        explicit     INTEGER NOT NULL DEFAULT 0,
        artist_id    TEXT,
        album_id     TEXT,
        PRIMARY KEY (mix, key)
    ) WITHOUT ROWID;
    CREATE INDEX discover_finds_new ON discover_finds(mix, found_at_ms DESC);
    CREATE TABLE discover_mixes(
        mix       TEXT PRIMARY KEY,
        songs     TEXT NOT NULL,
        day       INTEGER NOT NULL,
        drawn_ms  INTEGER NOT NULL
    ) WITHOUT ROWID;
";

/// Version 25: the listener's cloud storage (`cloud`). An account is who it is with the provider, and the sign-in that
/// lets Stash read it (`token`, the refresh token; none once the provider stopped taking it: sign in again), as an
/// add-on's link is kept. A folder is one the listener picked as music, with where its scan stands: `cursor` is the
/// next page to read, or, once a pass is whole (`delta`), the provider's mark to ask what changed since. A full pass
/// stamps each file it sees with the folder's `generation`; once it is whole, a file stamped earlier is gone. An item is
/// one audio file of a picked folder, the song it is (`track_id`; none once the listener took the song out of the
/// library: it is not brought back), what the file was last seen as (`version`, `size`), what its audio is, and
/// whether the scan made the song's row (`added`), so the song goes with the file only then.
/// The library as a table (`table.rs`): what a file's tags say beyond what a scan keeps. `tags_read` is 0 until a
/// file's tags have been read once, so files scanned before this are read in the background.
const V26: &str = "
    ALTER TABLE tracks ADD COLUMN genre TEXT;
    ALTER TABLE tracks ADD COLUMN year INTEGER;
    ALTER TABLE tracks ADD COLUMN composer TEXT;
    ALTER TABLE tracks ADD COLUMN bitrate INTEGER;
    ALTER TABLE tracks ADD COLUMN tags_read INTEGER NOT NULL DEFAULT 0;
    CREATE INDEX tracks_genre ON tracks(genre);
    -- A file a scan found changed has its tags read again.
    CREATE TRIGGER tracks_retag AFTER UPDATE OF file_mtime, file_size ON tracks
    WHEN NEW.tags_read = 1 AND (NEW.file_mtime IS NOT OLD.file_mtime OR NEW.file_size IS NOT OLD.file_size)
    BEGIN UPDATE tracks SET tags_read = 0 WHERE id = NEW.id; END;
";

const V25: &str = "
    CREATE TABLE cloud_accounts(
        id               INTEGER PRIMARY KEY,
        provider         TEXT NOT NULL,
        remote_id        TEXT NOT NULL,
        name             TEXT NOT NULL,
        email            TEXT,
        token            TEXT,
        connected_at_ms  INTEGER NOT NULL,
        UNIQUE(provider, remote_id)
    );
    CREATE TABLE cloud_folders(
        id             INTEGER PRIMARY KEY,
        account_id     INTEGER NOT NULL REFERENCES cloud_accounts(id) ON DELETE CASCADE,
        item_id        TEXT NOT NULL,
        path           TEXT NOT NULL,
        added_at_ms    INTEGER NOT NULL,
        cursor         TEXT,
        delta          INTEGER NOT NULL DEFAULT 0,
        generation     INTEGER NOT NULL DEFAULT 0,
        scanned_at_ms  INTEGER,
        trouble        TEXT,
        UNIQUE(account_id, item_id)
    );
    CREATE TABLE cloud_items(
        account_id   INTEGER NOT NULL REFERENCES cloud_accounts(id) ON DELETE CASCADE,
        item_id      TEXT NOT NULL,
        folder_id    INTEGER NOT NULL REFERENCES cloud_folders(id) ON DELETE CASCADE,
        track_id     INTEGER REFERENCES tracks(id) ON DELETE SET NULL,
        name         TEXT NOT NULL,
        path_lower   TEXT,
        size         INTEGER NOT NULL,
        version      TEXT,
        codec        TEXT,
        sample_rate  INTEGER,
        bit_depth    INTEGER,
        generation   INTEGER NOT NULL,
        added        INTEGER NOT NULL DEFAULT 0,
        PRIMARY KEY (account_id, item_id)
    ) WITHOUT ROWID;
    CREATE INDEX cloud_items_folder ON cloud_items(folder_id, generation);
    CREATE INDEX cloud_items_track ON cloud_items(track_id);
";

/// Version 20: what Last.fm said is like a song or an artist (radio and autoplay, `similar.rs`), by the question asked
/// (`similar::Ask::key`): the artists and songs it named as JSON, or NULL for "it does not know that one", and when
/// (Unix seconds), so each question is asked once in two weeks.
/// Version 22: plays of songs the library does not have (a YouTube Music search result, an extension's album), so the
/// listener's history holds everything they played: each as the source that played it calls it, and as it was shown.
const V22: &str = "
    CREATE TABLE heard(
        source        TEXT NOT NULL,
        ref           TEXT NOT NULL,
        title         TEXT NOT NULL,
        artist        TEXT NOT NULL,
        album         TEXT,
        duration_ms   INTEGER,
        art_url       TEXT,
        played_at_ms  INTEGER NOT NULL,
        PRIMARY KEY (source, ref, played_at_ms)
    ) WITHOUT ROWID;
    CREATE INDEX heard_time ON heard(played_at_ms DESC);
";

/// Version 21: a playlist that follows a list of a source's (`source_list`, "youtube:VL…"): its songs are that list's,
/// read again from time to time (`source_checked_ms`). Not `follow_id`, which other Stashes read as a shared mix.
const V21: &str = "
    ALTER TABLE playlists ADD COLUMN source_list TEXT;
    ALTER TABLE playlists ADD COLUMN source_checked_ms INTEGER;
    CREATE UNIQUE INDEX playlists_source_list ON playlists(source_list) WHERE source_list IS NOT NULL;
";

const V20: &str = "
    CREATE TABLE similar_cache(
        key   TEXT PRIMARY KEY,
        body  TEXT,
        at    INTEGER NOT NULL
    ) WITHOUT ROWID;
";

/// Version 16: what a list kept on this computer leaves alone. A song the listener took off the downloads is
/// remembered (`download_declined`), so a kept list does not put it back; and a song a list put on the downloads says
/// so (`by_list`), so it is taken off again when no kept list holds it, while one asked for by hand stays.
const V16: &str = "
    CREATE TABLE download_declined(track_id INTEGER PRIMARY KEY);
    ALTER TABLE downloads ADD COLUMN by_list INTEGER NOT NULL DEFAULT 0;
";

/// Version 15: a playlist can be kept on this computer (`download`): its songs are saved as files, and so are songs
/// that come onto it later. The liked songs' choice is a setting (`download.liked`).
const V15: &str = "
    ALTER TABLE playlists ADD COLUMN download INTEGER NOT NULL DEFAULT 0;
";

/// Version 14: the services the listener's plays go to (ListenBrainz, or a server that speaks its language), and the
/// plays waiting for each (`scrobble.rs`). A service's token is kept here, as an add-on's link is (both sealed: `logins.rs`).
const V14: &str = "
    CREATE TABLE scrobble_targets(
        id            INTEGER PRIMARY KEY,
        kind          TEXT NOT NULL,
        url           TEXT NOT NULL,
        token         TEXT NOT NULL,
        user          TEXT,
        enabled       INTEGER NOT NULL DEFAULT 1,
        refused       INTEGER NOT NULL DEFAULT 0,
        added_at_ms   INTEGER NOT NULL,
        sent          INTEGER NOT NULL DEFAULT 0,
        sent_at_ms    INTEGER,
        dropped       INTEGER NOT NULL DEFAULT 0,
        trouble       TEXT,
        trouble_at_ms INTEGER,
        UNIQUE(kind, url)
    );
    CREATE TABLE scrobbles(
        id          INTEGER PRIMARY KEY,
        target      INTEGER NOT NULL REFERENCES scrobble_targets(id) ON DELETE CASCADE,
        listened_at INTEGER NOT NULL,
        song        TEXT NOT NULL,
        UNIQUE(target, listened_at, song)
    );
";

/// Version 29: Stash accounts' mirror (stash-core `link/mirror/`).
///
/// - `mirror_plays`: plays of the listener's other devices, shown in History ("on Pixel 6") and counted in Statistics (the
///   listener's plays on every device, as the phone's "Your listening"); nowhere else: mixes, smart playlists, autoplay,
///   play counts and scrobbles read `plays`, so they never see one. Each is linked to the
///   library's row when the library had the song as it came (`track_id`), else kept by its description. One play per words and
///   start (`words_key`, `played_at_ms`), as sync-v1 §7.2 identifies a play.
/// - `playlists.mirror_id`: the id a playlist mirrors under (`m_…`), set only while it does; it lives and dies with its playlist.
/// - `mirror_state` (one keyed value each) and `mirror_rows` (lists, one record a row): the mirror's own state. Kept in the
///   library file, so a library copy put back brings the state it was made with; never in the library file's export.
const V29: &str = "
    CREATE TABLE mirror_plays(
        id            INTEGER PRIMARY KEY,
        track_id      INTEGER REFERENCES tracks(id) ON DELETE SET NULL,
        words_key     TEXT NOT NULL,
        played_at_ms  INTEGER NOT NULL,
        device        TEXT NOT NULL,
        title         TEXT NOT NULL,
        artist        TEXT NOT NULL,
        album         TEXT,
        duration_ms   INTEGER,
        art_url       TEXT,
        source        TEXT,
        ref           TEXT,
        song          TEXT NOT NULL,
        UNIQUE (words_key, played_at_ms)
    );
    CREATE INDEX mirror_plays_time ON mirror_plays(played_at_ms DESC);
    CREATE INDEX mirror_plays_track ON mirror_plays(track_id) WHERE track_id IS NOT NULL;
    ALTER TABLE playlists ADD COLUMN mirror_id TEXT;
    CREATE UNIQUE INDEX playlists_mirror ON playlists(mirror_id) WHERE mirror_id IS NOT NULL;
    CREATE TABLE mirror_state(
        key    TEXT PRIMARY KEY,
        value  TEXT NOT NULL
    ) WITHOUT ROWID;
    CREATE TABLE mirror_rows(
        part   TEXT NOT NULL,
        pos    INTEGER NOT NULL,
        value  TEXT NOT NULL,
        PRIMARY KEY (part, pos)
    ) WITHOUT ROWID;
";

/// Version 31: a playlist's own cover picture (`playlist_covers`, one JPEG a playlist, as the Stash account's mirror carries it:
/// sync-v1 §12). `sha` is base64url(SHA-256(jpeg)), what the mirror's records name the picture by; `w` and `h` are its size. It
/// goes with its playlist.
const V31: &str = "
    CREATE TABLE playlist_covers(
        playlist_id  INTEGER PRIMARY KEY REFERENCES playlists(id) ON DELETE CASCADE,
        jpeg         BLOB NOT NULL,
        sha          TEXT NOT NULL,
        w            INTEGER NOT NULL,
        h            INTEGER NOT NULL
    );
";

/// Version 32: where each like was made (`tracks.liked_on`, sync-v1 §7.1 `likedOn`), as [`crate::liked_on::Origins::bits`]:
/// stash 1, spotify 2, youtube 4, soundcloud 8. On a liked track NULL is unknown (a like from before this version, or from a
/// writer that does not say: counted as made in Stash) and 0 is liked in no place this build knows (`[]`); a track not
/// liked keeps NULL. Every like kept before keeps its time and reads as unknown.
const V32: &str = "
    ALTER TABLE tracks ADD COLUMN liked_on INTEGER;
";

/// Every stored identity key worked out again with [`crate::identity::fold`] as it now is (the web player's, step for step):
/// each song's `words_key`, and each blocked song's and artist's key. A rare title keys differently than with the fold before
/// (a featuring credit glued to what follows it, a symbol that isn't a letter), and a key a reader can no longer find is a
/// like, a block or a match lost.
fn rekey(tx: &rusqlite::Transaction<'_>) -> Result<()> {
    let rows: Vec<(i64, String, String, String)> = tx
        .prepare("SELECT t.id, t.title, a.name, t.words_key FROM tracks t JOIN artists a ON a.id = t.artist_id")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<rusqlite::Result<_>>()?;
    {
        let mut set = tx.prepare("UPDATE tracks SET words_key = ?2 WHERE id = ?1")?;
        for (id, title, artist, had) in rows {
            let key = crate::identity::words_key(&title, &artist);
            if key != had {
                set.execute(rusqlite::params![id, key])?;
            }
        }
    }
    let blocked: Vec<(String, String, String, String)> = tx
        .prepare("SELECT kind, key, title, artist FROM blocked")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut move_to = tx.prepare("UPDATE OR IGNORE blocked SET key = ?3 WHERE kind = ?1 AND key = ?2")?;
    let mut drop = tx.prepare("DELETE FROM blocked WHERE kind = ?1 AND key = ?2")?;
    for (kind, had, title, artist) in blocked {
        let block = if kind == "song" { crate::blocks::BlockKind::Song } else { crate::blocks::BlockKind::Artist };
        let Some(key) = block.key(&title, &artist).filter(|k| *k != had) else { continue };
        // Two blocks that are one under the new key: the one already there stays.
        if move_to.execute(rusqlite::params![kind, had, key])? == 0 {
            drop.execute(rusqlite::params![kind, had])?;
        }
    }
    Ok(())
}

/// Where the safety copy of the library at `path` goes before it is brought up to `version`: beside it, `<name>.before-v<N>.db`
/// (as the listener's own copies are named).
pub fn safety_copy_of(path: &std::path::Path, version: i64) -> std::path::PathBuf {
    let stem = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "library".into());
    path.with_file_name(format!("{stem}.before-v{version}.db"))
}

/// Opens (or creates) the library at `path` and migrates it to [`SCHEMA_VERSION`]. A library this build will change in a way
/// an earlier build can't undo (any existing library, before it is brought up to this version) is first copied whole beside itself ([`safety_copy_of`]; an
/// earlier whole copy of that name is kept as it is); when the copy can't be made, nothing is changed and the open fails.
pub fn open(path: &std::path::Path) -> Result<Connection> {
    let conn = Connection::open(path)?;
    let found: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if (1..SCHEMA_VERSION).contains(&found) {
        let copy = safety_copy_of(path, SCHEMA_VERSION);
        if !whole_copy(&copy) {
            // A consistent copy of the whole file, what the write-ahead log holds included. Written under another name, on
            // the disk, and only then named the copy (the name on the disk too): a copy cut short (a full disk, the computer
            // off) never passes for one.
            let part = copy.with_extension("db.part");
            let _ = std::fs::remove_file(&part);
            conn.execute("VACUUM INTO ?1", [part.to_string_lossy()])?;
            crate::durable::sync_file(&part).and_then(|()| crate::durable::rename(&part, &copy)).map_err(|e| {
                // Said as the file failing (`Error::of_the_file`), as a copy SQLite couldn't write is.
                rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_IOERR), Some(format!("naming the safety copy: {e}")))
            })?;
        }
        prune_copies(path, &copy);
    }
    let mut conn = prepare(conn)?;
    if let Some(folder) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        crate::secrets::keep_key_in(folder);
    }
    let copies: Vec<_> = copies_of(path).into_iter().map(|(_, p)| p).collect();
    crate::logins::seal_kept(&mut conn, path, &copies);
    Ok(conn)
}

/// The `<name>.before-v*.db` copies beside `path`, with the version each was made for.
fn copies_of(path: &std::path::Path) -> Vec<(i64, std::path::PathBuf)> {
    let Some(dir) = path.parent() else { return Vec::new() };
    let stem = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "library".into());
    let prefix = format!("{stem}.before-v");
    let Ok(read) = std::fs::read_dir(if dir.as_os_str().is_empty() { std::path::Path::new(".") } else { dir }) else { return Vec::new() };
    read.flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            let v = name.strip_prefix(&prefix)?.strip_suffix(".db")?.parse::<i64>().ok()?;
            Some((v, e.path()))
        })
        .collect()
}

/// Keeps the newest [`COPIES_KEPT`] of the `<name>.before-v*.db` copies beside `path` (`keep`, the one just made, always among
/// them); older ones go. A copy that can't be removed is left: this never fails an open.
fn prune_copies(path: &std::path::Path, keep: &std::path::Path) {
    let mut copies = copies_of(path);
    copies.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, p) in copies.into_iter().skip(COPIES_KEPT) {
        if p != keep {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// Whether `copy` is a whole library file: SQLite reads it, and it holds every page its header counts. A copy an earlier build
/// left cut short (written in place) is not, and is made again.
fn whole_copy(copy: &std::path::Path) -> bool {
    let Ok(len) = std::fs::metadata(copy).map(|m| m.len()) else { return false };
    let Ok(c) = Connection::open_with_flags(copy, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY) else { return false };
    let pages = c.query_row("SELECT page_count * page_size FROM pragma_page_count(), pragma_page_size()", [], |r| r.get::<_, i64>(0));
    matches!(pages, Ok(n) if n > 0 && n as u64 == len)
}

/// A library that lives only in memory: for tests.
pub fn open_in_memory() -> Result<Connection> {
    prepare(Connection::open_in_memory()?)
}

fn prepare(mut conn: Connection) -> Result<Connection> {
    conn.execute_batch(PRAGMAS)?;
    // Text as smart playlists compare it: no case, no accents (`smart::plain`).
    conn.create_scalar_function(
        "stash_plain",
        1,
        rusqlite::functions::FunctionFlags::SQLITE_UTF8
            | rusqlite::functions::FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| {
            Ok(ctx
                .get::<Option<String>>(0)?
                .map(|text| crate::smart::plain(&text)))
        },
    )?;
    migrate(&mut conn)?;
    Ok(conn)
}

fn migrate(conn: &mut Connection) -> Result<()> {
    let found: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if found > SCHEMA_VERSION {
        return Err(Error::NewerSchema {
            found,
            supported: SCHEMA_VERSION,
        });
    }
    if found < 1 {
        let tx = conn.transaction()?;
        tx.execute_batch(V1)?;
        tx.pragma_update(None, "user_version", 1)?;
        tx.commit()?;
    }
    if found < 2 {
        let tx = conn.transaction()?;
        tx.execute_batch(V2)?;
        tx.pragma_update(None, "user_version", 2)?;
        tx.commit()?;
    }
    if found < 3 {
        let tx = conn.transaction()?;
        tx.execute_batch(V3)?;
        tx.pragma_update(None, "user_version", 3)?;
        tx.commit()?;
    }
    if found < 4 {
        let tx = conn.transaction()?;
        tx.execute_batch(V4)?;
        // Every song the library already has gets its identity by words.
        let rows: Vec<(i64, String, String)> = tx
            .prepare(
                "SELECT t.id, t.title, a.name FROM tracks t JOIN artists a ON a.id = t.artist_id",
            )?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        {
            let mut set = tx.prepare("UPDATE tracks SET words_key = ?2 WHERE id = ?1")?;
            for (id, title, artist) in rows {
                set.execute(rusqlite::params![
                    id,
                    crate::identity::words_key(&title, &artist)
                ])?;
            }
        }
        tx.pragma_update(None, "user_version", 4)?;
        tx.commit()?;
    }
    if found < 5 {
        let tx = conn.transaction()?;
        tx.execute_batch(V5)?;
        tx.pragma_update(None, "user_version", 5)?;
        tx.commit()?;
    }
    if found < 6 {
        let tx = conn.transaction()?;
        tx.execute_batch(V6)?;
        tx.pragma_update(None, "user_version", 6)?;
        tx.commit()?;
    }
    if found < 7 {
        let tx = conn.transaction()?;
        tx.execute_batch(V7)?;
        tx.pragma_update(None, "user_version", 7)?;
        tx.commit()?;
    }
    if found < 8 {
        let tx = conn.transaction()?;
        tx.execute_batch(V8)?;
        tx.pragma_update(None, "user_version", 8)?;
        tx.commit()?;
    }
    if found < 9 {
        let tx = conn.transaction()?;
        tx.execute_batch(V9)?;
        tx.pragma_update(None, "user_version", 9)?;
        tx.commit()?;
    }
    if found < 10 {
        let tx = conn.transaction()?;
        tx.execute_batch(V10)?;
        tx.pragma_update(None, "user_version", 10)?;
        tx.commit()?;
    }
    if found < 11 {
        let tx = conn.transaction()?;
        tx.execute_batch(V11)?;
        tx.pragma_update(None, "user_version", 11)?;
        tx.commit()?;
    }
    if found < 12 {
        let tx = conn.transaction()?;
        tx.execute_batch(V12)?;
        tx.pragma_update(None, "user_version", 12)?;
        tx.commit()?;
    }
    if found < 13 {
        let tx = conn.transaction()?;
        tx.execute_batch(V13)?;
        tx.pragma_update(None, "user_version", 13)?;
        tx.commit()?;
    }
    if found < 14 {
        let tx = conn.transaction()?;
        tx.execute_batch(V14)?;
        tx.pragma_update(None, "user_version", 14)?;
        tx.commit()?;
    }
    if found < 15 {
        let tx = conn.transaction()?;
        tx.execute_batch(V15)?;
        tx.pragma_update(None, "user_version", 15)?;
        tx.commit()?;
    }
    if found < 16 {
        let tx = conn.transaction()?;
        tx.execute_batch(V16)?;
        tx.pragma_update(None, "user_version", 16)?;
        tx.commit()?;
    }
    if found < 17 {
        let tx = conn.transaction()?;
        tx.execute_batch(V17)?;
        tx.pragma_update(None, "user_version", 17)?;
        tx.commit()?;
    }
    if found < 18 {
        let tx = conn.transaction()?;
        tx.execute_batch(V18)?;
        tx.pragma_update(None, "user_version", 18)?;
        tx.commit()?;
    }
    if found < 19 {
        let tx = conn.transaction()?;
        tx.execute_batch(V19)?;
        tx.pragma_update(None, "user_version", 19)?;
        tx.commit()?;
    }
    if found < 20 {
        let tx = conn.transaction()?;
        tx.execute_batch(V20)?;
        tx.pragma_update(None, "user_version", 20)?;
        tx.commit()?;
    }
    if found < 21 {
        let tx = conn.transaction()?;
        tx.execute_batch(V21)?;
        tx.pragma_update(None, "user_version", 21)?;
        tx.commit()?;
    }
    if found < 22 {
        let tx = conn.transaction()?;
        tx.execute_batch(V22)?;
        tx.pragma_update(None, "user_version", 22)?;
        tx.commit()?;
    }
    if found < 23 {
        let tx = conn.transaction()?;
        tx.execute_batch(V23)?;
        tx.pragma_update(None, "user_version", 23)?;
        tx.commit()?;
    }
    if found < 24 {
        let tx = conn.transaction()?;
        tx.execute_batch(V24)?;
        tx.pragma_update(None, "user_version", 24)?;
        tx.commit()?;
    }
    if found < 25 {
        let tx = conn.transaction()?;
        tx.execute_batch(V25)?;
        tx.pragma_update(None, "user_version", 25)?;
        tx.commit()?;
    }
    if found < 26 {
        let tx = conn.transaction()?;
        tx.execute_batch(V26)?;
        tx.pragma_update(None, "user_version", 26)?;
        tx.commit()?;
    }
    if found < 27 {
        // The pass that reads a file's tags now also notes whether it carries a picture: files read before are
        // read once more.
        let tx = conn.transaction()?;
        tx.execute_batch("UPDATE tracks SET tags_read = 0 WHERE origin = 'file';")?;
        tx.pragma_update(None, "user_version", 27)?;
        tx.commit()?;
    }
    if found < 28 {
        // The pass now also reads where a song sits on its album (a file Stash saved or took from a phone came in
        // without its track number, though its tags say it): files read before are read once more.
        let tx = conn.transaction()?;
        tx.execute_batch("UPDATE tracks SET tags_read = 0 WHERE origin = 'file';")?;
        tx.pragma_update(None, "user_version", 28)?;
        tx.commit()?;
    }
    if found < 29 {
        let tx = conn.transaction()?;
        tx.execute_batch(V29)?;
        rekey(&tx)?;
        tx.pragma_update(None, "user_version", 29)?;
        tx.commit()?;
    }
    if found < 30 {
        // A library that mirrored under a new device id before the mirror skipped this computer's own plays took them in as
        // another device's: each was in History twice and counted twice in Statistics. Those go, once.
        let tx = conn.transaction()?;
        crate::link::mirror::library::drop_own_mirrored_plays(&tx)?;
        tx.pragma_update(None, "user_version", 30)?;
        tx.commit()?;
    }
    if found < 31 {
        let tx = conn.transaction()?;
        tx.execute_batch(V31)?;
        tx.pragma_update(None, "user_version", 31)?;
        tx.commit()?;
    }
    if found < 32 {
        let tx = conn.transaction()?;
        tx.execute_batch(V32)?;
        tx.pragma_update(None, "user_version", 32)?;
        tx.commit()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fresh_library_is_at_the_current_schema_and_has_full_text_search() {
        let conn = open_in_memory().unwrap();
        let v: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(v, SCHEMA_VERSION);
        // FTS5 is compiled in: the table exists and answers a MATCH.
        let n: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM tracks_fts WHERE tracks_fts MATCH 'x'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 0);
    }

    #[test]
    fn a_version_1_library_is_brought_up_with_its_rows() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(V1).unwrap();
        conn.pragma_update(None, "user_version", 1).unwrap();
        conn.execute_batch(
            "INSERT INTO artists(id, name, sort_key) VALUES (1, 'A', 'a');
             INSERT INTO tracks(title, artist_id, origin, locator, added_at, sort_key, play_count)
             VALUES ('Old', 1, 'file', 'C:/music/old.flac', 1, 'old', 7);",
        )
        .unwrap();
        migrate(&mut conn).unwrap();
        let (version, plays, size): (i64, i64, Option<i64>) = conn
            .query_row("SELECT (SELECT user_version FROM pragma_user_version), play_count, file_size FROM tracks", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap();
        assert_eq!((version, plays, size), (SCHEMA_VERSION, 7, None));
        // The table was made again for version 4: the row kept its id, and has its identity by words.
        let (id, words): (i64, String) = conn
            .query_row("SELECT id, words_key FROM tracks", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!((id, words.as_str()), (1, "old|a"));
        // One file is one row from now on.
        let again = conn.execute("INSERT INTO tracks(title, artist_id, origin, locator, added_at, sort_key) VALUES ('Dup', 1, 'file', 'C:/music/old.flac', 2, 'dup')", []);
        assert!(again.is_err());
    }

    #[test]
    fn a_library_from_a_newer_build_is_refused_not_opened() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "user_version", SCHEMA_VERSION + 1)
            .unwrap();
        match migrate(&mut conn) {
            Err(Error::NewerSchema { found, supported }) => {
                assert_eq!((found, supported), (SCHEMA_VERSION + 1, SCHEMA_VERSION))
            }
            other => panic!("expected NewerSchema, got {other:?}"),
        }
    }
}
