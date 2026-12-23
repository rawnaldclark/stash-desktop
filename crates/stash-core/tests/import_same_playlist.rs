//! Which playlist here each of a file's is (stash-core `import/same_playlist.rs`), on scratch libraries: whoever signed in to
//! their Stash account before bringing the phone's library in gets no playlist twice, and no playlist gets another's songs.

use std::collections::{BTreeMap, HashSet};

use serde_json::json;
use stash_core::Library;
use stash_core::import::{Incoming, Playlist, Song, Summary, web_library};
use stash_core::link::mirror::clock::Hlc;
use stash_core::link::mirror::library::LocalVersion;
use stash_core::link::mirror::merge::PlayRec;
use stash_core::link::mirror::record::{Record, Saved};
use stash_core::link::mirror::song::{MSong, song_in};
use stash_core::link::mirror::wire::MirrorConfig;
use stash_core::lists::Heard;

/// To the millisecond, as the phone keeps when a playlist was made.
const NOW: i64 = 1_700_000_000_007;
/// When every playlist of a phone was made that had it before the app kept that: the second it was updated.
const OLD: i64 = 1_700_000_000_000;
const M1: &str = "m_AAAAAAAAAAAAAAAA";
const M2: &str = "m_BBBBBBBBBBBBBBBB";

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

/// `list`, made on its phone at `made`.
fn made(made: i64, list: Playlist) -> Playlist {
    Playlist { created_at_ms: Some(made), ..list }
}

fn file(playlists: &[Playlist]) -> Incoming {
    Incoming { source: "web-library", playlists: playlists.to_vec(), ..Incoming::default() }
}

/// Imports a file with these; the playlists made and the songs added to those that were here.
fn import(library: &mut Library, playlists: &[Playlist]) -> (usize, usize) {
    let Summary { playlists_added, playlist_songs_added, .. } = library.import(&file(playlists)).unwrap();
    (playlists_added, playlist_songs_added)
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
    let mix = Playlist { follow_id: Some("abcd1234".into()), follow_version: Some(1), ..list("app-4", "Shared", &["A", "B"]) };
    let sent = [list("app-1", "Gym", &["A", "B"]), list("app-2", "Discover Weekly", &["A", "B"]), list("app-3", "Everything", &all), mix];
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
    let mut library = Library::open_in_memory().unwrap();
    let mut by_file = made(NOW, list("app-2", "Weekly", before));
    by_file.updated_at_ms = by_file.created_at_ms;
    import(&mut library, &[by_file.clone()]);
    let mine = library.playlists().unwrap()[0].id;
    library.remove_from_playlist(mine, 0, NOW + 100).unwrap();
    let by_cable = Playlist { external_id: weekly.into(), ..by_file };
    for made_now in [1, 0] {
        assert_eq!(cable(&mut library, &[by_cable.clone()], &[weekly]), (made_now, 2));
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
    // By cable it does: such a list is made here, even one with the very same songs.
    let mut library = Library::open_in_memory().unwrap();
    let mine = from_account(&mut library, None, M1, "Daily Mix 1", own);
    let kept: HashSet<String> = ["spotify-37i9dQZF1E39vTG3GurFPW".to_string(), "app-9".to_string()].into();
    for (n, id) in ["spotify-37i9dQZF1E39vTG3GurFPW", "app-9"].into_iter().enumerate() {
        let sent = [list(id, "Daily Mix 1", own)];
        let summary = library.import_mirroring(&file(&sent), &kept, &sent).unwrap();
        assert_eq!((summary.playlists_added, library.playlists().unwrap().len()), (1, n + 2));
    }
    assert_eq!(external_id(&library, mine).split_once('-').unwrap().0, "desk");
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
    // The second one only, and of its songs the one that is downloaded.
    let some = file(&[made(NOW + 1, list("custom_2", "Gym", &all[..1]))]);
    let summary = library.import_mirroring(&some, &HashSet::new(), &whole).unwrap();
    assert_eq!((summary.playlists_added, summary.playlist_songs_added), (0, 0));
    // And the next time it is that one.
    library.mirror_clear(&mut Saved::default()).unwrap();
    assert_eq!(import(&mut library, &[made(NOW + 1, list("custom_2", "Gym", &["One", "Two"]))]), (0, 2));
    assert_eq!((titles_of(&library, gym).len(), titles_of(&library, most).len()), (5, 6));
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
    let road = "spotify-5abcDEFghijKLMnopQRSt1";
    let (renamed, most) = (["G1", "G2", "G3", "One"], ["G1", "G2", "One"]);
    let itself = || list("custom_1", "Gym", gym);
    for (sent, comes) in [
        (vec![list("custom_1", "Gym 2", &renamed)], (0, 1)),
        (vec![list("custom_2", "Gym 2", &renamed), itself()], (1, 2)),
        (vec![list("custom_2", "Gym 2", &most)], (1, 2)),
        (vec![list(road, "Gym", summer)], (1, 2)),
    ] {
        let mut library = Library::open_in_memory().unwrap();
        import(&mut library, &[made(OLD, list("app-1", "Gym", gym))]);
        let sent: Vec<Playlist> = sent.into_iter().map(|p| made(OLD, p)).collect();
        for added in [comes.0, 0] {
            assert_eq!(cable(&mut library, &sent, &[road]), (added, comes.1));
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
    let road = "spotify-5abcDEFghijKLMnopQRSt1";
    let at = |made_at: i64, updated: i64, p: Playlist| Playlist { created_at_ms: Some(made_at), updated_at_ms: Some(updated), ..p };
    let brought = || {
        let mut library = Library::open_in_memory().unwrap();
        import(&mut library, &[at(NOW, NOW + 10, list("app-5", "Road trip", &["Alpha", "Beta", "Gamma"]))]);
        library
    };
    // The newest song taken out on the service; every song another; another name.
    for (name, songs, updated) in [("Road trip", &["Alpha", "Beta"][..], NOW + 5), ("Road trip", &["One"], NOW + 20), ("Roads", &["One"], NOW + 20)] {
        let mut library = brought();
        assert_eq!(cable(&mut library, &[at(NOW, updated, list(road, name, songs))], &[road]), (0, 1));
        assert_eq!(lists(&library), [(name.to_string(), songs.iter().map(|t| t.to_string()).collect())]);
    }
    // The listener added a song here, before the service's got one: theirs stays as it is, and the phone's comes beside it.
    let mut library = brought();
    let mine = library.playlists().unwrap()[0].id;
    let song = library.adopt_songs(&[song("Mine")]).unwrap();
    library.add_to_playlist(mine, &song, NOW + 15).unwrap();
    let sent = [at(NOW, NOW + 20, list(road, "Road trip", &["Alpha", "Beta", "Gamma", "Delta"]))];
    for made_now in [1, 0] {
        assert_eq!(cable(&mut library, &sent, &[road]), (made_now, 2));
    }
    assert_eq!(titles_of(&library, mine), ["Alpha", "Beta", "Gamma", "Mine"]);
    // The file again is the phone's, which has all its songs.
    assert_eq!(import(&mut library, &[at(NOW, NOW + 20, list("app-5", "Road trip", &["Alpha", "Beta", "Gamma", "Delta"]))]), (0, 0));
    assert_eq!((library.playlists().unwrap().len(), titles_of(&library, mine).len()), (2, 4));
}

#[test]
fn a_service_s_list_in_another_player_s_file_is_here_already_while_it_is_the_same() {
    let road = "spotify-5abcDEFghijKLMnopQRSt1";
    let mut library = Library::open_in_memory().unwrap();
    cable(&mut library, &[made(NOW, list(road, "Weekly", &["Alpha", "Beta"]))], &[road]);
    // The web player got it from the account: by an id and a time of its own, and as any playlist.
    for (songs, comes) in [(&["Alpha", "Beta"][..], (0, 0)), (&["Alpha", "Beta", "Mine"], (1, 0)), (&["Alpha", "Beta", "Mine"], (0, 0))] {
        assert_eq!(import(&mut library, &[made(NOW + 5, list("u1Zk3vQ9xYb1Lm", "Weekly", songs))]), comes);
    }
    // What the phone sends is still the one of its own.
    assert_eq!(cable(&mut library, &[made(NOW, list(road, "Weekly", &["Gamma"]))], &[road]), (0, 2));
    let songs = |titles: &[&str]| ("Weekly".to_string(), titles.iter().map(|t| t.to_string()).collect::<Vec<_>>());
    assert_eq!(lists(&library), [songs(&["Gamma"]), songs(&["Alpha", "Beta", "Mine"])]);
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
