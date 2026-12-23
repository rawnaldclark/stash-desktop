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

const NOW: i64 = 1_800_000_000_000;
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
    let by_file = [list("app-1", "Night drive", night), list("app-2", "gym", &["Delta"]), list("app-3", "New", &[])];
    let by_cable = [list("custom_1", "Night drive", night), list("custom_2", "Gym", &["Delta"]), list("custom_3", "New", &[])];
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
        // It goes by the cable's id, the same in every send; never by a number.
        assert_eq!(external_id(&library, first), "custom_1");
        assert_eq!(library.mirror_ids().unwrap()[M1], first);
        // Signed out, the cable still knows it, however it has changed; the file does while it is the same.
        library.mirror_clear(&mut Saved::default()).unwrap();
        assert_eq!(import(&mut library, &by_file), (0, 0));
        assert_eq!(import(&mut library, &[list("custom_1", "Nights", &["Alpha", "One", "Two", "Three"])]), (0, 3));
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
fn a_number_is_the_same_playlist_with_when_it_was_made_or_its_name_or_half_the_songs() {
    let mut library = Library::open_in_memory().unwrap();
    let ab: &[&str] = &["Alpha", "Beta"];
    assert_eq!(import(&mut library, &[list("app-1", "Gym", ab), made(NOW, list("app-2", "Discover Weekly", ab))]), (2, 0));
    let weekly = library.playlists().unwrap()[1].id;
    // Renamed on the phone, with as many new songs; the same name with every song another.
    assert_eq!(import(&mut library, &[list("app-1", "Morning run", &["Alpha", "Beta", "One", "Two"])]), (0, 2));
    assert_eq!(import(&mut library, &[list("app-1", "gym!", &["Three"])]), (0, 1));
    // Renamed here in a clash of names, and every song another since: by when it was made.
    from_account(&mut library, Some(weekly), M1, "Discover Weekly (computer)", ab);
    assert_eq!(import(&mut library, &[made(NOW, list("app-2", "Discover Weekly", &["Four", "Five"]))]), (0, 2));
    // None of the three: another playlist.
    assert_eq!(import(&mut library, &[made(NOW, list("app-1", "Sleep", &["Alpha", "Six", "Seven"]))]), (1, 0));
    assert_eq!(library.playlists().unwrap().len(), 3);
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
}

#[test]
fn a_list_the_phone_keeps_is_the_copy_another_computer_made_of_it() {
    let mut library = Library::open_in_memory().unwrap();
    let weekly = "spotify-37i9dQZEVXcJZyENOWUFo7";
    let copy = from_account(&mut library, None, M1, "Discover Weekly", &["Alpha", "Beta"]);
    let mut record = Record::new("s_space");
    let mut config = MirrorConfig::off(Hlc(9, 0, "d_computercompute".into()));
    config.ids = vec![M1.into()];
    config.from = BTreeMap::from([(M1.to_string(), weekly.to_string())]);
    record.config = Some(config);
    record.map = library.mirror_ids().unwrap();
    library.mirror_save(&mut Saved::default(), &record).unwrap();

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
    let whole = [list("custom_1", "Gym", all), list("custom_2", "Gym", &all[..4])];
    // The second one only, and of its songs the one that is downloaded.
    let some = file(&[list("custom_2", "Gym", &all[..1])]);
    let summary = library.import_mirroring(&some, &HashSet::new(), &whole).unwrap();
    assert_eq!((summary.playlists_added, summary.playlist_songs_added), (0, 0));
    assert_eq!(external_id(&library, most), "custom_2");
    assert!(external_id(&library, gym).starts_with("desk-"));
}

#[test]
fn a_file_this_computer_wrote_before_finds_its_playlists_after_the_phone_s_came_in() {
    let mut library = Library::open_in_memory().unwrap();
    from_account(&mut library, None, M1, "Night drive", &["Alpha", "Beta"]);
    let mine = library.create_playlist("Made here", NOW).unwrap();
    let written = library.export(NOW, "test").unwrap().to_string();
    assert_eq!(import(&mut library, &[list("custom_1", "Night drive", &["Alpha", "Beta"])]), (0, 0));
    let back = web_library::read(written.as_bytes(), NOW).unwrap();
    assert_eq!(library.import(&back).unwrap().playlists_added, 0);
    // Nor does another computer's file take this one's ids.
    let id = external_id(&library, mine);
    assert_eq!(import(&mut library, &[list("desk-1-1", "Made here", &[])]), (0, 0));
    assert_eq!(external_id(&library, mine), id);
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
