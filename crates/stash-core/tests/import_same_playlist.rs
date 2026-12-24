//! Which playlist here each of a file's is (stash-core `import/same_playlist.rs`), on scratch libraries: whoever signed in to
//! their Stash account before bringing the phone's library in gets no playlist twice, and no playlist gets another's songs.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::PathBuf;

use serde_json::json;
use stash_core::import::{Incoming, Playlist, Song, Summary, web_library};
use stash_core::link::mirror::clock::Hlc;
use stash_core::link::mirror::library::LocalVersion;
use stash_core::link::mirror::merge::{Follow, PlayRec};
use stash_core::link::mirror::record::{Record, Saved};
use stash_core::link::mirror::song::{MSong, song_in};
use stash_core::link::mirror::wire::MirrorConfig;
use stash_core::lists::Heard;
use stash_core::scan::UNKNOWN_ARTIST;
use stash_core::smart::Rules;
use stash_core::{Library, NewTrack, Origin};

/// To the millisecond, as the phone keeps when a playlist was made.
const NOW: i64 = 1_700_000_000_007;
/// When every playlist of a phone was made that had it before the app kept that: the second it was updated.
const OLD: i64 = 1_700_000_000_000;
const M1: &str = "m_AAAAAAAAAAAAAAAA";
const M2: &str = "m_BBBBBBBBBBBBBBBB";
/// A playlist of Spotify's and one of YouTube's, as the phone calls them by cable.
const ROAD: &str = "spotify-5abcDEFghijKLMnopQRSt1";
const TUBE: &str = "youtube-PLabcdefghijklmnopqrstu0000005";
/// Lists that change by themselves, as the phone calls them by cable: Discover Weekly, a Daily Mix, a chart, a mix of YouTube Music's, one
/// of SoundCloud's by its id and one whose id is too long, a Stash Mix.
const MIXES: [&str; 7] = [
    "spotify-37i9dQZEVXcJZyENOWUFo7",
    "spotify-37i9dQZF1E39vTG3GurFPW",
    "spotify-37i9dQZF1DXcBWIGoYBM5M",
    "youtube-RDTMAK5uy_kset8DisdE7LSD4TNjEVvrKRTmG7a56sY",
    "soundcloud-mix_42_weekly",
    "soundcloud-h0123456789abcdef0123456789abcdef",
    "stash-mix-daily-discover",
];

fn wire(title: &str) -> MSong {
    song_in(&json!({ "title": title, "artist": "The Band", "durationMs": 200_000 }), NOW).unwrap()
}

fn song(title: &str) -> Song {
    Song { title: title.into(), artist: "The Band".into(), ..Song::default() }
}

/// A playlist as the account has it, here through the mirror (`id`: one here already, that the account has now). Its row.
fn from_account(library: &mut Library, id: Option<i64>, mirror_id: &str, name: &str, titles: &[&str]) -> i64 {
    let version = LocalVersion { name: name.into(), items: titles.iter().map(|t| wire(t)).collect(), ..LocalVersion::default() };
    library.mirror_put_playlist(id, mirror_id, &version).unwrap()
}

fn list(id: &str, name: &str, titles: &[&str]) -> Playlist {
    Playlist { external_id: id.into(), name: name.into(), items: titles.iter().map(|t| song(t)).collect(), ..Playlist::default() }
}

/// `list`, made on its phone at `made_at` and last changed there at `changed_at`.
fn at(made_at: i64, changed_at: i64, list: Playlist) -> Playlist {
    Playlist { created_at_ms: Some(made_at), updated_at_ms: Some(changed_at), ..list }
}

/// `list`, made on its phone at `made` and not changed since.
fn made(made: i64, list: Playlist) -> Playlist {
    at(made, made, list)
}

/// A file the phone's app wrote.
fn file(playlists: &[Playlist]) -> Incoming {
    Incoming { generator: Some("Stash for Android 0.9.128".into()), ..web_file(playlists) }
}

/// A file the web player wrote: it names no writer.
fn web_file(playlists: &[Playlist]) -> Incoming {
    Incoming { source: "web-library", playlists: playlists.to_vec(), ..Incoming::default() }
}

/// Imports a file; the playlists made and the songs added to those that were here.
fn import_file(library: &mut Library, file: &Incoming) -> (usize, usize) {
    let Summary { playlists_added, playlist_songs_added, .. } = library.import(file).unwrap();
    (playlists_added, playlist_songs_added)
}

/// Imports a file of the phone's with these.
fn import(library: &mut Library, playlists: &[Playlist]) -> (usize, usize) {
    import_file(library, &file(playlists))
}

/// Imports a file of the web player's with these.
fn import_web(library: &mut Library, playlists: &[Playlist]) -> (usize, usize) {
    import_file(library, &web_file(playlists))
}

/// Takes these by cable, those with the ids `kept` kept by a service on the phone; the playlists made and how many are here now.
fn cable(library: &mut Library, sent: &[Playlist], kept: &[&str]) -> (usize, usize) {
    let kept: HashSet<String> = kept.iter().map(|id| id.to_string()).collect();
    let made = library.import_mirroring(&file(sent), &kept, sent).unwrap().playlists_added;
    (made, library.playlists().unwrap().len())
}

/// This computer's playlist `id` is in the account from here on, as `mirror_id`.
fn to_account(library: &mut Library, id: i64, mirror_id: &str) {
    let mut record = Record::new("s_space");
    record.map = BTreeMap::from([(mirror_id.to_string(), id)]);
    library.mirror_save(&mut Saved::default(), &record).unwrap();
}

/// [`to_account`], and it was this computer that put it there.
fn to_account_from_here(library: &mut Library, id: i64, mirror_id: &str) {
    let mut record = Record::new("s_space");
    (record.map, record.mine) = (BTreeMap::from([(mirror_id.to_string(), id)]), BTreeSet::from([mirror_id.to_string()]));
    library.mirror_save(&mut Saved::default(), &record).unwrap();
}

/// The account's settings say that these playlists of it are copies another computer made of these lists of the phone's.
fn copies(library: &mut Library, of: &[(&str, &str)]) {
    let mut record = Record::new("s_space");
    let mut config = MirrorConfig::off(Hlc(9, 0, "d_computercompute".into()));
    config.ids = of.iter().map(|(mid, _)| mid.to_string()).collect();
    config.from = of.iter().map(|(mid, list)| (mid.to_string(), list.to_string())).collect::<BTreeMap<_, _>>();
    record.config = Some(config);
    record.map = library.mirror_ids().unwrap();
    library.mirror_save(&mut Saved::default(), &record).unwrap();
}

/// Every playlist here, in order: its name and its songs.
fn lists(library: &Library) -> Vec<(String, Vec<String>)> {
    let rows = library.playlists().unwrap();
    rows.into_iter().map(|p| (p.name, titles_of(library, p.id))).collect()
}

fn titles_of(library: &Library, id: i64) -> Vec<String> {
    library.playlist_tracks_at(id, 0, 100).unwrap().into_iter().map(|t| t.title).collect()
}

fn external_id(library: &Library, id: i64) -> String {
    library.playlists().unwrap().into_iter().find(|p| p.id == id).unwrap().external_id.unwrap()
}

fn strings(titles: &[&str]) -> Vec<String> {
    titles.iter().map(|t| t.to_string()).collect()
}

/// The only playlist here.
fn only(library: &Library) -> i64 {
    let rows = library.playlists().unwrap();
    assert_eq!(rows.len(), 1);
    rows[0].id
}

/// A computer that the phone's file with these came in on.
fn computer(sent: &[Playlist]) -> Library {
    let mut library = Library::open_in_memory().unwrap();
    import(&mut library, sent);
    library
}

/// A library in a folder of its own for the test `what`, and its file.
fn on_disk(what: &str) -> (Library, PathBuf) {
    let dir = std::env::temp_dir().join(format!("stash-same-playlist-{what}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("library.db");
    (Library::open(&path).unwrap(), path)
}

/// [`computer`] when it ran beta 3, which didn't keep how a file had its playlists.
fn beta_3_computer(what: &str, sent: &[Playlist]) -> Library {
    let (mut library, path) = on_disk(what);
    import(&mut library, sent);
    rusqlite::Connection::open(path).unwrap().execute_batch("UPDATE playlists SET source_checked_ms = NULL").unwrap();
    library
}

/// Takes one list of a service's by cable: Road trip, with these songs on the phone.
fn road(library: &mut Library, songs: &[&str]) {
    cable(library, &[list(ROAD, "Road trip", songs)], &[ROAD]);
}

/// [`road`] when only `come` of its songs are downloaded, and so come in.
fn road_downloaded(library: &mut Library, songs: &[&str], come: &[&str]) {
    let [all, some] = [songs, come].map(|songs| [list(ROAD, "Road trip", songs)]);
    library.import_mirroring(&file(&some), &HashSet::from([ROAD.to_string()]), &all).unwrap();
}

/// A computer that a cable brought [`road`] to with Alpha and Beta, and the listener's Mine in it.
fn road_with_mine() -> (Library, i64) {
    let mut library = Library::open_in_memory().unwrap();
    road(&mut library, &["Alpha", "Beta"]);
    let id = only(&library);
    put_in(&mut library, id, "Mine");
    (library, id)
}

/// The listener puts a song into playlist `id` here.
fn put_in(library: &mut Library, id: i64, title: &str) {
    let rows = library.adopt_songs(&[song(title)]).unwrap();
    library.add_to_playlist(id, &rows, NOW + 100).unwrap();
}

/// A file of the listener's here, with this ISRC in its tags. Its row.
fn add_file(library: &mut Library, title: &str, artist: &str, isrc: Option<&str>) -> i64 {
    let file = NewTrack {
        title: title.into(),
        artist: artist.into(),
        album_artist: None,
        album: None,
        year: None,
        disc_no: 1,
        track_no: 0,
        duration_ms: 200_000,
        isrc: isrc.map(String::from),
        origin: Origin::File,
        addon_id: None,
        locator: format!("C:/m/{title}.flac"),
        codec: Some("flac".into()),
        sample_rate: Some(44_100),
        bit_depth: Some(16),
        added_at: 1_700_000_000,
        file_size: Some(1),
        file_mtime: Some(1),
    };
    library.add_tracks([file]).unwrap();
    library.tracks_at(0, 100).unwrap().into_iter().map(|t| t.id).max().unwrap()
}

/// The listener puts a file with no tags into playlist `id` here.
fn put_in_untagged(library: &mut Library, id: i64, title: &str) {
    let row = add_file(library, title, UNKNOWN_ARTIST, None);
    library.add_to_playlist(id, &[row], NOW + 100).unwrap();
}

/// `list` as a shared mix someone else owns.
fn mix(follow_id: &str, list: Playlist) -> Playlist {
    Playlist { follow_id: Some(follow_id.into()), follow_version: Some(1), ..list }
}

#[test]
fn whoever_signed_in_first_gets_no_playlist_twice_by_file_or_by_cable_in_either_order() {
    let night: &[&str] = &["Alpha", "Beta", "Gamma"];
    let sent = |ids: [&str; 3]| [("Night drive", night), ("gym", &["Delta"]), ("New", &[])].iter().zip(ids).zip(NOW..).map(|(((name, songs), id), at)| made(at, list(id, name, songs))).collect::<Vec<_>>();
    let (by_file, by_cable) = (sent(["app-1", "app-2", "app-3"]), sent(["custom_1", "custom_2", "custom_3"]));
    for order in [[&by_file, &by_cable, &by_file, &by_cable], [&by_cable, &by_file, &by_cable, &by_file]] {
        let mut library = Library::open_in_memory().unwrap();
        let first = from_account(&mut library, None, M1, "Night drive", night);
        from_account(&mut library, None, M2, "Gym", &["Delta"]);
        from_account(&mut library, None, "m_CCCCCCCCCCCCCCCC", "New", &[]);
        let before = lists(&library);
        for send in order {
            assert_eq!(library.playlists_here(send, &HashSet::new()).unwrap().len(), 3);
            assert_eq!(import(&mut library, send), (0, 0));
        }
        assert_eq!(lists(&library), before);
        // It keeps the id that this computer's own files have for it, and the account's.
        assert!(external_id(&library, first).starts_with("desk-"));
        assert_eq!(library.mirror_ids().unwrap()[M1], first);
        // Signed out, both still know it by when it was made: with every song another, and by another name.
        library.mirror_clear(&mut Saved::default()).unwrap();
        for (id, name, songs, more) in [("app-1", "Night drive", ["One", "Two", "Three", "Four"], 4), ("custom_1", "Nights", ["One", "Two", "Three", "Alpha"], 0)] {
            assert_eq!(import(&mut library, &[made(NOW, list(id, name, &songs))]), (0, more));
        }
    }
}

#[test]
fn a_playlist_that_changed_meanwhile_is_still_the_account_s_and_another_of_its_name_is_not() {
    let mut library = Library::open_in_memory().unwrap();
    let night = from_account(&mut library, None, M1, "Night drive", &["Alpha", "Beta", "Gamma"]);
    let chill = from_account(&mut library, None, M2, "Chill", &["Eta"]);
    let own = library.create_playlist("Focus", NOW).unwrap(); // in no account
    let sent = [
        list("app-1", "Night drive", &["Beta", "Gamma", "Delta"]), // one song less and one more by now, half of the four in both
        list("app-2", "Chill", &["Iota"]),                         // another playlist of that name
        list("app-3", "Focus", &["Zeta"]),                         // the one here never came through an account
    ];
    assert_eq!(import(&mut library, &sent), (2, 1));
    assert_eq!(titles_of(&library, night), ["Alpha", "Beta", "Gamma", "Delta"]);
    assert_eq!((titles_of(&library, chill), titles_of(&library, own)), (vec!["Eta".to_string()], Vec::new()));
    // A short one that only grew: by cable, which says which lists a service keeps. A file's may be a service's of that name.
    for (id, made_now) in [("custom_2", 0), ("app-2", 1)] {
        let mut library = Library::open_in_memory().unwrap();
        from_account(&mut library, None, M2, "Chill", &["Eta"]);
        assert_eq!(import(&mut library, &[list(id, "Chill", &["Eta", "Iota", "Kappa"])]).0, made_now);
    }
}

#[test]
fn a_library_that_has_its_playlists_twice_gets_no_third_copy() {
    // As beta 3 left it: the account's, and the one the phone's library brought in after it, renamed and sent on.
    for (first_id, sends) in [
        ("custom_1", [["custom_1", "custom_sync_m_BBBBBBBBBBBBBBBB"], ["app-5", "app-12"]]),
        ("app-5", [["app-5", "app-12"], ["custom_1", "custom_sync_m_BBBBBBBBBBBBBBBB"]]),
    ] {
        let mut library = Library::open_in_memory().unwrap();
        let songs: &[&str] = &["Alpha", "Beta", "Gamma"];
        assert_eq!(import(&mut library, &[made(NOW, list(first_id, "Night drive", songs))]), (1, 0));
        let second = library.playlists().unwrap()[0].id;
        from_account(&mut library, Some(second), M2, "Night drive (computer)", songs);
        let first = from_account(&mut library, None, M1, "Night drive", songs);
        for _ in 0..2 {
            for [night, copy] in sends {
                let sent = [made(NOW, list(night, "Night drive", songs)), made(NOW + 9, list(copy, "Night drive (computer)", songs))];
                assert_eq!(import(&mut library, &sent), (0, 0), "{night} {copy}");
            }
        }
        // By file, a song the phone added since goes to the playlist of that name, not to the copy.
        let more: &[&str] = &["Alpha", "Beta", "Gamma", "Delta"];
        let sent = [made(NOW, list("app-5", "Night drive", more)), made(NOW + 9, list("app-12", "Night drive (computer)", songs))];
        assert_eq!(import(&mut library, &sent), (0, 1));
        assert_eq!((titles_of(&library, first).len(), titles_of(&library, second).len()), (4, 3));
        // The copy deleted, the phone's playlist is the account's again.
        library.delete_playlist(second).unwrap();
        assert_eq!(import(&mut library, &[list("custom_1", "Night drive", songs)]), (0, 0));
        assert_eq!(library.playlists().unwrap().len(), 1);
    }
}

#[test]
fn one_the_phone_has_twice_is_here_once_until_the_two_differ() {
    let mut library = Library::open_in_memory().unwrap();
    let songs: &[&str] = &["Alpha", "Beta", "Gamma"];
    let night = from_account(&mut library, None, M1, "Night drive", songs);
    // The copy is the older of the two.
    let sent = |more: &[&str]| {
        [made(NOW + 9, list("app-5", "Night drive", &[songs, more].concat())), made(NOW, list("app-12", "Night drive", songs))]
    };
    for (more, comes) in [(&[][..], (0, 0)), (&["Delta"], (1, 1))] {
        assert_eq!(import(&mut library, &sent(more)), comes);
        assert_eq!(import(&mut library, &sent(more)), (0, 0), "the same file again");
    }
    assert_eq!(titles_of(&library, night), ["Alpha", "Beta", "Gamma", "Delta"]);
}

#[test]
fn another_phone_s_numbers_never_mix_two_playlists() {
    let (road, party): (&[&str], &[&str]) = (&["Alpha", "Beta", "Gamma"], &["Delta", "Epsilon"]);
    let first_phone = [list("app-14", "Road trip", road), list("app-15", "Party", party)];
    let second_phone = [list("app-14", "Party", party), list("app-15", "Road trip", road)];
    // Signed in, before the first file or after it; and with no account at all.
    for (before, after) in [(true, false), (false, true), (false, false)] {
        let mut library = Library::open_in_memory().unwrap();
        if before {
            from_account(&mut library, None, M1, "Road trip", road);
            from_account(&mut library, None, M2, "Party", party);
        }
        assert_eq!(import(&mut library, &first_phone).0, if before { 0 } else { 2 });
        let ids: Vec<i64> = library.playlists().unwrap().iter().map(|p| p.id).collect();
        if after {
            from_account(&mut library, Some(ids[0]), M1, "Road trip", road);
            from_account(&mut library, Some(ids[1]), M2, "Party", party);
        }
        for phone in [&second_phone, &first_phone, &second_phone] {
            assert_eq!(import(&mut library, phone), (0, 0), "{before} {after}");
        }
        assert_eq!((titles_of(&library, ids[0]), titles_of(&library, ids[1])), (road.iter().map(|t| t.to_string()).collect(), party.iter().map(|t| t.to_string()).collect()));
        // Another playlist under a number that is taken here goes by when it was made too, and is found again however it changed.
        assert_eq!(import(&mut library, &[made(NOW, list("app-14", "Focus", &["Zeta"]))]), (1, 0));
        assert_eq!(import(&mut library, &[made(NOW, list("app-14", "Sleep", &["Eta", "Theta", "Iota"]))]), (0, 3));
        assert_eq!(titles_of(&library, ids[0]).len(), 3);
        let focus = library.playlists().unwrap().into_iter().find(|p| p.name == "Focus").unwrap();
        assert_eq!(focus.external_id.unwrap(), if before { "app-14".to_string() } else { format!("app-14-{NOW}") });
        // One whose file doesn't say when, too.
        assert_eq!(import(&mut library, &[list("app-15", "Study", &["Kappa"])]), (1, 0));
        assert_eq!(import(&mut library, &[list("app-15", "Study", &["Kappa"])]), (0, 0));
        assert_eq!(titles_of(&library, ids[1]).len(), 2);
    }
}

#[test]
fn a_number_is_the_same_playlist_with_when_it_was_made_or_with_its_name_and_half_its_songs() {
    let mut library = Library::open_in_memory().unwrap();
    let all: Vec<String> = (0..60).map(|n| format!("Song {n}")).collect();
    let all: Vec<&str> = all.iter().map(String::as_str).collect();
    let shared = mix("abcd1234", list("app-4", "Shared", &["A", "B"]));
    let sent = [list("app-1", "Gym", &["A", "B"]), list("app-2", "Discover Weekly", &["A", "B"]), list("app-3", "Everything", &all), shared];
    assert_eq!(import(&mut library, &sent.map(|p| made(NOW, p))), (4, 0));
    let ids: Vec<i64> = library.playlists().unwrap().iter().map(|p| p.id).collect();
    // Renamed on the phone, and most songs others; renamed here in a clash of names, and every song another.
    from_account(&mut library, Some(ids[1]), M1, "Discover Weekly (computer)", &["A", "B"]);
    let sent = [list("app-1", "Morning run", &["A", "One", "Two"]), list("app-2", "Discover Weekly", &["Three"])];
    assert_eq!(import(&mut library, &sent.map(|p| made(NOW, p))), (0, 3));
    // A playlist that the phone doesn't know the date of has another in every file.
    assert_eq!(import(&mut library, &[made(NOW + 1, list("app-1", "gym!", &["A", "B", "Four", "Five"]))]), (0, 2));
    // Another phone's: a small one that is in the big one with its number, one of a mix's number, one of a name with other songs.
    let sent = [list("app-3", "Run", &["Song 1", "Song 2", "Six"]), list("app-4", "Mine", &["A", "Six"]), list("app-1", "Gym", &["Six"])];
    let sent = sent.map(|p| made(NOW + 2, p));
    for made_now in [3, 0] {
        assert_eq!(import(&mut library, &sent), (made_now, 0));
    }
    let songs: Vec<usize> = ids.iter().map(|id| titles_of(&library, *id).len()).collect();
    assert_eq!(songs, [6, 3, 60, 2]);
}

#[test]
fn a_playlist_that_changed_between_the_file_and_the_cable_is_one() {
    let weekly = "spotify-37i9dQZEVXcJZyENOWUFo7";
    let (before, after): (&[&str], &[&str]) = (&["Alpha", "Beta"], &["Alpha", "Gamma", "Delta"]);
    // With no account: the phone's own, and one it keeps from Spotify, which its file calls by a number too. Each way by each.
    for (first, then) in [(("app-1", "app-2"), ("custom_1", weekly)), (("custom_1", weekly), ("app-1", "app-2"))] {
        let mut library = Library::open_in_memory().unwrap();
        let sent = |(own, kept): (&str, &str), songs| [made(NOW, list(own, "Gym", songs)), made(NOW + 5, list(kept, "Weekly", songs))];
        assert_eq!(cable(&mut library, &sent(first, before), &[weekly]), (2, 2));
        let ids: Vec<i64> = library.playlists().unwrap().iter().map(|p| p.id).collect();
        assert_eq!(cable(&mut library, &sent(then, after), &[weekly]), (0, 2));
        assert_eq!(titles_of(&library, ids[0]), ["Alpha", "Beta", "Gamma", "Delta"], "the listener's own only gains");
        assert_eq!((external_id(&library, ids[0]), external_id(&library, ids[1])), ("custom_1".into(), weekly.into()));
        // The cable makes the other what the phone has.
        assert_eq!(cable(&mut library, &sent(("custom_1", weekly), after), &[weekly]), (0, 2));
        assert_eq!(titles_of(&library, ids[1]), after);
    }
    // One that a file brought and the listener changed here since is theirs: the phone's comes beside it.
    let mut library = computer(&[made(NOW, list("app-2", "Weekly", before))]);
    let mine = only(&library);
    library.remove_from_playlist(mine, 0, NOW + 100).unwrap();
    for made_now in [1, 0] {
        assert_eq!(cable(&mut library, &[made(NOW, list(weekly, "Weekly", before))], &[weekly]), (made_now, 2));
    }
    assert_eq!(titles_of(&library, mine), ["Beta"]);
}

#[test]
fn a_playlist_found_once_is_found_however_it_changes_since() {
    // Its number is another playlist's here; it came from the account; it goes by the account's id and both signed out since.
    let songs: &[&str] = &["Alpha", "Beta"];
    let night = |id: &str, songs| [made(NOW + 7, list(id, "Night drive", songs))];
    for (n, ids) in [["app-1", "custom_1"], ["custom_1", "app-1"], ["custom_sync_m_AAAAAAAAAAAAAAAA", "custom_1"], ["app-1", "app-1"]].iter().enumerate() {
        let mut library = Library::open_in_memory().unwrap();
        import(&mut library, &[made(NOW, list("app-1", "Focus", &["Zeta"]))]);
        if n > 0 {
            from_account(&mut library, None, M1, "Night drive", songs);
        }
        cable(&mut library, &night(ids[0], songs), &[]);
        library.mirror_clear(&mut Saved::default()).unwrap();
        cable(&mut library, &night(ids[1], songs), &[]);
        assert_eq!(cable(&mut library, &night(ids[1], &["Alpha", "One", "Two", "Three"]), &[]), (0, 2), "{ids:?}");
    }
    // Made here, brought into the phone from this computer's file, which gives it back under another id by cable.
    let mut library = Library::open_in_memory().unwrap();
    let mine = library.create_playlist("Made here", NOW).unwrap();
    let id = external_id(&library, mine);
    assert_eq!(cable(&mut library, &[list(&format!("custom_web_{id}"), "Made here", songs)], &[]), (0, 1));
    assert_eq!(external_id(&library, mine), id);
    // But a number is another phone's playlist also when it came from the web's file.
    import(&mut library, &[made(NOW + 1, list("app-1", "Focus", &["Zeta"]))]);
    for made_now in [1, 0] {
        assert_eq!(cable(&mut library, &[list("custom_web_app-1", "Sleep", songs)], &[]), (made_now, 3));
    }
}

#[test]
fn an_old_file_is_no_other_playlist_of_the_account_s() {
    let mut library = Library::open_in_memory().unwrap();
    let gym = from_account(&mut library, None, M1, "Gym", &["Alpha", "Beta", "Gamma", "Delta", "Epsilon"]);
    let before = lists(&library);
    assert_eq!(import(&mut library, &[made(NOW, list("app-1", "Gym", &["Beta"]))]), (0, 0));
    assert_eq!(lists(&library), before);
    // The next one is found by when it was made.
    assert_eq!(import(&mut library, &[made(NOW, list("app-1", "Gym", &["Beta", "One", "Two"]))]), (0, 2));
    assert_eq!(titles_of(&library, gym).len(), 7);
}

#[test]
fn two_of_the_phone_s_are_two_here_by_what_the_account_calls_them() {
    let (m1, m2) = ("custom_sync_m_AAAAAAAAAAAAAAAA", "custom_sync_m_BBBBBBBBBBBBBBBB");
    let songs: &[&str] = &["Alpha", "Beta"];
    // As beta 3 left it by cable: the phone's playlist, renamed here in a clash of names, still goes by the phone's id for it.
    let mut library = Library::open_in_memory().unwrap();
    import(&mut library, &[made(NOW, list("custom_1", "Night drive", songs))]);
    let copy = library.playlists().unwrap()[0].id;
    from_account(&mut library, Some(copy), M2, "Night drive (computer)", songs);
    let night = from_account(&mut library, None, M1, "Night drive", songs);
    let sent = |name: &str, songs| [made(NOW, list("custom_1", name, songs)), made(NOW + 9, list(m2, "Night drive (computer)", &["Alpha", "Beta"]))];
    assert_eq!(cable(&mut library, &sent("Night drive", &["Alpha", "Beta", "New"]), &[]), (0, 2));
    assert_eq!((titles_of(&library, copy).len(), titles_of(&library, night).len()), (2, 3));
    // Renamed on the phone; then with every song another too, which nothing here is: one more, once.
    assert_eq!(cable(&mut library, &sent("Morning", &["Alpha", "Beta", "New", "One"]), &[]), (0, 2));
    assert_eq!(titles_of(&library, night).len(), 4);
    for made_now in [1, 0] {
        assert_eq!(cable(&mut library, &sent("Evening", &["Two"]), &[]), (made_now, 3));
    }
    // The computer signed out and in again, and changed it between: the account's came in beside it.
    let mut library = Library::open_in_memory().unwrap();
    let was = from_account(&mut library, None, M1, "Night drive", songs);
    cable(&mut library, &[made(NOW, list(m1, "Night drive", songs))], &[]);
    library.mirror_clear(&mut Saved::default()).unwrap();
    from_account(&mut library, Some(was), M2, "Night drive (computer)", &["Alpha", "Here"]);
    let night = from_account(&mut library, None, M1, "Night drive", songs);
    let sent = [made(NOW, list(m1, "Night drive", &["Alpha", "Beta", "New"])), made(NOW + 9, list(m2, "Night drive (computer)", &["Alpha", "Here"]))];
    for _ in 0..2 {
        assert_eq!(cable(&mut library, &sent, &[]), (0, 2));
        assert_eq!((titles_of(&library, was).len(), titles_of(&library, night).len()), (2, 3));
    }
    // Brought in by cable before the computer signed in, and another by then: that one is no playlist of the phone's any more.
    let mut library = Library::open_in_memory().unwrap();
    cable(&mut library, &[list(m1, "Night drive", &["Here"])], &[]);
    let night = from_account(&mut library, None, M1, "Night drive", songs);
    for more in [1, 0] {
        assert_eq!(import(&mut library, &[list(m1, "Night drive", &["Alpha", "Beta", "New"])]), (0, more));
    }
    assert_eq!((library.playlists().unwrap().len(), titles_of(&library, night).len()), (2, 3));
}

#[test]
fn the_listener_s_own_playlist_is_no_copy_of_a_service_s_list() {
    let (road, theirs, now): (&str, &[&str], &[&str]) = ("spotify-37i9dQZEVXcJZyENOWUFo7", &["Alpha", "Beta", "Gamma"], &["New"]);
    // The copy is another computer's, here through the account, or this one's.
    for from_another in [true, false] {
        let mut library = Library::open_in_memory().unwrap();
        if from_another {
            from_account(&mut library, None, M1, "Road trip", theirs);
            copies(&mut library, &[(M1, road)]);
        } else {
            cable(&mut library, &[made(NOW, list(road, "Road trip", theirs))], &[road]);
        }
        // The phone's own of that name, with the same songs, sent while it had no Spotify; made at one time when Stash was updated.
        assert_eq!(cable(&mut library, &[made(NOW, list("custom_7", "Road trip", theirs))], &[]), (1, 2));
        assert_eq!(cable(&mut library, &[made(NOW, list(road, "Road trip", now))], &[road]), (0, 2));
        assert_eq!(lists(&library), [("Road trip", now), ("Road trip", theirs)].map(|(n, t)| (n.to_string(), t.iter().map(|t| t.to_string()).collect())));
    }
    // A mix that goes by a number, as another phone's playlist here does.
    let mut library = Library::open_in_memory().unwrap();
    import(&mut library, &[made(NOW, list("app-9", "Everything", theirs))]);
    for (made_now, songs) in [(1, theirs), (0, now), (0, now)] {
        assert_eq!(cable(&mut library, &[made(NOW + 1, list("app-9", "Stash Mix", songs))], &["app-9"]), (made_now, 2));
    }
    assert_eq!(lists(&library)[1].1, now);
    assert_eq!(lists(&library)[0].1, theirs);
}

#[test]
fn a_list_that_came_back_to_the_phone_as_a_copy_is_one_here() {
    // A file brought the list of a service, the computer put it in the account, and the phone got it from there beside its own.
    let (weekly, copy): (&str, &str) = ("spotify-37i9dQZEVXcJZyENOWUFo7", "custom_sync_m_AAAAAAAAAAAAAAAA");
    let mut library = Library::open_in_memory().unwrap();
    import(&mut library, &[made(NOW, list("app-5", "Weekly", &["Alpha", "Beta"]))]);
    let here = library.playlists().unwrap()[0].id;
    to_account(&mut library, here, M1);
    // By file again, twice there: no third. By cable, the list has other songs by now.
    let sent = [made(NOW, list("app-5", "Weekly", &["Alpha", "Beta"])), made(NOW + 40, list("app-9", "Weekly", &["Alpha", "Beta"]))];
    assert_eq!(import(&mut library, &sent), (0, 0));
    let sent = [made(NOW, list(weekly, "Weekly", &["Gamma"])), made(NOW + 40, list(copy, "Weekly", &["Alpha", "Beta"]))];
    for sent in [[sent[0].clone(), sent[1].clone()], [sent[1].clone(), sent[0].clone()]] {
        assert_eq!(cable(&mut library, &sent, &[weekly]), (0, 1));
        assert_eq!((titles_of(&library, here), external_id(&library, here)), (vec!["Gamma".to_string()], weekly.to_string()));
    }
}

#[test]
fn a_service_s_list_never_takes_the_listener_s_own_playlist_of_its_name() {
    let own: &[&str] = &["Alpha", "Beta", "Gamma"];
    let theirs: &[&str] = &["Alpha", "Beta", "Gamma", "Delta", "Epsilon"];
    // The phone's file doesn't say which is the service's: that one is the older, so it comes first. The listener's own is the
    // closest, also when it has a song more by now, and when it is empty.
    let more: &[&str] = &["Alpha", "Beta", "Gamma", "Zeta"];
    for (here, now) in [(own, own), (own, more), (&[], &[])] {
        let mut library = Library::open_in_memory().unwrap();
        let mine = from_account(&mut library, None, M1, "Chill", here);
        let sent = [list("app-5", "Chill", theirs), list("app-9", "Chill", now)];
        assert_eq!(import(&mut library, &sent), (1, now.len() - here.len()));
        assert_eq!(titles_of(&library, mine), now);
        assert_eq!(import(&mut library, &sent), (0, 0));
        assert_eq!(library.playlists().unwrap().len(), 2);
        // The service's alone, half of whose songs aren't the listener's: another playlist too.
        let mut library = Library::open_in_memory().unwrap();
        from_account(&mut library, None, M1, "Chill", &here[..here.len().min(2)]);
        assert_eq!(import(&mut library, &[list("app-5", "Chill", theirs)]), (1, 0));
    }
    // By cable it does: such a list is made here, also when it has all songs of the listener's.
    let mut library = Library::open_in_memory().unwrap();
    let mine = from_account(&mut library, None, M1, "Daily Mix 1", own);
    let kept = ["spotify-37i9dQZF1E39vTG3GurFPW", "app-9"];
    for (n, id) in kept.into_iter().enumerate() {
        assert_eq!(cable(&mut library, &[list(id, "Daily Mix 1", theirs)], &kept), (1, n + 2));
    }
    assert_eq!(titles_of(&library, mine), own);
}

#[test]
fn two_names_of_symbols_only_are_two_names() {
    let mut library = Library::open_in_memory().unwrap();
    let moon = from_account(&mut library, None, M1, "🌙", &["Alpha"]);
    let sent = [list("app-1", "🖤", &["Alpha"]), list("app-2", "🌙", &["Alpha"])];
    assert_eq!(import(&mut library, &sent), (1, 0));
    assert_eq!(import(&mut library, &sent), (0, 0));
    assert_eq!(lists(&library).iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), ["🌙", "🖤"]);
    assert_eq!(titles_of(&library, moon), ["Alpha"]);
    // A file's reader takes the joiner out of one.
    from_account(&mut library, None, M2, "👩\u{200d}💻", &["Beta"]);
    assert_eq!(import(&mut library, &[list("app-3", "👩 💻", &["Beta"])]), (0, 0));
}

#[test]
fn a_list_the_phone_keeps_is_the_copy_another_computer_made_of_it() {
    let mut library = Library::open_in_memory().unwrap();
    let weekly = "spotify-37i9dQZEVXcJZyENOWUFo7";
    let copy = from_account(&mut library, None, M1, "Discover Weekly", &["Alpha", "Beta"]);
    copies(&mut library, &[(M1, weekly)]);

    let kept: HashSet<String> = [weekly.to_string()].into();
    let sent = [list(weekly, "Discover Weekly", &["Gamma", "Delta"])];
    assert_eq!(library.playlists_here(&sent, &kept).unwrap()[weekly], copy);
    let summary = library.import_mirroring(&file(&sent), &kept, &sent).unwrap();
    assert_eq!((summary.playlists_added, summary.playlists_merged), (0, 1));
    assert_eq!(titles_of(&library, copy), ["Gamma", "Delta"], "it is what the phone has now");
    assert_eq!(external_id(&library, copy), weekly);
}

#[test]
fn a_playlist_coming_in_with_only_some_songs_or_beside_one_left_out_is_still_the_one_it_is() {
    let mut library = Library::open_in_memory().unwrap();
    let all: &[&str] = &["Alpha", "Beta", "Gamma", "Delta", "Epsilon"];
    let gym = from_account(&mut library, None, M1, "Gym", all);
    let most = from_account(&mut library, None, M2, "Gym", &all[..4]);
    let whole = [made(NOW, list("custom_1", "Gym", all)), made(NOW + 1, list("custom_2", "Gym", &all[..4]))];
    // The first one only, and of its songs the one that is downloaded: by that alone it would be the other.
    let some = file(&[made(NOW, list("custom_1", "Gym", &all[..1]))]);
    let summary = library.import_mirroring(&some, &HashSet::new(), &whole).unwrap();
    assert_eq!((summary.playlists_added, summary.playlist_songs_added), (0, 0));
    // And the next time it is that one.
    library.mirror_clear(&mut Saved::default()).unwrap();
    assert_eq!(import(&mut library, &[made(NOW, list("custom_1", "Gym", &["One", "Two"]))]), (0, 2));
    assert_eq!((titles_of(&library, gym).len(), titles_of(&library, most).len()), (7, 4));
}

#[test]
fn a_file_this_computer_wrote_before_finds_its_playlists_after_the_phone_s_came_in() {
    let mut library = Library::open_in_memory().unwrap();
    let night = from_account(&mut library, None, M1, "Night drive", &["Alpha", "Beta"]);
    let mine = library.create_playlist("Made here", NOW).unwrap();
    let written = library.export(NOW, "test").unwrap().to_string();
    assert_eq!(import(&mut library, &[list("custom_1", "Night drive", &["Alpha", "Beta"])]), (0, 0));
    library.rename_playlist(night, "Morning", NOW).unwrap();
    let back = web_library::read(written.as_bytes(), NOW).unwrap();
    assert_eq!(library.import(&back).unwrap().playlists_added, 0);
    // Nor does another computer's file take this one's ids.
    let id = external_id(&library, mine);
    assert_eq!(import(&mut library, &[list("desk-1-1", "Made here", &[])]), (0, 0));
    assert_eq!(external_id(&library, mine), id);
}

#[test]
fn playlists_that_all_have_one_old_time_are_never_mixed() {
    let two = |a: (&str, &str, &[&str]), b: (&str, &str, &[&str])| [a, b].map(|(id, name, songs)| made(OLD, list(id, name, songs)));
    let (gym, summer): (&[&str], &[&str]) = (&["G1", "G2", "G3"], &["S1", "S2", "S3"]);
    // Renamed to each other's names; one deleted and the other renamed to its name; both with other songs by now, by one name.
    let again: [(&[Playlist], (usize, usize)); 3] = [
        (&two(("app-1", "Old gym", gym), ("app-9", "Gym", summer)), (0, 0)),
        (&[made(OLD, list("app-9", "Gym", &["S1", "S2", "S3", "S4"]))], (0, 1)),
        (&two(("app-1", "Mix", &["S1", "S2", "One"]), ("app-9", "Mix", &["Two"])), (0, 4)),
    ];
    for (sent, comes) in again {
        let mut library = Library::open_in_memory().unwrap();
        assert_eq!(import(&mut library, &two(("app-1", "Gym", gym), ("app-9", "Summer", summer))), (2, 0));
        assert_eq!(import(&mut library, sent), comes);
        assert_eq!(import(&mut library, sent), (0, 0), "the same file again");
        let [first, second] = library.playlists().unwrap().iter().map(|p| titles_of(&library, p.id)).collect::<Vec<_>>().try_into().unwrap();
        assert!(first.starts_with(&["G1", "G2", "G3"].map(String::from)) && second.starts_with(&["S1", "S2", "S3"].map(String::from)));
        assert!(!first.contains(&"Two".to_string()) && !second.contains(&"One".to_string()));
    }
    // By cable, which has no number, by its name and a song of it: it gained some there, or lost some, or most of it is new.
    for now in [&["G1", "G2", "G3", "One", "Two", "Three", "Four", "Five"][..], &["G1"], &["G3", "One", "Two", "Three", "Four"]] {
        let mut library = Library::open_in_memory().unwrap();
        import(&mut library, &two(("app-1", "Gym", gym), ("app-9", "Summer", summer)));
        assert_eq!(cable(&mut library, &two(("custom_1", "Gym", now), ("custom_9", "Summer", summer)), &[]), (0, 2));
    }
    // Of the time with another name: itself renamed when it has all its songs, but not when the phone has that one too, nor with
    // only most of them. A service's list with its name but not its songs isn't it either.
    let (renamed, most) = (["G1", "G2", "G3", "One"], ["G1", "G2", "One"]);
    let itself = || list("custom_1", "Gym", gym);
    for (sent, comes) in [
        (vec![list("custom_1", "Gym 2", &renamed)], (0, 1)),
        (vec![list("custom_2", "Gym 2", &renamed), itself()], (1, 2)),
        (vec![list("custom_2", "Gym 2", &most)], (1, 2)),
        (vec![list(ROAD, "Gym", summer)], (1, 2)),
    ] {
        let mut library = Library::open_in_memory().unwrap();
        import(&mut library, &[made(OLD, list("app-1", "Gym", gym))]);
        let sent: Vec<Playlist> = sent.into_iter().map(|p| made(OLD, p)).collect();
        for added in [comes.0, 0] {
            assert_eq!(cable(&mut library, &sent, &[ROAD]), (added, comes.1));
        }
        assert!(lists(&library)[0].1.starts_with(&["G1", "G2", "G3"].map(String::from)));
        assert_eq!(lists(&library)[0].1.len(), if comes.1 == 1 { 4 } else { 3 });
    }
}

#[test]
fn an_empty_playlist_is_none_of_its_name_that_has_songs() {
    let songs: &[&str] = &["Alpha", "Beta", "Gamma"];
    // The account's, and one with the phone's number for it but no time.
    for account in [true, false] {
        let mut library = Library::open_in_memory().unwrap();
        if account {
            from_account(&mut library, None, M1, "Gym", songs);
        } else {
            import(&mut library, &[list("app-4", "Gym", songs)]);
        }
        for (now, comes) in [(&[][..], (1, 0)), (&["One", "Two"], (0, 2))] {
            assert_eq!(import(&mut library, &[made(NOW, list("app-4", "Gym", now))]), comes);
        }
        assert_eq!(lists(&library)[0].1, songs);
    }
}

#[test]
fn a_service_s_list_a_file_brought_is_the_phone_s_until_songs_are_added_here() {
    let brought = || computer(&[at(NOW, NOW + 10, list("app-5", "Road trip", &["Alpha", "Beta", "Gamma"]))]);
    // The newest song taken out on the service; every song another; another name.
    for (name, songs, updated) in [("Road trip", &["Alpha", "Beta"][..], NOW + 5), ("Road trip", &["One"], NOW + 20), ("Roads", &["One"], NOW + 20)] {
        let mut library = brought();
        assert_eq!(cable(&mut library, &[at(NOW, updated, list(ROAD, name, songs))], &[ROAD]), (0, 1));
        assert_eq!(lists(&library), [(name.to_string(), songs.iter().map(|t| t.to_string()).collect())]);
    }
    // The listener added a song here, before the service's got one: theirs stays as it is, and the phone's comes beside it.
    let mut library = brought();
    let mine = only(&library);
    put_in(&mut library, mine, "Mine");
    let sent = [at(NOW, NOW + 20, list(ROAD, "Road trip", &["Alpha", "Beta", "Gamma", "Delta"]))];
    for made_now in [1, 0] {
        assert_eq!(cable(&mut library, &sent, &[ROAD]), (made_now, 2));
    }
    assert_eq!(titles_of(&library, mine), ["Alpha", "Beta", "Gamma", "Mine"]);
    // The file again is the phone's, which has all its songs.
    assert_eq!(import(&mut library, &[at(NOW, NOW + 20, list("app-5", "Road trip", &["Alpha", "Beta", "Gamma", "Delta"]))]), (0, 0));
    assert_eq!((library.playlists().unwrap().len(), titles_of(&library, mine).len()), (2, 4));
}

#[test]
fn a_service_s_list_in_another_player_s_file_is_here_already_while_it_is_the_same() {
    let mut library = Library::open_in_memory().unwrap();
    cable(&mut library, &[made(NOW, list(ROAD, "Weekly", &["Alpha", "Beta"]))], &[ROAD]);
    // The web player got it from the account: by an id and a time of its own, and as any playlist.
    for (songs, comes) in [(&["Alpha", "Beta"][..], (0, 0)), (&["Alpha", "Beta", "Mine"], (1, 0)), (&["Alpha", "Beta", "Mine"], (0, 0))] {
        assert_eq!(import_web(&mut library, &[made(NOW + 5, list("u1Zk3vQ9xYb1Lm", "Weekly", songs))]), comes);
    }
    // What the phone sends is still the one of its own.
    assert_eq!(cable(&mut library, &[made(NOW, list(ROAD, "Weekly", &["Gamma"]))], &[ROAD]), (0, 2));
    let songs = |titles: &[&str]| ("Weekly".to_string(), titles.iter().map(|t| t.to_string()).collect::<Vec<_>>());
    assert_eq!(lists(&library), [songs(&["Gamma"]), songs(&["Alpha", "Beta", "Mine"])]);
    // An empty one is no copy: the service's has no songs either just now.
    let mut library = Library::open_in_memory().unwrap();
    cable(&mut library, &[made(NOW, list(ROAD, "Weekly", &[]))], &[ROAD]);
    assert_eq!(import_web(&mut library, &[made(NOW + 5, list("u1Zk3vQ9xYb1Lm", "Weekly", &[]))]), (1, 0));
}

#[test]
fn a_playlist_that_was_in_the_account_and_gained_a_song_is_one() {
    for id in ["custom_1", "app-1"] {
        let mut library = Library::open_in_memory().unwrap();
        let gym = from_account(&mut library, None, M1, "Gym", &["Alpha", "Beta", "Gamma"]);
        library.mirror_clear(&mut Saved::default()).unwrap();
        assert_eq!(import(&mut library, &[made(NOW, list(id, "Gym", &["Alpha", "Beta", "Gamma", "Delta"]))]), (0, 1));
        assert_eq!(titles_of(&library, gym).len(), 4);
    }
}

#[test]
fn a_playlist_made_here_says_when_it_was_made_not_when_the_phone_got_it() {
    let mut library = Library::open_in_memory().unwrap();
    let mine = library.create_playlist("Made here", NOW - 1_000_000).unwrap();
    to_account(&mut library, mine, M1);
    assert_eq!(cable(&mut library, &[made(NOW, list("custom_sync_m_AAAAAAAAAAAAAAAA", "Made here", &["Alpha"]))], &[]), (0, 1));
    assert_eq!(library.playlists().unwrap()[0].created_at_ms, Some(NOW - 1_000_000));
}

// ------------------------------------------------------------------------------------------------ when a playlist was made

#[test]
fn two_old_playlists_in_a_file_each_are_two() {
    let party: &[&str] = &["Alpha", "Beta", "Gamma", "Delta"];
    let road = &party[..1];
    for [first, then] in [
        [("app-1", "Party", party), ("app-2", "Road", road)],
        [("app-2", "Road", road), ("app-1", "Party", party)],
        // One has most songs of the other, and each its number.
        [("app-1", "Party", party), ("app-2", "Road", &party[..3])],
        // By cable, which has no number.
        [("app-2", "Road", road), ("custom_1", "Party", party)],
        [("app-1", "Party", party), ("custom_2", "Road", road)],
    ] {
        let mut library = Library::open_in_memory().unwrap();
        for (id, name, songs) in [first, then] {
            assert_eq!(import(&mut library, &[made(OLD, list(id, name, songs))]), (1, 0), "{id} {name}");
        }
        assert_eq!(lists(&library), [first, then].map(|(_, name, songs)| (name.to_string(), strings(songs))));
    }
}

#[test]
fn one_renamed_since_is_found_by_when_it_was_made_and_half_of_the_songs() {
    let was: &[&str] = &["Alpha", "Beta", "Gamma", "Delta", "Epsilon"];
    let one_other: &[&str] = &["Alpha", "Beta", "Gamma", "Delta", "New"];
    // At the one old time only when one of the two has all songs of the other, too.
    for (made_at, songs, found) in
        [(OLD, &was[..3], true), (OLD, &was[..2], false), (OLD, one_other, false), (NOW, one_other, true), (NOW, &was[..2], false)]
    {
        let mut library = computer(&[made(made_at, list("app-1", "Gym", was))]);
        let comes = cable(&mut library, &[made(made_at, list("custom_1", "Workout", songs))], &[]);
        assert_eq!(comes, if found { (0, 1) } else { (1, 2) }, "{made_at} {songs:?}");
    }
}

#[test]
fn two_made_at_one_moment_are_two_when_they_come_one_at_a_time() {
    // The playlists of a Spotify export are all made at the moment the web player takes it in.
    let mut library = Library::open_in_memory().unwrap();
    for (id, name, songs) in [("u1Zk3vQ9xYb1Lm", "Gym", ["Alpha", "Beta"]), ("k7Fp2wR4tNc8Xs", "Chill", ["Gamma", "Beta"])] {
        assert_eq!(import_web(&mut library, &[made(NOW, list(id, name, &songs))]), (1, 0));
    }
}

#[test]
fn two_made_at_one_moment_are_told_by_half_of_their_songs() {
    let run = |id| made(NOW, list(id, "Run", &["Delta"]));
    let mut library = computer(&[made(NOW, list("app-1", "Gym", &["Alpha", "Beta", "Gamma"])), run("app-2")]);
    let sent = [made(NOW, list("custom_1", "Workout", &["Alpha", "Beta", "New"])), run("custom_2")];
    assert_eq!(cable(&mut library, &sent, &[]), (0, 2));
    assert_eq!(titles_of(&library, library.playlists().unwrap()[0].id), ["Alpha", "Beta", "Gamma", "New"]);
}

#[test]
fn an_old_empty_playlist_is_found_by_its_name_alone() {
    for (name, comes) in [("Gym", (0, 1)), ("Workout", (1, 2))] {
        let mut library = computer(&[made(OLD, list("app-1", "Gym", &[]))]);
        assert_eq!(cable(&mut library, &[made(OLD, list("custom_1", name, &["Alpha", "Beta"]))], &[]), comes);
    }
}

#[test]
fn a_number_and_a_name_need_half_of_the_songs() {
    for (songs, comes) in [(&["Gamma", "One", "Two", "Three"][..], (1, 0)), (&["Beta", "Gamma", "One", "Two"], (0, 2))] {
        let mut library = computer(&[made(NOW, list("app-1", "Gym", &["Alpha", "Beta", "Gamma"]))]);
        assert_eq!(import(&mut library, &[made(NOW + 9, list("app-1", "Gym", songs))]), comes);
    }
}

#[test]
fn many_old_playlists_with_other_names_are_looked_through_as_fast_as_before() {
    let all = |id: &str, name: &str| -> Vec<Playlist> {
        let titles = |n: usize| (0..30).map(|song| format!("Song {song} of playlist {n}")).collect::<Vec<_>>();
        let of = |n: usize| list(&format!("{id}{n}"), &format!("{name} {n}"), &titles(n).iter().map(String::as_str).collect::<Vec<_>>());
        (0..50).map(|n| made(OLD, of(n))).collect()
    };
    let library = computer(&all("app-", "Playlist"));
    let took = ["Playlist", "Renamed"].map(|name| {
        let sent = all("custom_", name);
        let began = std::time::Instant::now();
        assert_eq!(library.playlists_here(&sent, &HashSet::new()).unwrap().len(), 50);
        began.elapsed()
    });
    // The songs of every one matched with those of every other took fifty times as long.
    assert!(took[1] < took[0] * 10, "{took:?}");
}

// ------------------------------------------------------------------------------------------------ the phone's time and ids here

#[test]
fn whatever_its_id_a_playlist_of_the_phone_s_is_found_by_when_it_was_made() {
    // Saved from Qobuz, from a service the computer doesn't know, and made in the web player.
    for id in ["qobuz-playlist-77", "list-h0123456789abcdef0123456789abcdef", "u1Zk3vQ9xYb1Lm"] {
        let mut library = Library::open_in_memory().unwrap();
        from_account(&mut library, None, M1, "Jazz", &["Alpha", "Beta"]);
        assert_eq!(cable(&mut library, &[made(NOW, list(id, "Jazz", &["Alpha", "Beta"]))], &[]), (0, 1));
        library.mirror_clear(&mut Saved::default()).unwrap();
        assert_eq!(cable(&mut library, &[made(NOW, list(id, "Jazz", &["One", "Two"]))], &[]), (0, 1), "{id}");
    }
}

#[test]
fn a_second_phone_s_time_never_takes_the_first_s_place() {
    let songs: &[&str] = &["Alpha", "Beta", "Gamma"];
    for account in [false, true] {
        let mut library = Library::open_in_memory().unwrap();
        if account {
            from_account(&mut library, None, M1, "Gym", songs);
        }
        import(&mut library, &[made(NOW + 50, list("app-1", "Gym", songs))]);
        // The second phone's is older, and most of its songs are in the first's.
        assert_eq!(import(&mut library, &[made(NOW, list("app-9", "Gym", &["Alpha", "Beta", "Delta"]))]), (0, 1));
        // The first's, with every song another by now.
        assert_eq!(import(&mut library, &[made(NOW + 50, list("app-1", "Gym", &["One", "Two"]))]), (0, 2));
    }
}

#[test]
fn the_web_player_s_time_is_not_the_phone_s() {
    let songs: &[&str] = &["Alpha", "Beta"];
    // The web player's file has it before the phone's does: from the account by a time and an id of its own, or made there, as the end
    // of its id says.
    for (account, web_id, web_time) in [(true, "u1Zk3vQ9xYb1Lm", NOW - 5_000), (false, "u1zk3vq9loywpao7", NOW + 1_000_000)] {
        let mut library = Library::open_in_memory().unwrap();
        if account {
            from_account(&mut library, None, M1, "Gym", songs);
        }
        import_web(&mut library, &[made(web_time, list(web_id, "Gym", songs))]);
        assert_eq!(import(&mut library, &[made(NOW, list("app-1", "Gym", songs))]), (0, 0));
        library.mirror_clear(&mut Saved::default()).unwrap();
        assert_eq!(cable(&mut library, &[made(NOW, list("custom_1", "Gym", &["One", "Two"]))], &[]), (0, 1), "{web_id}");
    }
}

#[test]
fn the_account_s_id_is_never_a_playlist_s_own() {
    let mut library = computer(&[made(NOW, list("app-1", "Gym", &["Alpha"]))]);
    let gym = only(&library);
    to_account(&mut library, gym, M1);
    cable(&mut library, &[made(NOW + 9, list(&format!("custom_sync_{M1}"), "Gym", &["Alpha"]))], &[]);
    assert_eq!(external_id(&library, gym), "app-1");
}

#[test]
fn an_id_that_another_playlist_here_has_goes_to_the_one_it_is() {
    let mut library = Library::open_in_memory().unwrap();
    cable(&mut library, &[made(NOW, list("custom_1", "Gym", &["Alpha", "Beta"]))], &[]);
    let first = only(&library);
    to_account(&mut library, first, M1);
    import(&mut library, &[made(NOW + 9, list("app-9", "Gym", &["One", "Two"]))]);
    let back = format!("custom_sync_{M1}");
    let sent = [made(NOW, list(&back, "Gym", &["Alpha", "Beta"])), made(NOW + 9, list("custom_1", "Gym", &["One", "Two"]))];
    assert_eq!(cable(&mut library, &sent, &[]), (0, 2));
    let second = library.playlists().unwrap()[1].id;
    assert_eq!((external_id(&library, first).starts_with("desk-"), external_id(&library, second)), (true, "custom_1".to_string()));
}

// ------------------------------------------------------------------------------------------------ mixes, and one the file has twice

#[test]
fn a_mix_whose_owner_stopped_sharing_it_is_the_playlist_it_was() {
    let songs: &[&str] = &["Alpha", "Beta"];
    let own = |id: &str, made_at: i64, songs: &[&str]| made(made_at, list(id, "Robin's", songs));
    let shared = |id: &str| mix("abcd1234", own(id, NOW, songs));
    // The phone knew it first: what is followed here gets no songs. Then this computer.
    let mut library = computer(&[shared("app-8")]);
    assert_eq!(import(&mut library, &[own("app-8", NOW, &["Alpha", "Beta", "Gamma"])]), (0, 0));
    assert_eq!(lists(&library), [("Robin's".to_string(), strings(songs))]);
    let mut library = computer(&[own("app-8", NOW, songs)]);
    assert_eq!(import(&mut library, &[shared("app-8")]), (0, 0));
    // By cable in between, which calls it by its link.
    let mut library = computer(&[shared("app-8")]);
    for sent in [shared("share-abcd1234"), own("app-8", NOW, songs)] {
        assert_eq!(import(&mut library, &[sent]), (0, 0));
    }
    // Its id says so, or a number with the time: not its name and songs, nor another phone's number. And another mix is another.
    let web = "u1Zk3vQ9xYb1Lm";
    assert_eq!(import_web(&mut computer(&[shared(web)]), &[own(web, NOW + 1, &["Gamma"])]), (0, 0));
    for other in [own("custom_8", NOW, songs), own("app-8", NOW + 1, songs), mix("efgh5678", own("app-8", NOW, songs))] {
        assert_eq!(import(&mut computer(&[shared("app-8")]), &[other]), (1, 0));
    }
}

#[test]
fn a_mix_a_followed_list_or_a_smart_one_is_no_playlist_of_the_phone_s_own() {
    let songs: &[&str] = &["Alpha", "Beta", "Gamma"];
    let rules = Rules::read(&json!({ "rules": [{ "field": "liked", "op": "is" }] })).unwrap();
    let mut library = Library::open_in_memory().unwrap();
    import_web(&mut library, &[mix("abcd1234", made(NOW, list("w1", "Shared", songs)))]);
    import_web(&mut library, &[Playlist { rules: Some(rules.clone()), ..made(NOW, list("w2", "Smart", &[])) }]);
    let rows = library.adopt_songs(&[song("Alpha"), song("Beta"), song("Gamma")]).unwrap();
    library.follow_list("youtube:VLPLabcdefghijklmnopqrstu0000005", "Followed", &rows, NOW).unwrap();
    let sent = [list("app-3", "Shared", songs), list("app-4", "Smart", &[]), list("app-5", "Followed", songs)];
    assert_eq!(import(&mut library, &sent.map(|own| made(NOW + 9, own))), (3, 0));
    // Nor is a mix or a smart one of the file's one of the listener's own here.
    for other in [mix("abcd1234", list("app-7", "Chill", songs)), Playlist { rules: Some(rules), ..list("desk-5-5", "Chill", songs) }] {
        let mut library = computer(&[made(NOW, list("app-3", "Chill", songs))]);
        assert_eq!(import(&mut library, &[made(NOW + 9, other)]), (1, 0));
    }
}

#[test]
fn a_shared_mix_the_file_has_twice_is_followed_once() {
    let shared = |id: &str, songs: &[&str]| mix("abcd1234", made(NOW, list(id, "Robin's", songs)));
    let mut library = Library::open_in_memory().unwrap();
    // One copy is older than the others.
    let sent = [shared("share-abcd1234", &["Alpha"]), shared("desk-5-5", &["Alpha"]), shared("app-3", &["Alpha", "Beta"])];
    // None is here yet; then one is.
    for made_now in [1, 0] {
        assert_eq!(import(&mut library, &sent), (made_now, 0));
        assert_eq!(library.playlists_here(&sent, &HashSet::new()).unwrap().len(), 3);
    }
}

#[test]
fn a_smart_playlist_here_gets_no_songs_from_a_file() {
    let rules = Rules::read(&json!({ "rules": [{ "field": "liked", "op": "is" }] })).unwrap();
    let mut library = Library::open_in_memory().unwrap();
    import_web(&mut library, &[Playlist { rules: Some(rules), ..made(NOW, list("w2", "Smart", &[])) }]);
    assert_eq!(import(&mut library, &[made(NOW, list("custom_web_w2", "Smart", &["Alpha"]))]), (0, 0));
}

#[test]
fn one_the_file_has_under_two_ids_is_here_once() {
    let songs: &[&str] = &["Alpha", "Beta"];
    let night = |id: &str, songs: &[&str]| made(NOW, list(id, "Night drive", songs));
    let (web, by_cable, copy) = ("u1Zk3vQ9xYb1Lm", "custom_web_u1Zk3vQ9xYb1Lm", format!("custom_sync_{M1}"));
    for (here, first, second) in [(web, web, by_cable), ("custom_1", "custom_1", copy.as_str())] {
        for more in [&[][..], &["New"]] {
            let mut library = Library::open_in_memory().unwrap();
            import(&mut library, &[night(here, songs)]);
            let id = only(&library);
            to_account(&mut library, id, M1);
            // Until the two differ: then the phone has two.
            let sent = [night(first, songs), night(second, &[songs, more].concat())];
            for time in ["the first time", "again"] {
                import(&mut library, &sent);
                assert_eq!(library.playlists().unwrap().len(), 1 + more.len(), "{here} {time}");
            }
        }
    }
    // Renamed is different too, and the one with the name here is the one here.
    let mut library = computer(&[night(web, songs)]);
    assert_eq!(import(&mut library, &[made(NOW, list(by_cable, "Nights", songs)), night(web, songs)]), (1, 0));
    assert_eq!(lists(&library)[1].0, "Nights");
}

#[test]
fn of_two_as_close_the_one_with_the_name_is_it() {
    let songs: &[&str] = &["Alpha", "Beta"];
    let mut library = computer(&[made(NOW, list("app-1", "Gym", songs))]);
    // The phone's Gym is called Nights by now, and it has a new Gym with the same songs.
    let sent = [made(NOW, list("app-1", "Nights", songs)), made(NOW + 9, list("app-2", "Gym", songs))];
    assert_eq!(import(&mut library, &sent), (1, 0));
    assert_eq!(lists(&library), ["Gym", "Nights"].map(|name| (name.to_string(), strings(songs))));
}

// ------------------------------------------------------------------------------------------------ files with no tags

#[test]
fn a_file_with_no_tags_is_one_of_the_playlist_s_songs() {
    let songs: &[&str] = &["Alpha", "Beta"];
    let brought = [made(NOW, list("app-5", "Road trip", songs))];
    // In a service's list that the phone's file brought, it is a change of the listener's.
    for mut library in [computer(&brought), beta_3_computer("untagged", &brought)] {
        let mine = only(&library);
        put_in_untagged(&mut library, mine, "track 07");
        assert_eq!(cable(&mut library, &[made(NOW, list(ROAD, "Road trip", songs))], &[ROAD]), (1, 2));
        assert_eq!(titles_of(&library, mine), ["Alpha", "Beta", "track 07"]);
    }
    // A playlist of such files only, in the account, has none of the phone's songs.
    let mut library = Library::open_in_memory().unwrap();
    let mine = library.create_playlist("Gym", NOW).unwrap();
    put_in_untagged(&mut library, mine, "track 01");
    to_account(&mut library, mine, M1);
    assert_eq!(cable(&mut library, &[made(NOW + 9, list("custom_1", "Gym", songs))], &[]), (1, 2));
    assert_eq!(titles_of(&library, mine), ["track 01"]);
}

#[test]
fn one_the_phone_has_twice_is_here_once_beside_a_file_with_no_tags() {
    let mut library = Library::open_in_memory().unwrap();
    let songs: &[&str] = &["Alpha", "Beta", "Gamma"];
    let night = from_account(&mut library, None, M1, "Night drive", songs);
    put_in_untagged(&mut library, night, "track 07");
    let sent = ["app-5", "app-12"].map(|id| made(NOW, list(id, "Night drive", songs)));
    assert_eq!(import(&mut library, &sent), (0, 0));
}

// ------------------------------------------------------------------------------------------------ lists the phone keeps, by cable

#[test]
fn songs_put_in_with_another_app_stay_when_the_cable_comes() {
    let (theirs, more): (&[&str], &[&str]) = (&["Alpha", "Beta"], &["Alpha", "Beta", "Mine"]);
    // The web player's file or another computer's, after the phone's own and without it.
    for writer in [None, Some("Stash desktop 0.1.0")] {
        for phone_first in [true, false] {
            let mut library = Library::open_in_memory().unwrap();
            if phone_first {
                import(&mut library, &[made(NOW, list("app-5", "Road trip", theirs))]);
            }
            let other = web_file(&[at(NOW, NOW + 90_000, list("app-5", "Road trip", more))]);
            import_file(&mut library, &Incoming { generator: writer.map(String::from), ..other });
            let mine = only(&library);
            for made_now in [1, 0] {
                assert_eq!(cable(&mut library, &[made(NOW, list(ROAD, "Road trip", theirs))], &[ROAD]), (made_now, 2));
            }
            assert_eq!(titles_of(&library, mine), more);
        }
    }
}

#[test]
fn a_list_another_app_left_as_it_was_is_the_phone_s() {
    // Until it is changed there, the web player's file says what the phone's did: when it was last changed.
    for (songs, changed_at) in [(&["Alpha", "Beta"][..], NOW + 10), (&["Alpha", "Beta", "Gamma", "Delta"], NOW + 20)] {
        let mut library = Library::open_in_memory().unwrap();
        import_web(&mut library, &[at(NOW, NOW + 10, list("app-5", "Road trip", &["Alpha", "Beta", "Gamma"]))]);
        assert_eq!(cable(&mut library, &[at(NOW, changed_at, list(ROAD, "Road trip", songs))], &[ROAD]), (0, 1));
        assert_eq!(titles_of(&library, only(&library)), songs);
    }
}

#[test]
fn a_service_s_list_renamed_here_is_the_listener_s() {
    let (kept, next): (&[&str], &[&str]) = (&["Alpha", "Beta", "Gamma"], &["Delta", "Epsilon"]);
    let brought = [made(NOW, list("app-5", "Discover Weekly", kept))];
    for mut library in [computer(&brought), beta_3_computer("renamed", &brought)] {
        let mine = only(&library);
        library.rename_playlist(mine, "Best of December", NOW + 100).unwrap();
        // The cable while the songs are the same, then with the next week's.
        for (songs, made_now) in [(kept, 1), (next, 0)] {
            assert_eq!(cable(&mut library, &[made(NOW, list(ROAD, "Discover Weekly", songs))], &[ROAD]), (made_now, 2));
        }
        assert_eq!(lists(&library)[0], ("Best of December".to_string(), strings(kept)));
    }
}

#[test]
fn a_name_the_account_gave_a_list_is_no_change_of_the_listener_s() {
    let (songs, others): (&[&str], &[&str]) = (&["Alpha", "Beta"], &["Gamma"]);
    let renamed = |by_account: bool, name: &str, now: &[&str]| {
        let mut library = computer(&[made(NOW, list("app-5", "Weekly", songs))]);
        let weekly = only(&library);
        if by_account {
            library.mirror_rename_playlist(weekly, name, NOW + 100).unwrap();
        } else {
            library.rename_playlist(weekly, name, NOW + 100).unwrap();
        }
        cable(&mut library, &[made(NOW, list(ROAD, "Weekly", now))], &[ROAD])
    };
    // The second of two with one name, whatever its songs are by now.
    assert_eq!(renamed(true, "Weekly (computer)", others), (0, 1));
    // One that an earlier version renamed, which doesn't say who did: by the account's words for it, and the same songs.
    for (name, made_now) in [("Weekly (computer)", 0), ("Weekly (web 2)", 0), ("Weekly computer", 1), ("Weekly (old)", 1)] {
        assert_eq!(renamed(false, name, songs).0, made_now, "{name}");
    }
    assert_eq!(renamed(false, "Weekly (computer)", others), (1, 2));
}

#[test]
fn a_long_name_the_account_cuts_has_no_two_spaces() {
    let mut library = Library::open_in_memory().unwrap();
    let id = library.create_playlist("Gym", NOW).unwrap();
    library.mirror_rename_playlist(id, "Did not stop there  (computer)", NOW).unwrap();
    assert_eq!(lists(&library)[0].0, "Did not stop there (computer)");
}

#[test]
fn the_phone_s_next_file_is_no_change_of_the_listener_s() {
    let mut library = computer(&[made(NOW, list("app-5", "Weekly", &["Alpha"]))]);
    assert_eq!(import(&mut library, &[at(NOW, NOW + 9, list("app-5", "Weekly", &["Alpha", "Beta"]))]), (0, 1));
    assert_eq!(cable(&mut library, &[at(NOW, NOW + 19, list(ROAD, "Weekly", &["Gamma"]))], &[ROAD]), (0, 1));
}

#[test]
fn a_song_put_in_and_taken_out_again_is_no_change() {
    let mut library = computer(&[made(NOW, list("app-5", "Weekly", &["Alpha", "Beta"]))]);
    let weekly = only(&library);
    put_in(&mut library, weekly, "Mine");
    library.remove_from_playlist(weekly, 2, NOW + 200).unwrap();
    assert_eq!(cable(&mut library, &[made(NOW, list(ROAD, "Weekly", &["Alpha", "Beta"]))], &[ROAD]), (0, 1));
}

#[test]
fn a_service_s_list_that_beta_3_took_in_is_the_phone_s_until_it_is_changed_here() {
    let sent = [made(NOW, list("app-5", "Weekly", &["Alpha", "Beta"]))];
    let gained = [at(NOW, NOW + 99, list(ROAD, "Weekly", &["Alpha", "Beta", "Gamma"]))];
    assert_eq!(cable(&mut beta_3_computer("gained", &sent), &gained, &[ROAD]), (0, 1));
    let mut library = beta_3_computer("changed", &sent);
    let mine = only(&library);
    put_in(&mut library, mine, "Mine");
    assert_eq!(cable(&mut library, &gained, &[ROAD]), (1, 2));
    assert_eq!(titles_of(&library, mine), ["Alpha", "Beta", "Mine"]);
}

#[test]
fn a_service_s_old_list_is_found_by_half_of_the_songs() {
    for (was, now) in [(&["Alpha", "Beta", "Gamma"][..], &["Beta", "Gamma", "Delta"][..]), (&[], &["Alpha"])] {
        let mut library = computer(&[made(OLD, list("app-5", "Weekly", was))]);
        assert_eq!(cable(&mut library, &[at(OLD, NOW, list(ROAD, "Weekly", now))], &[ROAD]), (0, 1));
        assert_eq!(titles_of(&library, only(&library)), now);
    }
}

#[test]
fn a_song_in_common_makes_no_old_playlist_a_service_s_list() {
    let own: &[&str] = &["Mine 1", "Mine 2", "Both"];
    let theirs = || made(OLD, list(ROAD, "Chill", &["One", "Two", "Both"]));
    // The listener's own is deleted on the phone, or is there only as the account's copy.
    let copy = made(NOW, list(&format!("custom_sync_{M1}"), "Chill", own));
    for sent in [vec![theirs()], vec![copy, theirs()]] {
        let mut library = computer(&[made(OLD, list("app-3", "Chill", own))]);
        let mine = only(&library);
        to_account(&mut library, mine, M1);
        assert_eq!(cable(&mut library, &sent, &[ROAD]), (1, 2));
        assert_eq!(titles_of(&library, mine), own);
    }
}

#[test]
fn a_service_s_list_takes_no_playlist_s_place_by_most_of_its_songs() {
    let (own, theirs): (&[&str], &[&str]) = (&["Mine", "Both 1", "Both 2"], &["Theirs", "Both 1", "Both 2"]);
    // One of its name made at another time; one of the old time that came by cable, which said whose it was; and one of another name.
    for (id, name, made_at, by_cable) in [("app-3", "Chill", NOW, false), ("custom_1", "Chill", OLD, true), ("app-3", "Mine", OLD, false)] {
        let here = list(id, name, own);
        let mut library = Library::open_in_memory().unwrap();
        if by_cable {
            cable(&mut library, &[made(made_at, here)], &[]);
        } else {
            import(&mut library, &[made(made_at, here)]);
        }
        let mine = only(&library);
        assert_eq!(cable(&mut library, &[made(OLD, list(ROAD, "Chill", theirs))], &[ROAD]), (1, 2));
        assert_eq!(titles_of(&library, mine), own);
    }
}

#[test]
fn a_service_s_list_is_no_other_one_made_at_its_moment() {
    // Two here were made then, and neither has its name; and one of its name, but YouTube's.
    let mut library = computer(&[made(NOW, list("app-1", "Gym", &["Alpha"])), made(NOW, list("app-2", "Chill", &["Beta"]))]);
    assert_eq!(cable(&mut library, &[made(NOW, list(ROAD, "Weekly", &["Gamma"]))], &[ROAD]), (1, 3));
    let mut library = Library::open_in_memory().unwrap();
    cable(&mut library, &[made(NOW, list(TUBE, "Weekly", &["Alpha"]))], &[TUBE]);
    assert_eq!(cable(&mut library, &[made(NOW, list(ROAD, "Weekly", &["Gamma"]))], &[ROAD]), (1, 2));
}

#[test]
fn own_and_a_service_s_of_one_name_and_old_time_stay_what_they_are() {
    let (own, theirs): (&[&str], &[&str]) = (&["Mine", "Both 1", "Both 2"], &["Theirs", "Both 1", "Both 2"]);
    let mut library = computer(&[made(OLD, list("app-3", "Chill", own))]);
    let sent = [made(OLD, list("custom_1", "Chill", own)), made(OLD, list(ROAD, "Chill", theirs))];
    assert_eq!(cable(&mut library, &sent, &[ROAD]), (1, 2));
    assert_eq!(lists(&library), [own, theirs].map(|songs| ("Chill".to_string(), strings(songs))));
}

#[test]
fn a_stash_mix_sent_by_its_number_stays_one() {
    // Another phone's playlist has the number, and keeps it.
    let mut library = computer(&[made(NOW + 5, list("app-9", "Focus", &["Eta"]))]);
    let focus = only(&library);
    for (day, songs) in (0..).zip([["Alpha", "Beta"], ["Gamma", "Delta"], ["Epsilon", "Zeta"]]) {
        let sent = [at(NOW, NOW + day, list("app-9", "Stash Mix 1", &songs))];
        assert_eq!(cable(&mut library, &sent, &["app-9"]).1, 2, "day {day}");
    }
    assert_eq!(external_id(&library, focus), "app-9");
}

#[test]
fn a_list_that_was_here_before_the_cable_stays_known_as_one() {
    let sent = [made(NOW, list("app-5", "Weekly", &["Alpha"]))];
    let bare = Library::open_in_memory().unwrap();
    for (mut library, was_here) in [(computer(&sent), true), (beta_3_computer("was-here", &sent), true), (bare, false)] {
        for _ in 0..2 {
            cable(&mut library, &[made(NOW, list(ROAD, "Weekly", &["Alpha"]))], &[ROAD]);
            assert_eq!(library.was_here_whole(only(&library), ROAD).unwrap(), was_here);
        }
    }
    // A Stash Mix came by cable, by a number that another phone's playlist has here.
    let mut library = computer(&[made(NOW + 5, list("app-9", "Focus", &["Eta"]))]);
    cable(&mut library, &[made(NOW, list("app-9", "Stash Mix 1", &["Alpha"]))], &["app-9"]);
    let mix = library.playlists().unwrap()[1].id;
    assert!(!library.was_here_whole(mix, "app-9").unwrap());
}

#[test]
fn a_service_s_list_in_a_computer_s_file_is_not_the_listener_s_own() {
    let mut library = Library::open_in_memory().unwrap();
    let own = library.create_playlist("Chill", NOW).unwrap();
    for title in ["Alpha", "Beta", "Gamma"] {
        put_in(&mut library, own, title);
    }
    let theirs = web_file(&[made(NOW + 9, list(ROAD, "Chill", &["Alpha", "Beta", "Gamma", "Delta"]))]);
    assert_eq!(import_file(&mut library, &Incoming { generator: Some("Stash desktop 0.1.0".into()), ..theirs }), (1, 0));
    assert_eq!(titles_of(&library, own).len(), 3);
}

#[test]
fn put_in_the_account_a_service_s_list_goes_on_changing() {
    let mut library = computer(&[made(NOW, list("app-5", "Weekly", &["Alpha", "Beta"]))]);
    let weekly = only(&library);
    from_account(&mut library, Some(weekly), M1, "Weekly", &["Alpha", "Beta"]);
    assert_eq!(cable(&mut library, &[at(NOW, NOW + 99, list(ROAD, "Weekly", &["Gamma"]))], &[ROAD]), (0, 1));
}

// ------------------------------------------------------------------------------------------------ such a list, and the account's

#[test]
fn a_service_s_list_that_the_account_brought_first_is_here_once() {
    let mut library = Library::open_in_memory().unwrap();
    let road = from_account(&mut library, None, M1, "Road trip", &["Alpha", "Beta"]);
    let kept = HashSet::from([ROAD.to_string()]);
    // Then it goes on changing with the service's.
    for songs in [&["Alpha", "Beta"][..], &["Gamma"]] {
        let sent = [made(NOW, list(ROAD, "Road trip", songs))];
        assert_eq!(library.playlists_here(&sent, &kept).unwrap()[ROAD], road, "the screen that asks says so too");
        assert_eq!(cable(&mut library, &sent, &[ROAD]), (0, 1));
        assert_eq!((titles_of(&library, road), external_id(&library, road)), (strings(songs), ROAD.to_string()));
    }
}

#[test]
fn the_account_s_playlist_is_a_service_s_list_only_with_its_name_and_just_its_songs() {
    let songs: &[&str] = &["Alpha", "Beta"];
    for (account, name, here, theirs) in [
        (true, "Road trip", songs, &["Alpha", "Beta", "Gamma"][..]),
        (true, "Road trip", &["Alpha", "Beta", "Gamma"], songs),
        (true, "Roads", songs, songs),
        (true, "Road trip", &[], &[]),
        (false, "Road trip", songs, songs),
    ] {
        let mut library = Library::open_in_memory().unwrap();
        let mine = from_account(&mut library, None, M1, name, here);
        if !account {
            library.mirror_clear(&mut Saved::default()).unwrap();
        }
        assert_eq!(cable(&mut library, &[made(NOW, list(ROAD, "Road trip", theirs))], &[ROAD]), (1, 2), "{account} {name} {theirs:?}");
        assert_eq!(titles_of(&library, mine), here);
    }
    // Nor when it is the copy of another list, or someone else's mix.
    let sent = [made(NOW, list(ROAD, "Road trip", songs))];
    let mut library = Library::open_in_memory().unwrap();
    from_account(&mut library, None, M1, "Road trip", songs);
    copies(&mut library, &[(M1, TUBE)]);
    assert_eq!(cable(&mut library, &sent, &[ROAD]), (1, 2));
    let follow = Some(Follow { id: "abcd1234".into(), version: 1 });
    let mix = LocalVersion { name: "Road trip".into(), items: songs.iter().map(|t| wire(t)).collect(), follow, ..LocalVersion::default() };
    let mut library = Library::open_in_memory().unwrap();
    library.mirror_put_playlist(None, M1, &mix).unwrap();
    assert_eq!(cable(&mut library, &sent, &[ROAD]), (1, 2));
}

#[test]
fn a_playlist_that_this_computer_put_in_the_account_is_no_service_s_list() {
    let mut library = Library::open_in_memory().unwrap();
    let mine = library.create_playlist("Road trip", NOW).unwrap();
    put_in(&mut library, mine, "Alpha");
    to_account_from_here(&mut library, mine, M1);
    road(&mut library, &["Alpha"]);
    road(&mut library, &["Beta"]);
    assert_eq!(lists(&library), [["Alpha"], ["Beta"]].map(|songs| ("Road trip".to_string(), strings(&songs))));
}

#[test]
fn what_was_kept_of_a_mix_is_never_taken_for_the_mix() {
    for id in MIXES {
        let mut library = Library::open_in_memory().unwrap();
        let kept = from_account(&mut library, None, M1, "Mix", &["Alpha"]);
        for songs in [["Alpha"], ["Beta"]] {
            cable(&mut library, &[list(id, "Mix", &songs)], &[id]);
        }
        assert_eq!((lists(&library).len(), titles_of(&library, kept)), (2, strings(&["Alpha"])), "{id}");
    }
}

#[test]
fn another_computer_s_file_says_which_playlist_is_a_service_s_list() {
    let mut library = Library::open_in_memory().unwrap();
    from_account(&mut library, None, M1, "Road trip", &["Alpha", "Beta"]);
    let theirs = web_file(&[made(NOW, list(ROAD, "Road trip", &["Alpha", "Beta"]))]);
    assert_eq!(import_file(&mut library, &Incoming { generator: Some("Stash desktop 0.1.0".into()), ..theirs }), (0, 0));
    // So the cable finds it with the next week's songs.
    assert_eq!(cable(&mut library, &[made(NOW, list(ROAD, "Road trip", &["Gamma"]))], &[ROAD]), (0, 1));
}

#[test]
fn the_phone_s_own_playlist_comes_before_a_service_s_of_its_name_and_songs() {
    let songs: &[&str] = &["Alpha", "Beta"];
    let own = made(NOW, list("custom_1", "Road trip", songs));
    let theirs = |songs| made(NOW + 5, list(ROAD, "Road trip", songs));
    for sent in [[own.clone(), theirs(songs)], [theirs(songs), own.clone()]] {
        let mut library = Library::open_in_memory().unwrap();
        let mine = from_account(&mut library, None, M1, "Road trip", songs);
        assert_eq!(cable(&mut library, &sent, &[ROAD]), (1, 2));
        assert_eq!(cable(&mut library, &[own.clone(), theirs(&["Gamma"])], &[ROAD]), (0, 2));
        assert_eq!((titles_of(&library, mine), lists(&library)[1].1.clone()), (strings(songs), strings(&["Gamma"])));
    }
}

#[test]
fn a_service_s_list_the_phone_got_back_from_the_account_is_here_once() {
    let songs: &[&str] = &["Alpha", "Beta"];
    let back = |songs: &[&str]| made(NOW + 9, list(&format!("custom_sync_{M1}"), "Road trip", songs));
    let mut library = Library::open_in_memory().unwrap();
    let road = from_account(&mut library, None, M1, "Road trip", songs);
    for theirs in [songs, &["Gamma"]] {
        assert_eq!(cable(&mut library, &[back(songs), made(NOW, list(ROAD, "Road trip", theirs))], &[ROAD]), (0, 1));
        assert_eq!(titles_of(&library, road), theirs);
    }
    // With a song of the listener's in it by now it is another.
    let mut library = Library::open_in_memory().unwrap();
    from_account(&mut library, None, M1, "Road trip", songs);
    assert_eq!(cable(&mut library, &[back(&["Alpha", "Beta", "Mine"]), made(NOW, list(ROAD, "Road trip", songs))], &[ROAD]), (1, 2));
    assert_eq!(lists(&library)[0].1, ["Alpha", "Beta", "Mine"]);
}

#[test]
fn a_service_s_list_that_the_phone_s_file_found_here_is_found_by_cable() {
    let mut library = Library::open_in_memory().unwrap();
    from_account(&mut library, None, M1, "Road trip", &["Alpha", "Beta"]);
    assert_eq!(import(&mut library, &[made(NOW, list("app-5", "Road trip", &["Alpha", "Beta"]))]), (0, 0));
    assert_eq!(cable(&mut library, &[at(NOW, NOW + 9, list(ROAD, "Road trip", &["Alpha", "Beta", "Gamma"]))], &[ROAD]), (0, 1));
}

#[test]
fn the_account_learns_which_of_its_playlists_are_copies_of_a_service_s_lists() {
    let songs: &[&str] = &["Alpha", "Beta"];
    let mut library = computer(&[made(NOW, list("app-5", "Weekly", songs))]);
    let mine = only(&library);
    from_account(&mut library, None, M1, "Road trip", songs);
    // This computer put the first there, and says so itself.
    let mut record = Record::new("s_space");
    record.map = BTreeMap::from([(M2.to_string(), mine), (M1.to_string(), library.mirror_ids().unwrap()[M1])]);
    record.mine = BTreeSet::from([M2.to_string()]);
    library.mirror_save(&mut Saved::default(), &record).unwrap();
    // A run with the account is on while the phone's library comes in, and saves what it had read before.
    let mut saved = Saved::default();
    let on = library.mirror_load(&mut saved).unwrap().unwrap();
    let weekly = "spotify-37i9dQZEVXcJZyENOWUFo7";
    let sent = [made(NOW, list(weekly, "Weekly", songs)), made(NOW + 9, list(ROAD, "Road trip", songs))];
    assert_eq!(cable(&mut library, &sent, &[weekly, ROAD]), (0, 2));
    library.mirror_save(&mut saved, &on).unwrap();
    assert_eq!(library.mirror_load(&mut saved).unwrap().unwrap().copies, BTreeSet::from([M1.to_string()]));
}

#[test]
fn a_song_in_common_says_it_only_of_the_account_s_own() {
    let phone_s = |id: &str, songs: &[&str]| [made(NOW + 9, list(id, "Gym", songs))];
    let all: &[&str] = &["Alpha", "Beta", "Gamma", "Delta"];
    // Made here and in no account; and a copy another computer made of a service's list, for the phone's own by file.
    let mut library = Library::open_in_memory().unwrap();
    let mine = library.create_playlist("Gym", NOW).unwrap();
    put_in(&mut library, mine, "Alpha");
    assert_eq!(cable(&mut library, &phone_s("custom_1", all), &[]), (1, 2));
    let mut library = Library::open_in_memory().unwrap();
    from_account(&mut library, None, M1, "Gym", all);
    copies(&mut library, &[(M1, ROAD)]);
    assert_eq!(import(&mut library, &phone_s("app-3", &["Alpha"])), (1, 0));
    // One of the account's own is the phone's by it.
    let mut library = Library::open_in_memory().unwrap();
    from_account(&mut library, None, M1, "Gym", all);
    assert_eq!(import(&mut library, &phone_s("app-3", &["Alpha"])), (0, 0));
}

// ------------------------------------------------------------------------------------------------ the listener's songs in such a list

#[test]
fn a_song_put_into_the_account_s_playlist_stays_when_the_cable_comes_again() {
    // It is a list of Spotify's by its name and its songs. The song is put in on the web.
    let mut library = Library::open_in_memory().unwrap();
    let id = from_account(&mut library, None, M1, "Road trip", &["Alpha", "Beta"]);
    road(&mut library, &["Alpha", "Beta"]);
    from_account(&mut library, Some(id), M1, "Road trip", &["Alpha", "Beta", "Mine"]);
    road(&mut library, &["Alpha", "Beta"]);
    assert_eq!(lists(&library), [("Road trip".to_string(), strings(&["Alpha", "Beta", "Mine"]))]);
}

#[test]
fn a_song_put_in_here_stays_cable_after_cable() {
    let (mut library, id) = road_with_mine();
    for songs in [&["Alpha", "Beta", "Gamma"][..], &["Alpha", "Beta"], &["Delta"]] {
        road(&mut library, songs);
        assert_eq!(titles_of(&library, id), [songs, &["Mine"]].concat());
    }
}

#[test]
fn a_song_put_in_stays_on_a_new_computer_that_gets_this_one_s_file() {
    let sent = |songs: &[&str]| [at(NOW, NOW + 9, list(ROAD, "Road trip", songs))];
    let mut old = Library::open_in_memory().unwrap();
    cable(&mut old, &sent(&["Alpha", "Beta"]), &[ROAD]);
    let id = only(&old);
    put_in(&mut old, id, "Mine");
    // Neither the next cable nor the one after it finds anything new on the phone.
    for _ in 0..2 {
        cable(&mut old, &sent(&["Alpha", "Beta"]), &[ROAD]);
    }
    let file = old.export(NOW + 200, "Stash for desktop").unwrap();
    let mut new = Library::open_in_memory().unwrap();
    new.import(&web_library::read(file.to_string().as_bytes(), NOW + 200).unwrap()).unwrap();
    cable(&mut new, &sent(&["Alpha", "Beta"]), &[ROAD]);
    assert_eq!(lists(&new), [("Road trip".to_string(), strings(&["Alpha", "Beta", "Mine"]))]);
}

#[test]
fn a_song_whose_title_was_corrected_here_is_there_once() {
    let tube = |titles: &[&str]| {
        let songs = titles.iter().map(|t| Song { refs: vec![("youtube".into(), format!("yt-{t}"))], ..song(t) });
        Playlist { items: songs.collect(), ..list(TUBE, "Chill", &[]) }
    };
    let (mut library, path) = on_disk("corrected");
    cable(&mut library, &[tube(&["Alpha", "Beta"])], &[TUBE]);
    let id = only(&library);
    put_in(&mut library, id, "Mine");
    // As the tag editor leaves it: the same song, with other words.
    let correct = "UPDATE tracks SET title = 'Beta, corrected', words_key = 'beta corrected' WHERE title = 'Beta'";
    assert_eq!(rusqlite::Connection::open(path).unwrap().execute(correct, []).unwrap(), 1);
    assert_eq!(titles_of(&library, id), ["Alpha", "Beta, corrected", "Mine"]);
    for _ in 0..2 {
        cable(&mut library, &[tube(&["Alpha", "Beta"])], &[TUBE]);
        assert_eq!(titles_of(&library, id), ["Alpha", "Beta", "Mine"]);
    }
}

#[test]
fn songs_put_in_come_last_in_the_order_they_have_here() {
    let (mut library, id) = road_with_mine();
    put_in(&mut library, id, "Mine too");
    library.move_in_playlist(id, 3, 0, NOW + 200).unwrap();
    road(&mut library, &["Beta", "Alpha"]);
    assert_eq!(titles_of(&library, id), ["Beta", "Alpha", "Mine too", "Mine"]);
}

#[test]
fn a_song_put_in_that_the_service_has_too_by_now_is_there_once() {
    let (mut library, id) = road_with_mine();
    road(&mut library, &["Mine", "Alpha"]);
    assert_eq!(titles_of(&library, id), ["Mine", "Alpha"]);
}

#[test]
fn a_song_taken_out_of_a_service_s_list_comes_back() {
    let (mut library, id) = road_with_mine();
    library.remove_from_playlist(id, 0, NOW + 200).unwrap();
    road(&mut library, &["Alpha", "Beta"]);
    assert_eq!(titles_of(&library, id), ["Alpha", "Beta", "Mine"]);
}

#[test]
fn with_only_the_downloaded_songs_the_listener_s_stay() {
    let (mut library, id) = road_with_mine();
    road_downloaded(&mut library, &["Alpha", "Beta"], &["Beta"]);
    assert_eq!(titles_of(&library, id), ["Beta", "Mine"]);
}

#[test]
fn a_song_that_was_not_downloaded_is_the_service_s_too() {
    // So the cable that makes the list says, and so does each one after it.
    for cables in [1, 2] {
        let mut library = Library::open_in_memory().unwrap();
        for _ in 0..cables {
            road_downloaded(&mut library, &["Alpha", "Beta"], &["Beta"]);
        }
        let id = only(&library);
        // Another computer has all of them. Then the service drops one.
        from_account(&mut library, Some(id), M1, "Road trip", &["Alpha", "Beta"]);
        road(&mut library, &["Beta"]);
        assert_eq!(titles_of(&library, id), ["Beta"], "{cables}");
    }
}

#[test]
fn a_song_that_the_service_has_too_by_now_goes_when_it_is_not_downloaded() {
    let (mut library, id) = road_with_mine();
    road_downloaded(&mut library, &["Alpha", "Mine"], &["Alpha"]);
    assert_eq!(titles_of(&library, id), ["Alpha"]);
}

#[test]
fn a_file_that_took_a_song_s_place_is_the_service_s_song() {
    // It has the song's name, or another one and its ISRC, which the library had from elsewhere.
    for (title, isrc) in [("Alpha", None), ("Alpha (Remastered)", Some("USRC17607839"))] {
        let mut library = Library::open_in_memory().unwrap();
        library.adopt_songs(&[Song { isrc: isrc.map(String::from), ..song("Alpha") }]).unwrap();
        road(&mut library, &["Alpha", "Beta"]);
        let id = only(&library);
        add_file(&mut library, title, "The Band", isrc);
        // The account's version is written with the library's songs, of which the file is the first now.
        let back = library.mirror_playlist(id).unwrap().unwrap();
        library.mirror_put_playlist(Some(id), M1, &back).unwrap();
        assert_eq!(titles_of(&library, id), [title, "Beta"]);
        road(&mut library, &["Beta"]);
        assert_eq!(titles_of(&library, id), ["Beta"]);
    }
}

#[test]
fn nothing_put_into_a_mix_stays() {
    for id in MIXES {
        let mut library = Library::open_in_memory().unwrap();
        cable(&mut library, &[list(id, "Mix", &["Alpha"])], &[id]);
        let mix = only(&library);
        put_in(&mut library, mix, "Mine");
        cable(&mut library, &[list(id, "Mix", &["Beta"])], &[id]);
        assert_eq!(titles_of(&library, mix), ["Beta"], "{id}");
    }
}

#[test]
fn what_only_another_computer_s_copy_has_stays() {
    // Nothing says whether the listener put it in there.
    let mut library = Library::open_in_memory().unwrap();
    let id = from_account(&mut library, None, M1, "Road trip", &["Mine", "Alpha"]);
    copies(&mut library, &[(M1, ROAD)]);
    road(&mut library, &["Alpha", "Beta"]);
    assert_eq!(titles_of(&library, id), ["Alpha", "Beta", "Mine"]);
}

#[test]
fn a_list_that_beta_3_got_by_cable_is_replaced_once_more() {
    let (mut library, path) = on_disk("by-cable");
    road(&mut library, &["Alpha", "Beta"]);
    let id = only(&library);
    // It didn't keep what the cable brought.
    rusqlite::Connection::open(path).unwrap().execute_batch("DELETE FROM settings").unwrap();
    road(&mut library, &["Beta"]);
    assert_eq!(titles_of(&library, id), ["Beta"]);
}

#[test]
fn a_deleted_list_says_nothing_of_the_one_after_it() {
    let (mut library, id) = road_with_mine();
    library.delete_playlist(id).unwrap();
    // In another computer's file the listener put in a song that the deleted one had from the service.
    import_web(&mut library, &[list(ROAD, "Road trip", &["Beta", "Alpha"])]);
    road(&mut library, &["Beta"]);
    assert_eq!(lists(&library), [("Road trip".to_string(), strings(&["Beta", "Alpha"]))]);
}

// ------------------------------------------------------------------------------------------------ while a folder is scanned

#[test]
fn an_import_waits_for_a_scan_that_is_writing() {
    let (mut library, path) = on_disk("scan");
    import(&mut library, &[made(NOW, list("app-1", "Gym", &["Alpha"]))]);
    let scan = rusqlite::Connection::open(path).unwrap();
    scan.execute_batch("BEGIN IMMEDIATE; UPDATE playlists SET position = position + 1;").unwrap();
    let ends = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(300));
        scan.execute_batch("COMMIT").unwrap();
    });
    assert_eq!(import(&mut library, &[made(NOW, list("app-1", "Gym", &["Alpha", "Beta"]))]), (0, 1));
    ends.join().unwrap();
}

// ------------------------------------------------------------------------------------------------ plays

#[test]
fn a_play_the_phone_got_from_this_computer_counts_once() {
    let mut library = Library::open_in_memory().unwrap();
    let heard = |title: &str, at: i64| Heard {
        source: "youtube".into(),
        track: format!("yt-{title}"),
        title: title.into(),
        artist: "The Band".into(),
        album: None,
        duration_ms: Some(200_000),
        art: None,
        played_at_ms: at,
    };
    let counted = |library: &Library| library.library_stats(5).unwrap().totals.plays;
    // Streamed here, not in the library; the phone has it from the account and sends it back with its own.
    library.record_heard(&heard("Streamed", NOW)).unwrap();
    library.mirror_add_plays(&[PlayRec { s: wire("On the phone"), played_at: NOW - 5, origin: Some("d_phonephonephone".into()) }]).unwrap();
    let plays = vec![(song("Streamed"), NOW), (song("On the phone"), NOW - 5), (song("Streamed"), NOW - 9)];
    let sent = Incoming { source: "web-library", plays, ..Incoming::default() };
    let summary = library.import(&sent).unwrap();
    assert_eq!((summary.plays_added, summary.plays_already), (2, 1));
    assert_eq!(counted(&library), 3);
    assert!(library.mirrored_plays_at(0, 10).unwrap().is_empty());
    assert_eq!((library.history_at(0, 10).unwrap().len(), library.heard_at(0, 10).unwrap().len()), (2, 1));

    // One that an earlier build brought back is there twice, until the next send.
    library.record_heard(&heard("Streamed", NOW - 9)).unwrap();
    assert_eq!(counted(&library), 4);
    assert_eq!(library.import(&sent).unwrap().plays_added, 0);
    assert_eq!(counted(&library), 3);
}
