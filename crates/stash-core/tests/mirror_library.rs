//! The library as the mirror reads and writes it (stash-core `link/mirror/library.rs`, `record.rs`), and V29: on scratch
//! libraries only.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde_json::{Value, json};
use stash_core::blocks::BlockKind;
use stash_core::identity::{same_song, words_key};
use stash_core::import::{Incoming, Playlist, Song};
use stash_core::link::mirror::clock::Hlc;
use stash_core::link::mirror::library::LocalVersion;
use stash_core::link::mirror::merge::{Follow, LikeRec, Origins, PlayRec};
use stash_core::link::mirror::record::{BasePl, Choice, LikesAnswer, LikesQuestion, Record, Saved};
use stash_core::link::mirror::song::{MSong, song_in};
use stash_core::link::mirror::view::{ViewLike, ViewPlay, apply_batch};
use stash_core::link::mirror::wire::{Kind, MirrorConfig, MirrorOp, PlOp};
use stash_core::lists::Heard;
use stash_core::smart::Rules;
use stash_core::{Library, NewTrack, Origin};

const NOW: i64 = 1_800_000_000_000;
const PHONE: &str = "d_phonephonephone";

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("stash-mirror-lib-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn file_track(title: &str, artist: &str, path: &str, isrc: Option<&str>) -> NewTrack {
    NewTrack {
        title: title.into(),
        artist: artist.into(),
        album_artist: None,
        album: Some("An Album".into()),
        year: None,
        disc_no: 1,
        track_no: 0,
        duration_ms: 200_000,
        isrc: isrc.map(str::to_string),
        origin: Origin::File,
        addon_id: None,
        locator: path.into(),
        codec: Some("flac".into()),
        sample_rate: Some(44_100),
        bit_depth: Some(16),
        added_at: 1_700_000_000,
        file_size: Some(1),
        file_mtime: Some(1),
    }
}

fn id_of(library: &Library, title: &str) -> i64 {
    library.search(title, 1).unwrap()[0].id
}

/// A song as another device sends it, read as this computer reads one.
fn wire(title: &str, artist: &str, isrc: Option<&str>) -> MSong {
    let mut v = json!({ "title": title, "artist": artist, "durationMs": 200_000, "refs": { "youtube": format!("yt-{title}") } });
    if let Some(i) = isrc {
        v["isrc"] = json!(i);
    }
    song_in(&v, NOW).unwrap()
}

fn liked_titles(library: &Library) -> Vec<String> {
    library.mirror_liked().unwrap().into_iter().map(|(_, s)| s.title).collect()
}

// ------------------------------------------------------------------------------------------------ V29

/// A version-28 library on disk, made the way an earlier build left one: V29's tables and column taken away again, a stored
/// key that the fold as it now is works out differently, and a blocked song and artist under such keys.
fn v28_library(dir: &std::path::Path) -> PathBuf {
    let db = dir.join("library.db");
    {
        let mut library = Library::open(&db).unwrap();
        library.add_tracks([file_track("One", "Artist A", "C:/m/1.flac", Some("USAAA0000001")), file_track("Two", "Artist A", "C:/m/2.flac", None)]).unwrap();
        let one = id_of(&library, "One");
        library.set_liked(one, true, NOW).unwrap();
        let pl = library.create_playlist("Road", NOW).unwrap();
        library.add_to_playlist(pl, &[one], NOW).unwrap();
        library.record_play(one, NOW - 1000).unwrap();
        library.set_blocked(BlockKind::Song, "Two", "Artist A", true, NOW).unwrap();
        library.set_blocked(BlockKind::Artist, "", "Artist B", true, NOW).unwrap();
    }
    let conn = rusqlite::Connection::open(&db).unwrap();
    conn.execute_batch(
        "DROP TABLE playlist_covers; DROP TABLE mirror_plays; DROP TABLE mirror_state; DROP TABLE mirror_rows; DROP INDEX playlists_mirror;
         ALTER TABLE playlists DROP COLUMN mirror_id; ALTER TABLE tracks DROP COLUMN liked_on;
         UPDATE tracks SET words_key = 'stale|key' WHERE title = 'Two';
         UPDATE blocked SET key = 'stale|song' WHERE kind = 'song';
         UPDATE blocked SET key = 'stale artist' WHERE kind = 'artist';
         INSERT INTO blocked(kind, key, title, artist, at_ms) VALUES ('song', 'older|copy', 'Two', 'Artist A', 1);
         PRAGMA user_version = 28;",
    )
    .unwrap();
    db
}

#[test]
fn v29_copies_the_library_first_then_works_every_stored_key_out_again() {
    let dir = scratch("v29");
    let db = v28_library(&dir);
    let library = Library::open(&db).unwrap();

    // The safety copy, beside the library, as it was (version 28, its rows, its stale keys).
    let copy = stash_core::db::safety_copy_of(&db, stash_core::db::SCHEMA_VERSION);
    // Named for the version this build brings it up to.
    assert_eq!(copy.file_name().unwrap(), "library.before-v32.db");
    let old = rusqlite::Connection::open(&copy).unwrap();
    let (version, stale): (i64, i64) = old
        .query_row("SELECT (SELECT user_version FROM pragma_user_version), (SELECT COUNT(*) FROM tracks WHERE words_key = 'stale|key')", [], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap();
    assert_eq!((version, stale), (28, 1));
    drop(old);

    // Keys as the fold works them out now; two blocks that are one under the new key are one.
    let conn = rusqlite::Connection::open(&db).unwrap();
    let key: String = conn.query_row("SELECT words_key FROM tracks WHERE title = 'Two'", [], |r| r.get(0)).unwrap();
    assert_eq!(key, words_key("Two", "Artist A"));
    let blocks: Vec<(String, String)> = conn
        .prepare("SELECT kind, key FROM blocked ORDER BY kind")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(blocks, vec![("artist".to_string(), "artist b".to_string()), ("song".to_string(), words_key("Two", "Artist A"))]);
    assert!(library.words_blocked("Two", "Artist A").unwrap());
    assert!(library.artist_blocked("Artist B").unwrap());

    // The mirror's tables and column are there, nothing in them; everything else as it was.
    let (state, plays, mids): (i64, i64, i64) = conn
        .query_row(
            "SELECT (SELECT COUNT(*) FROM mirror_state), (SELECT COUNT(*) FROM mirror_plays), (SELECT COUNT(*) FROM playlists WHERE mirror_id IS NOT NULL)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!((state, plays, mids), (0, 0, 0));
    assert_eq!(liked_titles(&library), vec!["One"]);
    assert_eq!(library.history_at(0, 10).unwrap().len(), 1);
    drop(conn);
    drop(library);

    // Opened again: no second copy is made, and the first stays as it was.
    let made = std::fs::metadata(&copy).unwrap().modified().unwrap();
    Library::open(&db).unwrap();
    assert_eq!(std::fs::metadata(&copy).unwrap().modified().unwrap(), made);
    // A new library has nothing to copy.
    let fresh = dir.join("fresh.db");
    Library::open(&fresh).unwrap();
    assert!(!stash_core::db::safety_copy_of(&fresh, stash_core::db::SCHEMA_VERSION).exists());
}

#[test]
fn a_safety_copy_cut_short_is_never_taken_for_one() {
    // The copy an earlier run began and never finished (a full disk, the computer off): half the file, under the copy's name.
    let dir = scratch("v29-cut");
    let db = v28_library(&dir);
    let copy = stash_core::db::safety_copy_of(&db, stash_core::db::SCHEMA_VERSION);
    {
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute("VACUUM INTO ?1", [copy.to_string_lossy()]).unwrap();
    }
    let whole = std::fs::read(&copy).unwrap();
    std::fs::write(&copy, &whole[..whole.len() / 2]).unwrap();
    // And a part file left from a copy cut short since.
    std::fs::write(copy.with_extension("db.part"), b"half").unwrap();

    Library::open(&db).unwrap();
    // A whole copy now, of the library as it was (version 28), and no part file left.
    let old = rusqlite::Connection::open(&copy).unwrap();
    let (version, tracks): (i64, i64) =
        old.query_row("SELECT (SELECT user_version FROM pragma_user_version), (SELECT COUNT(*) FROM tracks)", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert_eq!((version, tracks), (28, 2));
    assert!(!copy.with_extension("db.part").exists());
}

// ------------------------------------------------------------------------------------------------ likes

#[test]
fn likes_go_both_ways_one_per_song_and_an_unlike_clears_every_row_of_it() {
    let mut library = Library::open_in_memory().unwrap();
    library.add_tracks([file_track("Here", "A", "C:/m/here.flac", Some("USAAA0000002"))]).unwrap();
    let here = id_of(&library, "Here");

    // A like for a song the library has (by ISRC, other words) is that row; one it lacks becomes a described row.
    let n = library.mirror_set_likes(&[(wire("Here (Remastered)", "A", Some("USAAA0000002")), None), (wire("Brand New", "B", None), None)], &[], NOW).unwrap();
    assert_eq!(n, 2);
    let liked = library.mirror_liked().unwrap();
    assert_eq!(liked.len(), 2);
    assert!(liked.iter().any(|(id, _)| *id == here));
    let new = id_of(&library, "Brand New");
    assert_eq!(library.search("Brand New", 5).unwrap().len(), 1);
    // Liked again: nothing changes, and the first like's time stays.
    assert_eq!(library.mirror_set_likes(&[(wire("Brand New", "B", None), None)], &[], NOW + 5).unwrap(), 0);

    // Two liked rows of one song (a file and a described copy, each liked here): read once, both cleared by one unlike.
    library
        .adopt(&Song { title: "Here".into(), artist: "A".into(), refs: vec![("some.addon".into(), "x1".into())], ..Song::default() })
        .unwrap();
    let rows: Vec<i64> = library.search("Here", 5).unwrap().iter().map(|r| r.id).collect();
    for id in &rows {
        library.set_liked(*id, true, NOW).unwrap();
    }
    assert_eq!(library.mirror_liked().unwrap().len(), 2, "one per song");
    library.mirror_set_likes(&[], &[wire("Here", "A", None)], NOW + 10).unwrap();
    assert_eq!(liked_titles(&library), vec!["Brand New"]);
    assert!(library.mirror_liked().unwrap().iter().all(|(id, _)| *id == new));

    // A song read back is the song sent (same_song), keyed exactly as the web keys it.
    let (_, back) = &library.mirror_liked().unwrap()[0];
    assert!(same_song(back, &wire("Brand New", "B", None)));
    assert_eq!(back.key, words_key("Brand New", "B"));
}

#[test]
fn an_unlike_clears_the_song_it_is_read_as_never_another_recording_of_its_words() {
    let mut library = Library::open_in_memory().unwrap();
    // Two recordings of one title (an ISRC each), both liked: two songs to the mirror.
    library
        .add_tracks([
            file_track("Hurt", "Johnny Cash", "C:/m/studio.flac", Some("USAAA0000010")),
            file_track("Hurt", "Johnny Cash", "C:/m/live.flac", Some("USAAA0000011")),
        ])
        .unwrap();
    let rows: Vec<i64> = library.search("Hurt", 5).unwrap().iter().map(|r| r.id).collect();
    assert_eq!(rows.len(), 2);
    library.set_liked(rows[0], true, NOW).unwrap();
    library.set_liked(rows[1], true, NOW + 1).unwrap();
    assert_eq!(library.mirror_liked().unwrap().len(), 2);
    // Another device unlikes the song by its words alone (it never had an ISRC for it): the one it is read as goes, the
    // other recording stays liked (before, both went, and the next run sent both unlikes to every device).
    assert_eq!(library.mirror_set_likes(&[], &[wire("Hurt", "Johnny Cash", None)], NOW + 10).unwrap(), 1);
    assert_eq!(library.mirror_liked().unwrap().len(), 1);
    // By an ISRC: that recording's rows only.
    library.set_liked(rows[0], true, NOW + 20).unwrap();
    library.set_liked(rows[1], true, NOW + 21).unwrap();
    assert_eq!(library.mirror_set_likes(&[], &[wire("Hurt", "Johnny Cash", Some("USAAA0000010"))], NOW + 30).unwrap(), 1);
    let left = library.mirror_liked().unwrap();
    assert_eq!(left.iter().map(|(_, s)| s.isrc.as_deref()).collect::<Vec<_>>(), vec![Some("USAAA0000011")]);
}

#[test]
fn where_a_like_was_made_is_kept_and_the_heart_is_the_stash_like_alone() {
    let dir = scratch("origins");
    let db = dir.join("library.db");
    let mut library = Library::open(&db).unwrap();
    library.add_tracks([file_track("Here", "A", "C:/m/here.flac", None)]).unwrap();
    let here = id_of(&library, "Here");
    let spotify = Some(Origins::SPOTIFY);
    let origins = |library: &Library| -> Vec<(String, Option<Vec<&'static str>>)> {
        library.mirror_liked_on().unwrap().into_iter().map(|(_, s, o)| (s.title, o.map(Origins::names))).collect()
    };
    let row = |library: &Library, id: i64| library.tracks_at(0, 100).unwrap().into_iter().find(|r| r.id == id).unwrap();
    let heart = |library: &Library, id: i64| row(library, id).liked;

    // Another device's Spotify like: liked here with its origins, and not hearted.
    library.mirror_set_likes(&[(wire("Here", "A", None), spotify)], &[], NOW).unwrap();
    assert_eq!(origins(&library), vec![("Here".to_string(), Some(vec!["spotify"]))]);
    assert!(!heart(&library, here));
    assert_eq!(library.liked_at(0, 10).unwrap()[0].liked_on, Some(vec!["spotify"]));
    // The heart adds Stash; taking it away leaves the Spotify like.
    library.set_liked(here, true, NOW + 1).unwrap();
    assert_eq!(origins(&library), vec![("Here".to_string(), Some(vec!["stash", "spotify"]))]);
    assert!(heart(&library, here));
    library.set_liked(here, false, NOW + 2).unwrap();
    assert_eq!(origins(&library), vec![("Here".to_string(), Some(vec!["spotify"]))]);
    // Un-hearting a like that is not the heart's changes nothing.
    library.set_liked(here, false, NOW + 3).unwrap();
    assert_eq!(origins(&library).len(), 1);
    // A newer record replaces the origins: unknown is unknown (and hearted), and un-hearting it takes the like away.
    library.mirror_set_likes(&[(wire("Here", "A", None), None)], &[], NOW + 4).unwrap();
    assert_eq!(origins(&library), vec![("Here".to_string(), None)]);
    assert!(heart(&library, here));
    // A fill gives unknown origins theirs, never changes known ones.
    assert_eq!(library.mirror_fill_likes(&[(wire("Here", "A", None), Origins::YOUTUBE)]).unwrap(), 1);
    assert_eq!(origins(&library), vec![("Here".to_string(), Some(vec!["youtube"]))]);
    assert_eq!(library.mirror_fill_likes(&[(wire("Here", "A", None), Origins::STASH)]).unwrap(), 0);
    library.mirror_set_likes(&[(wire("Here", "A", None), None)], &[], NOW + 5).unwrap();
    library.set_liked(here, false, NOW + 6).unwrap();
    assert!(origins(&library).is_empty());
    // `[]`: liked in no place this computer knows. Liked, not hearted; the heart makes it a Stash like too.
    library.mirror_set_likes(&[(wire("Here", "A", None), Some(Origins::NONE))], &[], NOW + 7).unwrap();
    assert_eq!(origins(&library), vec![("Here".to_string(), Some(vec![]))]);
    assert!(!heart(&library, here));
    library.set_liked(here, true, NOW + 8).unwrap();
    assert_eq!(origins(&library), vec![("Here".to_string(), Some(vec!["stash"]))]);
    // An unlike takes the like away whatever its origins.
    library.mirror_set_likes(&[], &[wire("Here", "A", None)], NOW + 9).unwrap();
    assert!(origins(&library).is_empty());
    assert_eq!(row(&library, here).liked_on, None);

    // Two liked rows of one song: one hearted before origins were kept (unknown), one a Spotify like. The song is both;
    // a record received gives every row of it its origins. (Two files of one song are two rows.)
    library.add_tracks([file_track("Here", "A", "D:/copy/here.flac", None)]).unwrap();
    let rows: Vec<i64> = library.search("Here", 5).unwrap().iter().map(|r| r.id).collect();
    assert_eq!(rows.len(), 2);
    for id in &rows {
        library.set_liked(*id, true, NOW + 10).unwrap();
    }
    // As a build before origins left the first row (its like unknown), and the other a Spotify like.
    let raw = rusqlite::Connection::open(&db).unwrap();
    raw.execute("UPDATE tracks SET liked_on = NULL WHERE id = ?1", [rows[0]]).unwrap();
    raw.execute("UPDATE tracks SET liked_on = 2 WHERE id = ?1", [rows[1]]).unwrap();
    drop(raw);
    assert_eq!(origins(&library), vec![("Here".to_string(), Some(vec!["stash", "spotify"]))]);
    library.mirror_set_likes(&[(wire("Here", "A", None), Some(Origins::YOUTUBE))], &[], NOW + 12).unwrap();
    assert_eq!(origins(&library), vec![("Here".to_string(), Some(vec!["youtube"]))]);
    assert!(rows.iter().all(|id| row(&library, *id).liked_on == Some(vec!["youtube"])));
}

// ------------------------------------------------------------------------------------------------ plays

#[test]
fn plays_from_another_device_are_in_history_and_statistics_and_nowhere_else() {
    let db = scratch("plays").join("library.db");
    let mut library = Library::open(&db).unwrap();
    library.add_tracks([file_track("Mine", "A", "C:/m/mine.flac", None)]).unwrap();
    let mine = id_of(&library, "Mine");
    library.record_play(mine, NOW - 3000).unwrap();
    library
        .record_heard(&Heard {
            source: "youtube".into(),
            track: "yt-heard".into(),
            title: "Heard Here".into(),
            artist: "C".into(),
            album: None,
            duration_ms: Some(1000),
            art: None,
            played_at_ms: NOW - 2000,
        })
        .unwrap();
    let stats_before = library.library_stats(10).unwrap();
    assert_eq!(stats_before.totals.plays, 2, "its own: the library's song's and the heard");
    let play_count = || -> i64 {
        rusqlite::Connection::open(&db).unwrap().query_row("SELECT play_count FROM tracks WHERE id = ?1", [mine], |r| r.get(0)).unwrap()
    };
    let count_before = play_count();
    assert_eq!(count_before, 1);

    // This computer's own plays: the library's and the heard, newest first.
    let own = library.mirror_own_plays(0, 100).unwrap();
    assert_eq!(own.iter().map(|p| (p.s.title.as_str(), p.played_at)).collect::<Vec<_>>(), vec![("Heard Here", NOW - 2000), ("Mine", NOW - 3000)]);
    assert!(own.iter().all(|p| p.origin.is_none()));
    assert_eq!(library.mirror_own_play_at(1).unwrap(), NOW - 2000);
    assert_eq!(library.mirror_own_play_at(2).unwrap(), NOW - 3000);
    assert_eq!(library.mirror_own_play_at(3).unwrap(), 0);
    assert_eq!(library.mirror_own_plays(NOW - 2500, 100).unwrap().len(), 1);

    // The phone's plays: one of a song the library has (linked to its row), one it lacks; a repeat is skipped.
    let phone = |s: MSong, at: i64| PlayRec { s, played_at: at, origin: Some(PHONE.to_string()) };
    let added = library
        .mirror_add_plays(&[phone(wire("Mine", "A", None), NOW - 1000), phone(wire("Elsewhere", "D", None), NOW - 500), phone(wire("Mine", "A", None), NOW - 1000)])
        .unwrap();
    assert_eq!(added, 2);
    // This computer's own plays coming back under another device id (sent before a sign-in as a new device): skipped, the
    // library's and the heard alike.
    let again = library.mirror_add_plays(&[phone(wire("Mine", "A", None), NOW - 3000), phone(wire("Heard Here", "C", None), NOW - 2000)]).unwrap();
    assert_eq!(again, 0);
    let m = library.mirrored_plays_at(0, 10).unwrap();
    assert_eq!(m.iter().map(|p| (p.title.as_str(), p.device.as_str())).collect::<Vec<_>>(), vec![("Elsewhere", PHONE), ("Mine", PHONE)]);
    assert_eq!(m[1].row.as_ref().map(|r| r.id), Some(mine));
    assert!(m[0].row.is_none());
    assert_eq!(m[0].source.as_deref(), Some("youtube"));

    // Counted in Statistics (the listener's plays on every device, as the phone's "Your listening"): both, the one of a song
    // the library lacks too, though only the library's songs are ranked.
    let stats = library.library_stats(10).unwrap();
    assert_eq!((stats.totals.plays, stats.totals.played_ms), (4, 200_000 + 1_000 + 200_000 + 200_000));
    assert_eq!(stats.most_played.iter().map(|b| (b.label.as_str(), b.value)).collect::<Vec<_>>(), vec![("Mine", 2)]);
    assert_eq!(stats.artists_by_plays.iter().map(|b| (b.label.as_str(), b.value)).collect::<Vec<_>>(), vec![("A", 2)]);
    // Never this computer's own: not in its plays, its play counts, nor what it sends.
    assert_eq!(library.history_at(0, 100).unwrap().len(), 1);
    assert_eq!(play_count(), count_before);
    assert_eq!(library.mirror_own_plays(0, 100).unwrap().len(), 2);
    assert!(library.search("Elsewhere", 5).unwrap().is_empty(), "a play adds no song to the library");
    let played_often = Rules::read(&json!({ "rules": [{ "field": "played_often", "op": "at_least", "value": 2, "days": 3650 }] })).unwrap();
    assert_eq!(library.smart_count(&played_often, NOW).unwrap(), 0);

    // In the library file as history, without the device.
    let out = library.export(NOW, "test").unwrap();
    let history: Vec<(&str, i64)> = out["history"].as_array().unwrap().iter().map(|h| (h["item"]["title"].as_str().unwrap(), h["playedAt"].as_i64().unwrap())).collect();
    assert_eq!(history, vec![("Elsewhere", NOW - 500), ("Mine", NOW - 1000), ("Mine", NOW - 3000)]);
    assert!(!out.to_string().contains(PHONE));

    // A clear by the phone of its own plays; "everyone's" from another device: theirs before it, mine from the floor on.
    assert_eq!(library.mirror_drop_plays_from(PHONE, NOW - 900).unwrap(), 1);
    library.mirror_add_plays(&[phone(wire("Again", "E", None), NOW - 100)]).unwrap();
    library.mirror_drop_plays_before(NOW - 50, NOW - 2500).unwrap();
    assert!(library.mirrored_plays_at(0, 10).unwrap().is_empty());
    let left = library.mirror_own_plays(0, 100).unwrap();
    assert_eq!(left.iter().map(|p| p.s.title.as_str()).collect::<Vec<_>>(), vec!["Mine"], "the heard play after the floor went");
    library.mirror_drop_plays_before(NOW, 0).unwrap();
    assert!(library.mirror_own_plays(0, 100).unwrap().is_empty());
    assert_eq!(library.history_at(0, 10).unwrap().len(), 0);
}

// ------------------------------------------------------------------------------------------------ playlists

#[test]
fn only_plain_playlists_and_shared_mixes_are_offered_and_a_mirrored_one_is_written_in_full() {
    let mut library = Library::open_in_memory().unwrap();
    library.add_tracks([file_track("One", "A", "C:/m/1.flac", None), file_track("Two", "A", "C:/m/2.flac", None)]).unwrap();
    let (one, two) = (id_of(&library, "One"), id_of(&library, "Two"));
    let plain = library.create_playlist("Plain", NOW).unwrap();
    library.add_to_playlist(plain, &[one, two], NOW).unwrap();
    let liked = Rules::read(&json!({ "rules": [{ "field": "liked", "op": "is" }] })).unwrap();
    let smart = library.create_smart_playlist("Smart", &liked, NOW).unwrap();
    let (source, _) = library.follow_list("youtube:VLsome", "Followed list", &[one], NOW).unwrap();

    let offered = library.mirror_playlists().unwrap();
    assert_eq!(offered.iter().map(|p| (p.id, p.name.as_str(), p.songs)).collect::<Vec<_>>(), vec![(plain, "Plain", 2)]);
    assert!(library.mirror_playlist(smart).unwrap().is_none());
    assert!(library.mirror_playlist(source).unwrap().is_none());
    let v = library.mirror_playlist(plain).unwrap().unwrap();
    assert_eq!(v.items.iter().map(|s| s.title.as_str()).collect::<Vec<_>>(), vec!["One", "Two"]);

    // A playlist from another device: new here, with a repeat and a song the library lacks (held as a described row).
    let mid = "m_AAAAAAAAAAAAAAAA";
    let incoming = LocalVersion {
        name: "From the phone".into(),
        items: vec![wire("Two", "A", None), wire("Not Here", "Z", None), wire("Two", "A", None)],
        follow: None,
        ..LocalVersion::default()
    };
    let id = library.mirror_put_playlist(None, mid, &incoming).unwrap();
    let back = library.mirror_playlist(id).unwrap().unwrap();
    assert_eq!(back.name, "From the phone");
    assert_eq!(back.items.len(), 3);
    assert!(back.items.iter().zip(&incoming.items).all(|(a, b)| same_song(a, b)));
    assert_eq!(library.mirror_ids().unwrap(), BTreeMap::from([(mid.to_string(), id)]));
    let row_of_two = library.playlist_tracks_at(id, 0, 10).unwrap();
    assert_eq!(row_of_two[0].id, two);

    // Edited from there: renamed, a song gone, one moved; and a shared mix it follows.
    let edited = LocalVersion {
        name: "Renamed".into(),
        items: vec![wire("Not Here", "Z", None), wire("One", "A", None)],
        follow: Some(Follow { id: "s_mix".into(), version: 3 }),
        ..LocalVersion::default()
    };
    assert_eq!(library.mirror_put_playlist(Some(id), mid, &edited).unwrap(), id);
    let back = library.mirror_playlist(id).unwrap().unwrap();
    assert_eq!((back.name.as_str(), back.follow.clone()), ("Renamed", Some(Follow { id: "s_mix".into(), version: 3 })));
    assert_eq!(back.items.iter().map(|s| s.title.as_str()).collect::<Vec<_>>(), vec!["Not Here", "One"]);
    // Found by its mirror id when its id is gone; the playlists count stays.
    assert_eq!(library.mirror_put_playlist(Some(999), mid, &edited).unwrap(), id);
    assert_eq!(library.mirror_playlists().unwrap().len(), 2);
}

#[test]
fn a_file_s_playlist_the_account_brought_here_first_is_that_one_and_only_that_one() {
    let mut library = Library::open_in_memory().unwrap();
    let from_the_phone = |name: &str, titles: &[&str]| LocalVersion {
        name: name.into(),
        items: titles.iter().map(|t| wire(t, "A", None)).collect(),
        ..LocalVersion::default()
    };
    // The account's, and one made here that no account has.
    let gym = library.mirror_put_playlist(None, "m_AAAAAAAAAAAAAAAA", &from_the_phone("Gym", &["One", "Two"])).unwrap();
    let focus = library.mirror_put_playlist(None, "m_BBBBBBBBBBBBBBBB", &from_the_phone("Focus", &["One", "Two"])).unwrap();
    let own = library.create_playlist("Chill", NOW).unwrap();
    let one = id_of(&library, "One");
    library.add_to_playlist(own, &[one], NOW).unwrap();

    let list = |id: &str, name: &str, titles: &[&str]| Playlist {
        external_id: id.into(),
        name: name.into(),
        items: titles.iter().map(|t| Song { title: t.to_string(), artist: "A".into(), ..Song::default() }).collect(),
        ..Playlist::default()
    };
    let playlists = vec![
        list("spotify-37i9dQZF1E39vTG3GurFPW", "Gym", &["One", "Two"]), // the phone keeps this one from the account
        list("custom_1", "gym", &["Two", "One"]),                       // the account's, in another order
        list("custom_2", "Gym", &["One", "Two"]),                       // a second one like it on the phone
        list("custom_3", "Focus", &["One", "Three"]),                   // each has a song the other hasn't: another playlist
        list("custom_4", "Chill", &["One"]),                            // the one here never came through an account
    ];
    assert_eq!(library.playlists_here(&playlists).unwrap(), [false, true, false, false, false]);
    let file = Incoming { source: "web-library", playlists, ..Incoming::default() };
    let summary = library.import(&file).unwrap();
    assert_eq!((summary.playlists_added, summary.playlists_merged, summary.playlist_songs_added), (4, 1, 0));
    // It is still the account's, with its name and its songs as they were, and goes by the file's id too from now on.
    let rows = library.playlists().unwrap();
    let id = |id: i64| rows.iter().find(|p| p.id == id).unwrap().external_id.clone().unwrap();
    assert_eq!(id(gym), "custom_1");
    assert!(id(focus).starts_with("desk-") && id(own).starts_with("desk-"));
    let v = library.mirror_playlist(gym).unwrap().unwrap();
    assert_eq!((v.name.as_str(), v.items.iter().map(|s| s.title.as_str()).collect::<Vec<_>>()), ("Gym", vec!["One", "Two"]));
    assert_eq!(library.mirror_ids().unwrap().get("m_AAAAAAAAAAAAAAAA"), Some(&gym));
    // The same file again adds nothing.
    assert_eq!(library.playlists_here(&file.playlists).unwrap(), [true; 5]);
    let summary = library.import(&file).unwrap();
    assert_eq!((summary.playlists_added, summary.playlists_merged, summary.playlist_songs_added), (0, 5, 0));
}

#[test]
fn a_playlist_the_file_names_itself_is_never_given_to_another_of_the_file_s() {
    let mut library = Library::open_in_memory().unwrap();
    let version = LocalVersion { name: "Gym".into(), items: vec![wire("One", "A", None)], ..LocalVersion::default() };
    let gym = library.mirror_put_playlist(None, "m_AAAAAAAAAAAAAAAA", &version).unwrap();
    let id = library.playlists().unwrap()[0].external_id.clone().unwrap();
    let list = |id: &str| Playlist {
        external_id: id.into(),
        name: "Gym".into(),
        items: vec![Song { title: "One".into(), artist: "A".into(), ..Song::default() }],
        ..Playlist::default()
    };
    // Another computer's file: a playlist of that name of its own first, then the one here by its id.
    let file = Incoming { source: "web-library", playlists: vec![list("desk-1-1"), list(&id)], ..Incoming::default() };
    assert_eq!(library.playlists_here(&file.playlists).unwrap(), [false, true]);
    let summary = library.import(&file).unwrap();
    assert_eq!((summary.playlists_added, summary.playlists_merged), (1, 1));
    let rows = library.playlists().unwrap();
    assert_eq!(rows.iter().find(|p| p.id == gym).unwrap().external_id.as_deref(), Some(id.as_str()));
}

// ------------------------------------------------------------------------------------------------ the record

fn song(t: &str) -> MSong {
    wire(t, "A", None)
}

fn full_record(map: BTreeMap<String, i64>) -> Record {
    let at = |w: i64| Hlc(w, 0, "d_computercompute".into());
    let mut r = Record::new("s_space");
    r.seen = 12;
    r.snap_upto = 4;
    r.log_bytes = 999;
    let ops = vec![
        MirrorOp::Like { s: song("L1"), on: true, at: at(1), liked_on: Some(Origins::STASH.with(Origins::SPOTIFY)) },
        MirrorOp::Like { s: song("L2"), on: false, at: at(2), liked_on: None },
        MirrorOp::Like { s: song("L3"), on: true, at: at(2), liked_on: Some(Origins::NONE) },
        MirrorOp::Like { s: song("L4"), on: true, at: at(2), liked_on: None },
        MirrorOp::Play { s: song("P1"), played_at: 50 },
        MirrorOp::Play { s: song("P2"), played_at: 60 },
        MirrorOp::Pl(PlOp { id: "m_AAAAAAAAAAAAAAAA".into(), at: at(3), parent: None, name: "Road".into(), items: Some(vec![song("P1")]), follow: None, ro: false }),
        MirrorOp::Pl(PlOp { id: "m_BBBBBBBBBBBBBBBB".into(), at: at(4), parent: None, name: "Gone".into(), items: None, follow: None, ro: false }),
        MirrorOp::Joined { kind: Kind::Likes, since: 3 },
    ];
    r.view = apply_batch(&r.view, PHONE, 7, &ops, true);
    r.config = Some(MirrorConfig::off(at(9)));
    r.config_server_at = 77;
    r.last = Some(at(10));
    r.joined.insert(Kind::Likes, 3);
    r.joined.insert(Kind::Plays, 0);
    r.base_likes = vec![
        LikeRec::new(song("L1"), true, at(1), Some(Origins::STASH.with(Origins::SPOTIFY))),
        LikeRec::new(song("L3"), true, at(2), Some(Origins::NONE)),
        LikeRec::new(song("L4"), true, at(2), None),
    ];
    r.likes_upto = 9;
    r.base_plays.floor = 40;
    r.base_plays.ids.insert("p1|a|50".into());
    r.base_plays.cleared_before = 5;
    r.base_plays.covered_from = 40;
    let bp = BasePl { name: "Road".into(), items: Some(vec![song("P1")]), follow: Some(Follow { id: "s_x".into(), version: 2 }), ro: false, at: at(3), hash: "h_x".into() };
    r.base_playlists.insert("m_AAAAAAAAAAAAAAAA".into(), bp.clone());
    r.past_playlists.insert("m_AAAAAAAAAAAAAAAA".into(), vec![BasePl { items: None, ..bp }]);
    r.question = Some(LikesQuestion { one_way: false, here: 3, there: 4, both: 1, combined: 6, since: 3, changed_since_answer: true });
    r.answer = Some(LikesAnswer { since: 3, choice: Choice::Theirs, here: 3, there: 4, both: 1 });
    r.marks = vec![(Kind::Plays, 0)];
    r.waiting = true;
    r.account = true;
    r.new_ones_from = Some(123);
    r.map = map;
    r.clear_mark = 8;
    r.gaps = vec![2, 3];
    r.last_run_at = 1;
    r.last_result = Some("ok".into());
    r.last_push_at = 2;
    r.everywhere.insert("m_BBBBBBBBBBBBBBBB".into(), at(11));
    r.let_go.insert("m_CCCCCCCCCCCCCCCC".into());
    r.held_removals = 250;
    r
}

#[test]
fn the_record_is_kept_in_the_library_file_whole_and_only_what_changed_is_written() {
    let dir = scratch("record");
    let db = dir.join("library.db");
    let mut library = Library::open(&db).unwrap();
    let road = library.create_playlist("Road", NOW).unwrap();
    let other = library.create_playlist("Other", NOW).unwrap();
    let mut saved = Saved::default();
    assert!(library.mirror_load(&mut saved).unwrap().is_none());

    let r = full_record(BTreeMap::from([("m_AAAAAAAAAAAAAAAA".to_string(), road)]));
    library.mirror_save(&mut saved, &r).unwrap();
    let mut again = Saved::default();
    let back = library.mirror_load(&mut again).unwrap().unwrap();
    assert_eq!(back, r);
    assert_eq!(library.mirror_space().unwrap().as_deref(), Some("s_space"));

    // One more play in the view, a like flipped, the playlist's id on another playlist: written, and read back so.
    let mut next = back.clone();
    next.view = apply_batch(&next.view, PHONE, 13, &[MirrorOp::Play { s: song("P3"), played_at: 70 }], true);
    next.base_likes[0] = LikeRec::new(next.base_likes[0].s.clone(), false, next.base_likes[0].at.clone(), None);
    next.map = BTreeMap::from([("m_AAAAAAAAAAAAAAAA".to_string(), other)]);
    library.mirror_save(&mut again, &next).unwrap();
    let back = library.mirror_load(&mut Saved::default()).unwrap().unwrap();
    assert_eq!(back, next);
    assert_eq!(back.view.plays.iter().map(|p: &ViewPlay| p.s.title.as_str()).collect::<Vec<_>>(), vec!["P3", "P2", "P1"]);
    assert_eq!(library.mirror_ids().unwrap(), BTreeMap::from([("m_AAAAAAAAAAAAAAAA".to_string(), other)]));

    // Fewer records: the rows past them go.
    let mut fewer = back.clone();
    fewer.view.likes.truncate(1);
    fewer.base_playlists.clear();
    fewer.past_playlists.clear();
    library.mirror_save(&mut again, &fewer).unwrap();
    let back = library.mirror_load(&mut Saved::default()).unwrap().unwrap();
    assert_eq!(back.view.likes.len(), 1);
    assert_eq!(back, fewer);
    let _: &ViewLike = &back.view.likes[0];

    // A delete for every device: its intent and the delete in one transaction.
    let mut intent = back.clone();
    intent.everywhere.insert("m_AAAAAAAAAAAAAAAA".into(), Hlc(99, 0, "d_computercompute".into()));
    intent.map.clear();
    assert!(library.mirror_save_deleting(&mut again, &intent, Some(other)).unwrap());
    assert!(library.mirror_playlist(other).unwrap().is_none());
    assert!(library.mirror_load(&mut Saved::default()).unwrap().unwrap().everywhere.contains_key("m_AAAAAAAAAAAAAAAA"));

    // Never in the library file's export.
    let out: Value = library.export(NOW, "test").unwrap();
    let text = out.to_string();
    assert!(!text.contains("m_AAAAAAAAAAAAAAAA") && !text.contains("s_space") && !text.contains("mirror"));

    // A copy of the library carries the state it was made with; forgetting clears the state and every mirror id.
    let copy = dir.join("library.copy.db");
    {
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute("VACUUM INTO ?1", [copy.to_string_lossy()]).unwrap();
    }
    library.mirror_save(&mut again, &full_record(BTreeMap::from([("m_AAAAAAAAAAAAAAAA".to_string(), road)]))).unwrap();
    library.mirror_clear(&mut again).unwrap();
    assert!(library.mirror_load(&mut Saved::default()).unwrap().is_none());
    assert!(library.mirror_ids().unwrap().is_empty());
    let restored = Library::open(&copy).unwrap();
    assert_eq!(restored.mirror_load(&mut Saved::default()).unwrap().unwrap(), intent);
}

#[test]
fn a_record_this_build_does_not_read_starts_over() {
    let dir = scratch("newer");
    let db = dir.join("library.db");
    let mut library = Library::open(&db).unwrap();
    let mut saved = Saved::default();
    library.mirror_save(&mut saved, &full_record(BTreeMap::new())).unwrap();
    assert!(library.mirror_load(&mut saved).unwrap().is_some());
    // A newer build's record: not read (the mirror then starts again with a first merge, which is safe).
    rusqlite::Connection::open(&db).unwrap().execute("UPDATE mirror_state SET value = '2' WHERE key = 'v'", []).unwrap();
    assert!(library.mirror_load(&mut saved).unwrap().is_none());
}

#[test]
fn a_mapped_playlist_whose_row_id_a_later_playlist_took_is_gone_never_that_playlist() {
    let dir = scratch("reused");
    let db = dir.join("library.db");
    let mut library = Library::open(&db).unwrap();
    let road = library.create_playlist("Road", NOW).unwrap();
    let gone = library.create_playlist("Gone", NOW).unwrap();
    let mut saved = Saved::default();
    let mut r = full_record(BTreeMap::from([("m_AAAAAAAAAAAAAAAA".to_string(), road), ("m_BBBBBBBBBBBBBBBB".to_string(), gone)]));
    r.everywhere.insert("m_BBBBBBBBBBBBBBBB".into(), Hlc(99, 0, "d_computercompute".into()));
    r.base_playlists.insert("m_BBBBBBBBBBBBBBBB".into(), r.base_playlists["m_AAAAAAAAAAAAAAAA"].clone());
    library.mirror_save(&mut saved, &r).unwrap();
    // Both rows go behind the mirror's back (as a build before this fix left them: the record still names them), and two
    // playlists made later take their ids.
    {
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute_batch("DELETE FROM playlists;").unwrap();
    }
    assert_eq!(library.create_playlist("New", NOW).unwrap(), road);
    assert_eq!(library.create_playlist("Newer", NOW).unwrap(), gone);
    let back = library.mirror_load(&mut Saved::default()).unwrap().unwrap();
    // Neither is read as the mirrored playlist: the one with no choice made is let go (no base), the one deleted on every
    // device keeps its base so the delete still goes.
    assert!(back.map.is_empty(), "{:?}", back.map);
    assert!(back.let_go.contains("m_AAAAAAAAAAAAAAAA") && !back.base_playlists.contains_key("m_AAAAAAAAAAAAAAAA"));
    assert!(!back.let_go.contains("m_BBBBBBBBBBBBBBBB") && back.base_playlists.contains_key("m_BBBBBBBBBBBBBBBB"));
    assert!(back.everywhere.contains_key("m_BBBBBBBBBBBBBBBB"));
}

#[test]
fn a_mirrored_playlist_written_from_elsewhere_keeps_the_rows_the_mirror_doesn_t_carry() {
    use stash_core::link::mirror::wire::MAX_PL_ITEMS;
    use stash_core::scan::UNKNOWN_ARTIST;
    let mut library = Library::open_in_memory().unwrap();
    library
        .add_tracks([
            file_track("One", "A", "C:/m/1.flac", None),
            file_track("untitled 07", UNKNOWN_ARTIST, "C:/m/7.flac", None),
            file_track("Two", "A", "C:/m/2.flac", None),
            file_track("untitled 08", UNKNOWN_ARTIST, "C:/m/8.flac", None),
        ])
        .unwrap();
    let (one, two) = (id_of(&library, "One"), id_of(&library, "Two"));
    let (seven, eight) = (id_of(&library, "untitled 07"), id_of(&library, "untitled 08"));
    let pl = library.create_playlist("Road", NOW).unwrap();
    library.add_to_playlist(pl, &[eight, one, seven, two], NOW).unwrap();
    let v = library.mirror_playlist(pl).unwrap().unwrap();
    assert_eq!(v.items.iter().map(|s| s.title.as_str()).collect::<Vec<_>>(), vec!["One", "Two"]);
    assert_eq!((v.held, v.over_cap), (2, false));

    // Another device's version (a song added between, the order turned): the files with no tags stay, each after the song it
    // followed, or first.
    let theirs = LocalVersion { name: "Road".into(), items: vec![wire("Two", "A", None), wire("New", "Z", None), wire("One", "A", None)], ..LocalVersion::default() };
    library.mirror_put_playlist(Some(pl), "m_AAAAAAAAAAAAAAAA", &theirs).unwrap();
    let rows: Vec<String> = library.playlist_tracks_at(pl, 0, 10).unwrap().into_iter().map(|t| t.title).collect();
    assert_eq!(rows, vec!["untitled 08", "Two", "New", "One", "untitled 07"]);
    // The song a file followed gone: after the nearest one before it still in, else first.
    let fewer = LocalVersion { name: "Road".into(), items: vec![wire("Two", "A", None), wire("New", "Z", None)], ..LocalVersion::default() };
    library.mirror_put_playlist(Some(pl), "m_AAAAAAAAAAAAAAAA", &fewer).unwrap();
    let rows: Vec<String> = library.playlist_tracks_at(pl, 0, 10).unwrap().into_iter().map(|t| t.title).collect();
    assert_eq!(rows, vec!["untitled 08", "Two", "New", "untitled 07"]);

    // Longer than the mirror carries: the songs past the cap are held, and stay when a version from elsewhere is written.
    let many: Vec<NewTrack> = (0..MAX_PL_ITEMS + 3).map(|i| file_track(&format!("Song {i:05}"), "B", &format!("C:/m/b{i}.flac"), None)).collect();
    library.add_tracks(many).unwrap();
    let ids: Vec<i64> = library.tracks_at(0, MAX_PL_ITEMS + 100).unwrap().into_iter().filter(|t| t.artist == "B").map(|t| t.id).collect();
    assert_eq!(ids.len(), MAX_PL_ITEMS + 3);
    let long = library.create_playlist("Long", NOW).unwrap();
    library.add_to_playlist(long, &ids, NOW).unwrap();
    let v = library.mirror_playlist(long).unwrap().unwrap();
    assert_eq!((v.items.len(), v.held, v.over_cap), (MAX_PL_ITEMS, 3, true));
    let mut cut = v.items.clone();
    cut.remove(0);
    library.mirror_put_playlist(Some(long), "m_BBBBBBBBBBBBBBBB", &LocalVersion { name: "Long".into(), items: cut, ..LocalVersion::default() }).unwrap();
    let rows = library.playlist_tracks_at(long, 0, MAX_PL_ITEMS + 10).unwrap();
    assert_eq!(rows.len(), MAX_PL_ITEMS + 2, "only the song taken off went");
    assert_eq!(rows.last().unwrap().id, *ids.last().unwrap());
}

#[test]
fn a_row_the_mirror_doesn_t_carry_stays_after_the_copy_of_a_song_it_followed() {
    use stash_core::scan::UNKNOWN_ARTIST;
    let mut library = Library::open_in_memory().unwrap();
    library
        .add_tracks([
            file_track("One", "A", "C:/m/1.flac", None),
            file_track("Two", "A", "C:/m/2.flac", None),
            file_track("untitled 07", UNKNOWN_ARTIST, "C:/m/7.flac", None),
        ])
        .unwrap();
    let (one, two, seven) = (id_of(&library, "One"), id_of(&library, "Two"), id_of(&library, "untitled 07"));
    let pl = library.create_playlist("Road", NOW).unwrap();
    library.add_to_playlist(pl, &[one, two, seven], NOW).unwrap();
    // A version from elsewhere holds One twice; the file with no tags is then moved after the second copy.
    let twice = LocalVersion { name: "Road".into(), items: vec![wire("One", "A", None), wire("Two", "A", None), wire("One", "A", None)], ..LocalVersion::default() };
    library.mirror_put_playlist(Some(pl), "m_AAAAAAAAAAAAAAAA", &twice).unwrap();
    let rows = |library: &Library| -> Vec<String> { library.playlist_tracks_at(pl, 0, 10).unwrap().into_iter().map(|t| t.title).collect() };
    assert_eq!(rows(&library), vec!["One", "Two", "untitled 07", "One"]);
    library.move_in_playlist(pl, 2, 3, NOW).unwrap();
    assert_eq!(rows(&library), vec!["One", "Two", "One", "untitled 07"]);
    // Another version arrives (a song added at the end): the file stays after the second One, not the first.
    let more = LocalVersion {
        name: "Road".into(),
        items: vec![wire("One", "A", None), wire("Two", "A", None), wire("One", "A", None), wire("New", "Z", None)],
        ..LocalVersion::default()
    };
    library.mirror_put_playlist(Some(pl), "m_AAAAAAAAAAAAAAAA", &more).unwrap();
    assert_eq!(rows(&library), vec!["One", "Two", "One", "untitled 07", "New"]);
}

#[test]
fn v30_drops_the_mirrored_plays_that_are_this_computer_s_own_once() {
    let db = scratch("v30").join("library.db");
    {
        let mut library = Library::open(&db).unwrap();
        library.add_tracks([file_track("Mine", "A", "C:/m/mine.flac", None)]).unwrap();
        let mine = id_of(&library, "Mine");
        library.record_play(mine, NOW - 3000).unwrap();
        let heard = Heard {
            source: "youtube".into(),
            track: "yt-heard".into(),
            title: "Heard Here".into(),
            artist: "C".into(),
            album: None,
            duration_ms: Some(1000),
            art: None,
            played_at_ms: NOW - 2000,
        };
        library.record_heard(&heard).unwrap();
    }
    // As a build before the mirror skipped them left it: this computer's own two plays back as an earlier device id's, and
    // one that is really another device's.
    let conn = rusqlite::Connection::open(&db).unwrap();
    for (title, artist, at) in [("Mine", "A", NOW - 3000), ("Heard Here", "C", NOW - 2000), ("Elsewhere", "D", NOW - 500)] {
        conn.execute(
            "INSERT INTO mirror_plays(words_key, played_at_ms, device, title, artist, song) VALUES (?1, ?2, ?3, ?4, ?5, '{}')",
            rusqlite::params![words_key(title, artist), at, PHONE, title, artist],
        )
        .unwrap();
    }
    conn.execute_batch("DROP TABLE playlist_covers; ALTER TABLE tracks DROP COLUMN liked_on;").unwrap();
    conn.pragma_update(None, "user_version", 29).unwrap();
    drop(conn);

    let library = Library::open(&db).unwrap();
    let m = library.mirrored_plays_at(0, 10).unwrap();
    assert_eq!(m.iter().map(|p| p.title.as_str()).collect::<Vec<_>>(), vec!["Elsewhere"]);
    assert_eq!(library.library_stats(10).unwrap().totals.plays, 3, "each play once");
    // Once: the library is at the new version, and a safety copy of it as it was (version 29, plays and all) sits beside it.
    let version: i64 = rusqlite::Connection::open(&db).unwrap().query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
    assert_eq!(version, stash_core::db::SCHEMA_VERSION);
    let copy = stash_core::db::safety_copy_of(&db, stash_core::db::SCHEMA_VERSION);
    assert!(copy.exists());
}

#[test]
fn a_library_one_version_behind_gets_a_safety_copy_with_its_data_and_only_two_are_kept() {
    let dir = scratch("v30-copy");
    let db = dir.join("library.db");
    {
        let mut library = Library::open(&db).unwrap();
        library.add_tracks([file_track("Kept", "A", "C:/m/kept.flac", None)]).unwrap();
    }
    // A library at version 30: the covers table is not there yet.
    let conn = rusqlite::Connection::open(&db).unwrap();
    conn.execute_batch("DROP TABLE playlist_covers; ALTER TABLE tracks DROP COLUMN liked_on; PRAGMA user_version = 30;").unwrap();
    drop(conn);
    // Older copies from earlier migrations.
    for v in [27, 28, 29] {
        std::fs::write(dir.join(format!("library.before-v{v}.db")), b"old").unwrap();
    }
    Library::open(&db).unwrap();
    let copy = stash_core::db::safety_copy_of(&db, stash_core::db::SCHEMA_VERSION);
    assert!(copy.ends_with("library.before-v32.db"));
    let old = rusqlite::Connection::open(&copy).unwrap();
    let (version, tracks): (i64, i64) =
        old.query_row("SELECT (SELECT user_version FROM pragma_user_version), (SELECT COUNT(*) FROM tracks)", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert_eq!((version, tracks), (30, 1), "the library as it was, data intact");
    let left: Vec<bool> = [27, 28, 29, 32].iter().map(|v| dir.join(format!("library.before-v{v}.db")).exists()).collect();
    assert_eq!(left, vec![false, false, true, true], "the newest two are kept");
}

#[test]
fn a_v31_library_keeps_every_like_with_its_origins_unknown() {
    let dir = scratch("v31-likes");
    let db = dir.join("library.db");
    {
        let mut library = Library::open(&db).unwrap();
        library
            .add_tracks([
                file_track("Liked One", "A", "C:/m/l1.flac", None),
                file_track("Liked Two", "A", "C:/m/l2.flac", None),
                file_track("Not Liked", "A", "C:/m/n.flac", None),
            ])
            .unwrap();
    }
    // As a build before origins left it: version 31, no `liked_on`, two likes with their times.
    let conn = rusqlite::Connection::open(&db).unwrap();
    conn.execute_batch(
        "ALTER TABLE tracks DROP COLUMN liked_on;
         UPDATE tracks SET liked_at_ms = 111 WHERE title = 'Liked One';
         UPDATE tracks SET liked_at_ms = 222 WHERE title = 'Liked Two';
         PRAGMA user_version = 31;",
    )
    .unwrap();
    drop(conn);

    let library = Library::open(&db).unwrap();
    let conn = rusqlite::Connection::open(&db).unwrap();
    let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
    assert_eq!(version, 32);
    let rows: Vec<(String, Option<i64>, Option<i64>)> = conn
        .prepare("SELECT title, liked_at_ms, liked_on FROM tracks ORDER BY title")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    // Every like kept, its time too; where it was made is unknown (NULL), as is a track's not liked.
    assert_eq!(
        rows,
        vec![
            ("Liked One".to_string(), Some(111), None),
            ("Liked Two".to_string(), Some(222), None),
            ("Not Liked".to_string(), None, None),
        ]
    );
    // Unknown counts as made in Stash: both are hearted, and both are what the mirror sends, unknown.
    let liked = library.liked_at(0, 10).unwrap();
    assert_eq!(liked.len(), 2);
    assert!(liked.iter().all(|r| r.liked && r.liked_on.is_none()));
    // The safety copy is the library as it was: version 31, both likes.
    let copy = stash_core::db::safety_copy_of(&db, stash_core::db::SCHEMA_VERSION);
    assert!(copy.ends_with("library.before-v32.db"));
    let old = rusqlite::Connection::open(&copy).unwrap();
    let (version, likes): (i64, i64) = old
        .query_row(
            "SELECT (SELECT user_version FROM pragma_user_version), (SELECT COUNT(*) FROM tracks WHERE liked_at_ms IS NOT NULL)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!((version, likes), (31, 2));
}
