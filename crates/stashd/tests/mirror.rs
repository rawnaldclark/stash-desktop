//! Stash accounts' mirror between computers (`stashd/src/mirror.rs`, stash-core `link/mirror/engine.rs`), against the stand-in
//! sync service (`tests/standin`), with the real crypto: two test cores mirror likes, plays and playlists; a delete goes from
//! every device; the first-merge question and its three answers; a rotation by the computer and the snapshot after it; a gap;
//! the unlikes held back; a library copy put back.

mod standin;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use md5::Digest;
use serde_json::{Value, json};
use stash_core::Library;
use stash_core::import::{Incoming, Playlist, Song};
use stash_core::link::account::open_account_key;
use stash_core::link::crypto::{Envelope, b64u, data_key, open, place, seal, sha256};
use stash_core::link::mirror::clock::Hlc;
use stash_core::link::mirror::song::song_in;
use stash_core::link::mirror::wire::{MirrorConfig, MirrorOp, config_doc, ops_doc, read_config, read_ops};

use standin::harness::{account_key, core, core_at, core_cut, core_pausing_deletes, get, post, scratch};
use standin::{LogRow, Peer, Standin};

const PASSWORD: &str = "tulip-lantern-42";
/// Plays are dated before the stand-in's clock starts (1_760_000_000_000).
const PLAYED: i64 = 1_759_990_000_000;

fn sync(base: &str) -> Value {
    let (status, v) = post(base, "/api/mirror/sync", json!({}));
    assert_eq!(status, 200, "{v}");
    v
}

/// Runs the mirror until it reports done (the background run may hold it a moment).
fn synced(base: &str) -> Value {
    let until = Instant::now() + Duration::from_secs(30);
    loop {
        let v = sync(base);
        if v["outcome"] == "done" || Instant::now() > until {
            assert_eq!(v["outcome"], "done", "{v}");
            return v;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// A scratch library with these songs liked (in order, the first liked first), these playlists and these plays.
fn seeded(dir: &Path, liked: &[&str], playlists: &[(&str, &[&str])], plays: &[(&str, i64)]) {
    let mut library = Library::open(&dir.join("library.db")).unwrap();
    let id = |library: &mut Library, title: &str| {
        library.adopt(&Song { title: title.into(), artist: "The Band".into(), duration_ms: Some(200_000), ..Song::default() }).unwrap()
    };
    for (i, t) in liked.iter().enumerate() {
        let row = id(&mut library, t);
        library.set_liked(row, true, 1_000 + i as i64).unwrap();
    }
    for (name, songs) in playlists {
        let pl = library.create_playlist(name, 1_000).unwrap();
        let rows: Vec<i64> = songs.iter().map(|t| id(&mut library, t)).collect();
        library.add_to_playlist(pl, &rows, 1_000).unwrap();
    }
    for (t, at) in plays {
        let row = id(&mut library, t);
        library.record_play(row, *at).unwrap();
    }
}

fn lib(dir: &Path) -> Library {
    Library::open(&dir.join("library.db")).unwrap()
}

fn liked(dir: &Path) -> Vec<String> {
    let mut t: Vec<String> = lib(dir).mirror_liked().unwrap().into_iter().map(|(_, s)| s.title).collect();
    t.sort();
    t
}

fn playlist_named(dir: &Path, name: &str) -> Option<Vec<String>> {
    let library = lib(dir);
    let p = library.playlists().unwrap().into_iter().find(|p| p.name == name)?;
    Some(library.mirror_playlist(p.id).unwrap()?.items.into_iter().map(|s| s.title).collect())
}

fn titles(xs: &[&str]) -> Vec<String> {
    let mut v: Vec<String> = xs.iter().map(|s| s.to_string()).collect();
    v.sort();
    v
}

fn wait_until(what: &str, mut ok: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(30);
    while Instant::now() < until {
        if ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    panic!("never: {what}");
}

/// libmpv: the system's, or the one bundled for the build.
fn engine() -> Option<PathBuf> {
    if let Some(path) = stash_core::audio::find_library() {
        return Some(path);
    }
    let name = if cfg!(windows) {
        "libmpv-2.dll"
    } else if cfg!(target_os = "macos") {
        "libmpv.2.dylib"
    } else {
        "libmpv.so.2"
    };
    let bundled = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../third_party/mpv").join(name);
    bundled.is_file().then_some(bundled)
}

fn free_port() -> u16 {
    std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port()
}

/// A computer whose account `name` is made on it after its library is seeded: its folder, address and space.
fn made(group: &str, standin: &Arc<Standin>, name: &str, seed: impl FnOnce(&Path)) -> (PathBuf, String, String) {
    let dir = scratch("mirror", group);
    seed(&dir);
    let base = core(&dir, standin);
    let (status, view) = post(&base, "/api/account/create", json!({ "name": name, "password": PASSWORD, "share": true }));
    assert_eq!(status, 200, "{view}");
    let sid = standin.world().accounts.by_name[name].space_id.clone();
    (dir, base, sid)
}

/// Another computer signed in to `name`, its library seeded first.
fn signed_in(group: &str, standin: &Arc<Standin>, name: &str, seed: impl FnOnce(&Path)) -> (PathBuf, String) {
    let dir = scratch("mirror", group);
    seed(&dir);
    let base = core(&dir, standin);
    let (status, view) = post(&base, "/api/account/signin", json!({ "name": name, "password": PASSWORD }));
    assert_eq!(status, 200, "{view}");
    (dir, base)
}

/// The space key the account's envelope opens to now: `(k, epoch)`.
fn space_key(standin: &Standin, name: &str) -> (Vec<u8>, i64) {
    let account = account_key(standin, name, PASSWORD);
    let sid = standin.world().accounts.by_name[name].space_id.clone();
    let sp = standin.space(&sid);
    let env = sp.envelopes.get(&("acct".to_string(), sp.epoch)).cloned().expect("the account's envelope");
    let o = open_account_key(&env, &sid, &account).unwrap();
    (o.k.to_vec(), o.epoch)
}

/// Every op in the log as the other devices read it: `(writer, op)`, in log order.
fn log_ops(standin: &Standin, sid: &str, k: &[u8]) -> Vec<(String, MirrorOp)> {
    let sp = standin.space(sid);
    let key = data_key(k, sid);
    let mut out = Vec::new();
    for row in &sp.log {
        let env: Envelope = serde_json::from_value(row.env.clone()).unwrap();
        let Ok(doc) = open(&key, sid, place::LOG, &env) else { continue };
        let (device, ops) = read_ops(&doc, 0).unwrap();
        out.extend(ops.into_iter().map(|o| (device.clone(), o)));
    }
    out
}

fn like_ops(ops: &[(String, MirrorOp)]) -> (usize, usize) {
    let on = ops.iter().filter(|(_, o)| matches!(o, MirrorOp::Like { on: true, .. })).count();
    let off = ops.iter().filter(|(_, o)| matches!(o, MirrorOp::Like { on: false, .. })).count();
    (on, off)
}

fn playlist_id(base: &str, name: &str) -> i64 {
    let (_, rows) = get(base, "/api/playlists");
    rows["rows"].as_array().unwrap().iter().find(|p| p["name"] == name).unwrap()["id"].as_i64().unwrap()
}

// ------------------------------------------------------------------------------------------------ two computers

#[test]
fn two_computers_mirror_likes_plays_and_playlists_both_ways_and_a_delete_goes_from_both() {
    let standin = Standin::new();
    let (a_dir, a, sid) = made("two-a", &standin, "mirror_two", |d| {
        seeded(d, &["Alpha", "Beta"], &[("Road trip", &["Alpha", "Gamma"])], &[("Alpha", PLAYED)])
    });
    synced(&a);
    let (b_dir, b) = signed_in("two-b", &standin, "mirror_two", |_| {});
    synced(&b);

    // What the first computer had is on the second: its likes, its playlist with its songs, its play in History.
    assert_eq!(liked(&b_dir), titles(&["Alpha", "Beta"]));
    assert_eq!(playlist_named(&b_dir, "Road trip"), Some(vec!["Alpha".to_string(), "Gamma".to_string()]));
    let (_, history) = get(&b, "/api/history/mirrored?offset=0&limit=10");
    let rows = history["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{history}");
    assert_eq!((rows[0]["title"].as_str(), rows[0]["playedAtMs"].as_i64()), (Some("Alpha"), Some(PLAYED)));
    assert!(rows[0]["deviceName"].as_str().unwrap().starts_with("Stash on"), "named as the computer it came from");
    // Counted in its Statistics (the listener's plays on every device), and never the second computer's own play: not in
    // its plays or its play counts.
    let (_, stats) = get(&b, "/api/stats");
    assert_eq!(stats["totals"]["plays"], 1, "{stats}");
    let (_, own) = get(&b, "/api/history?offset=0&limit=10");
    assert!(own["rows"].as_array().unwrap().is_empty());
    let counted: i64 = rusqlite::Connection::open(b_dir.join("library.db"))
        .unwrap()
        .query_row("SELECT COALESCE(SUM(play_count), 0) + (SELECT COUNT(*) FROM plays) + (SELECT COUNT(*) FROM heard) FROM tracks", [], |r| r.get(0))
        .unwrap();
    assert_eq!(counted, 0, "no play count, no play, nothing heard here");

    // The second computer likes one more and unlikes one, edits the playlist; the first takes all of it.
    let gamma = lib(&b_dir).search("Gamma", 1).unwrap()[0].id;
    let beta = lib(&b_dir).search("Beta", 1).unwrap()[0].id;
    post(&b, "/api/tracks/like", json!({ "id": gamma, "liked": true }));
    post(&b, "/api/tracks/like", json!({ "id": beta, "liked": false }));
    let road = playlist_id(&b, "Road trip");
    post(&b, &format!("/api/playlists/{road}/rename"), json!({ "name": "Road trip 2" }));
    synced(&b);
    synced(&a);
    assert_eq!(liked(&a_dir), titles(&["Alpha", "Gamma"]));
    assert_eq!(playlist_named(&a_dir, "Road trip 2"), Some(vec!["Alpha".to_string(), "Gamma".to_string()]));

    // Nothing was sent twice: one like per song the first time, then exactly the two changes.
    let (k, _) = space_key(&standin, "mirror_two");
    let ops = log_ops(&standin, &sid, &k);
    assert_eq!(like_ops(&ops), (3, 1), "Alpha, Beta, then Gamma on and Beta off");
    synced(&a);
    synced(&b);
    assert_eq!(like_ops(&log_ops(&standin, &sid, &k)), (3, 1), "runs with nothing new send nothing");

    // Deleted on the first computer: gone from every device.
    let road_a = playlist_id(&a, "Road trip 2");
    let (_, removal) = get(&a, &format!("/api/mirror/removal/{road_a}"));
    assert_eq!(removal, json!({ "how": "allDevices", "send": true }));
    let (status, _) = post(&a, &format!("/api/playlists/{road_a}/delete"), json!({}));
    assert_eq!(status, 200);
    assert!(playlist_named(&a_dir, "Road trip 2").is_none());
    synced(&a);
    synced(&b);
    assert!(playlist_named(&b_dir, "Road trip 2").is_none(), "deleted on the second computer too");
    // The songs stay in both libraries.
    assert!(!lib(&b_dir).search("Gamma", 1).unwrap().is_empty());
}

#[test]
fn the_delete_question_hears_whether_the_other_devices_can_be_told_now() {
    let standin = Standin::new();
    let (_, a, sid) = made("reach", &standin, "mirror_reach", |d| seeded(d, &[], &[("Road trip", &["Alpha"])], &[]));
    synced(&a);
    let space = format!("/spaces/{sid}");
    let reach = || get(&a, "/api/mirror/reach").1;
    assert_eq!(reach(), json!({ "reached": true }));
    // The mirror's own runs ask the same path: when one took what was set up, it is set up again.
    let failing = |set: &dyn Fn()| {
        for _ in 0..10 {
            let before = standin.calls("GET", &space).len();
            set();
            let answer = reach();
            if standin.calls("GET", &space).len() == before + 1 {
                return answer;
            }
            standin.world().lost.clear();
            standin.world().queued.clear();
        }
        panic!("a run came between every time");
    };
    assert_eq!(failing(&|| standin.lose("GET", &space)), json!({ "reached": false }), "no network");
    assert_eq!(failing(&|| standin.queue("GET", &space, 503, "unavailable", json!({}))), json!({ "reached": false }), "the service is down");
    assert_eq!(failing(&|| standin.queue("GET", &space, 429, "slow_down", json!({}))), json!({ "reached": true }), "it answered");
    // A network that swallows the request: said after three seconds.
    standin.world().slow.push(("GET".into(), space.clone(), 8_000));
    let asked = std::time::Instant::now();
    assert_eq!(reach(), json!({ "reached": false }));
    assert!(asked.elapsed() < std::time::Duration::from_secs(7), "it waited for the answer: {:?}", asked.elapsed());
    standin.world().slow.clear();
    // Set to work offline: nothing is asked.
    post(&a, "/api/offline", json!({ "offline": true }));
    let before = standin.calls("GET", &space).len();
    assert_eq!(reach(), json!({ "reached": false }));
    assert_eq!(standin.calls("GET", &space).len(), before);
}

#[test]
fn a_computer_s_own_new_playlist_and_a_play_reach_the_other() {
    let standin = Standin::new();
    let (a_dir, a, _) = made("new-a", &standin, "mirror_new", |d| seeded(d, &["One"], &[], &[]));
    synced(&a);
    let (b_dir, b) = signed_in("new-b", &standin, "mirror_new", |d| seeded(d, &[], &[("Night drive", &["Two"])], &[("Two", PLAYED + 5)]));
    synced(&b);
    synced(&a);
    assert_eq!(playlist_named(&a_dir, "Night drive"), Some(vec!["Two".to_string()]));
    let (_, history) = get(&a, "/api/history/mirrored?offset=0&limit=10");
    assert_eq!(history["rows"][0]["title"], "Two");
    // The second computer's like list is the first's (nothing there to ask about: it had none).
    assert_eq!(liked(&b_dir), titles(&["One"]));
}

#[test]
fn a_like_on_one_computer_shows_on_the_other_at_once_through_the_live_socket() {
    // Both computers hold their live socket on the account's space (it needs a player: libmpv, silent); nobody asks the second
    // one to run its mirror.
    let Some(engine) = engine() else {
        eprintln!("SKIPPED the live like: no libmpv found");
        return;
    };
    let standin = Standin::new();
    let live = standin.serve_live();
    let a_dir = scratch("mirror", "live-a");
    seeded(&a_dir, &["Alpha", "Beta"], &[], &[]);
    let a = core_at(&a_dir, &standin, &live, Some(engine.clone()));
    let (status, view) = post(&a, "/api/account/create", json!({ "name": "mirror_live", "password": PASSWORD, "share": true }));
    assert_eq!(status, 200, "{view}");
    synced(&a);
    let b_dir = scratch("mirror", "live-b");
    seeded(&b_dir, &[], &[], &[]);
    let b = core_at(&b_dir, &standin, &live, Some(engine));
    let (status, view) = post(&b, "/api/account/signin", json!({ "name": "mirror_live", "password": PASSWORD }));
    assert_eq!(status, 200, "{view}");
    synced(&b);
    synced(&a);
    assert_eq!(liked(&b_dir), titles(&["Alpha", "Beta"]));
    let sid = standin.world().accounts.by_name["mirror_live"].space_id.clone();
    wait_until("both computers hold a socket", || standin.live.sockets(&sid) == 2);

    // The first computer unlikes a song and its mirror sends it (5 s after the change, as always): the second takes it at
    // once, long before its own next turn (every 5 minutes).
    let beta = lib(&a_dir).search("Beta", 1).unwrap()[0].id;
    let (status, _) = post(&a, "/api/tracks/like", json!({ "id": beta, "liked": false }));
    assert_eq!(status, 200);
    let start = Instant::now();
    wait_until("the unlike reaches the second computer", || liked(&b_dir) == titles(&["Alpha"]));
    assert!(start.elapsed() < Duration::from_secs(20), "took {:?}", start.elapsed());
}

// ------------------------------------------------------------------------------------------------ the first merge

#[test]
fn the_first_merge_asks_when_both_hold_likes_and_each_answer_does_what_it_says() {
    for (choice, b_after, a_after) in [
        ("combine", &["Both", "Mine", "Theirs"][..], &["Both", "Mine", "Theirs"][..]),
        ("theirs", &["Both", "Theirs"][..], &["Both", "Theirs"][..]),
        ("mine", &["Both", "Mine"][..], &["Both", "Mine"][..]),
    ] {
        let standin = Standin::new();
        let name = format!("mirror_q_{choice}");
        let (a_dir, a, _) = made(&format!("q-{choice}-a"), &standin, &name, |d| seeded(d, &["Both", "Theirs"], &[], &[]));
        synced(&a);
        let (b_dir, b) = signed_in(&format!("q-{choice}-b"), &standin, &name, |d| seeded(d, &["Both", "Mine"], &[], &[]));
        let v = synced(&b);
        // Both sides hold likes the other lacks: asked, with the counts, and nothing changed meanwhile.
        let q = v["question"].clone();
        assert_eq!((q["here"].as_u64(), q["there"].as_u64(), q["both"].as_u64(), q["combined"].as_u64()), (Some(2), Some(2), Some(1), Some(3)), "{v}");
        assert_eq!(liked(&b_dir), titles(&["Both", "Mine"]));
        let (status, v) = post(
            &b,
            "/api/mirror/answer",
            json!({ "choice": choice, "since": q["since"], "here": q["here"], "there": q["there"], "both": q["both"] }),
        );
        assert_eq!(status, 200, "{v}");
        assert!(v["question"].is_null(), "{v}");
        assert_eq!(liked(&b_dir), titles(b_after), "{choice} here");
        synced(&a);
        assert_eq!(liked(&a_dir), titles(a_after), "{choice} on the other computer");
    }
}

#[test]
fn the_first_merge_never_asks_when_every_like_here_is_already_in_the_account() {
    let standin = Standin::new();
    let (a_dir, a, _) = made("subset-a", &standin, "mirror_subset", |d| seeded(d, &["Both", "Theirs"], &[], &[]));
    synced(&a);
    let (b_dir, b) = signed_in("subset-b", &standin, "mirror_subset", |d| seeded(d, &["Both"], &[], &[]));
    let v = synced(&b);
    // Nothing here the account lacks: combining is the only outcome, so nobody is asked (sync-v1 §7.4).
    assert!(v["question"].is_null(), "{v}");
    assert_eq!(liked(&b_dir), titles(&["Both", "Theirs"]));
    synced(&a);
    assert_eq!(liked(&a_dir), titles(&["Both", "Theirs"]), "nothing changed on the other computer");
}

#[test]
fn an_answer_to_counts_that_moved_is_asked_again() {
    let standin = Standin::new();
    let (_, a, _) = made("moved-a", &standin, "mirror_moved", |d| seeded(d, &["Both", "Theirs"], &[], &[]));
    synced(&a);
    let (b_dir, b) = signed_in("moved-b", &standin, "mirror_moved", |d| seeded(d, &["Both", "Mine"], &[], &[]));
    let q = synced(&b)["question"].clone();
    // Liked one more before answering: the counts the answer names no longer hold.
    let extra = lib(&b_dir).adopt(&Song { title: "Late".into(), artist: "The Band".into(), ..Song::default() }).unwrap();
    post(&b, "/api/tracks/like", json!({ "id": extra, "liked": true }));
    let (_, v) = post(&b, "/api/mirror/answer", json!({ "choice": "theirs", "since": q["since"], "here": 2, "there": 2, "both": 1 }));
    assert_eq!(v["question"]["here"], 3, "{v}");
    assert_eq!(v["question"]["changedSinceAnswer"], true);
    assert_eq!(liked(&b_dir), titles(&["Both", "Late", "Mine"]), "nothing taken on the old counts");
}

// ------------------------------------------------------------------------------------------------ held unlikes

#[test]
fn a_run_that_would_remove_most_likes_holds_them_for_the_listener() {
    let standin = Standin::new();
    let many: Vec<String> = (0..60).map(|i| format!("Song {i:02}")).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    let (a_dir, a, sid) = made("held-a", &standin, "mirror_held", |d| seeded(d, &many, &[], &[]));
    synced(&a);
    let (k, _) = space_key(&standin, "mirror_held");
    // Every like taken off here at once (a library emptied by mistake): held, not sent.
    {
        let mut library = lib(&a_dir);
        for (id, _) in library.mirror_liked().unwrap() {
            library.set_liked(id, false, 2_000).unwrap();
        }
    }
    let v = synced(&a);
    assert_eq!(v["heldRemovals"], 60, "{v}");
    assert_eq!(like_ops(&log_ops(&standin, &sid, &k)).1, 0);
    // "Keep them": liked here again, nothing goes.
    let (_, v) = post(&a, "/api/mirror/release", json!({ "send": false }));
    assert_eq!(v["heldRemovals"], 0, "{v}");
    assert_eq!(liked(&a_dir).len(), 60);
    assert_eq!(like_ops(&log_ops(&standin, &sid, &k)).1, 0);
    // Taken off again and sent on purpose: they go.
    {
        let mut library = lib(&a_dir);
        for (id, _) in library.mirror_liked().unwrap() {
            library.set_liked(id, false, 3_000).unwrap();
        }
    }
    assert_eq!(synced(&a)["heldRemovals"], 60);
    let (_, v) = post(&a, "/api/mirror/release", json!({ "send": true }));
    assert_eq!(v["outcome"], "done", "{v}");
    assert_eq!(like_ops(&log_ops(&standin, &sid, &k)).1, 60);
}

// ------------------------------------------------------------------------------------------------ a library copy put back

#[test]
fn a_library_copy_put_back_catches_up_sends_nothing_twice_and_unlikes_nothing() {
    let standin = Standin::new();
    let many: Vec<String> = (0..60).map(|i| format!("Kept {i:02}")).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    let (a_dir, a, sid) = made("restore-a", &standin, "mirror_restore", |d| seeded(d, &many, &[("Mix", &["Kept 00"])], &[]));
    synced(&a);
    // The listener's copy of the library, made now (state and all, as `library.before-*` copies are).
    let copy_dir = scratch("mirror", "restore-copy");
    {
        let conn = rusqlite::Connection::open(a_dir.join("library.db")).unwrap();
        conn.execute("VACUUM INTO ?1", [copy_dir.join("library.db").to_string_lossy()]).unwrap();
    }
    // Afterwards, on this computer: 5 more likes, 2 taken off, the playlist edited; all sent.
    {
        let mut library = lib(&a_dir);
        for i in 0..5 {
            let id = library.adopt(&Song { title: format!("Later {i}"), artist: "The Band".into(), ..Song::default() }).unwrap();
            library.set_liked(id, true, 5_000 + i).unwrap();
        }
        for t in ["Kept 00", "Kept 01"] {
            let id = library.search(t, 1).unwrap()[0].id;
            library.set_liked(id, false, 6_000).unwrap();
        }
    }
    let mix = playlist_id(&a, "Mix");
    let later = lib(&a_dir).search("Later 0", 1).unwrap()[0].id;
    post(&a, &format!("/api/playlists/{mix}/add"), json!({ "ids": [later] }));
    synced(&a);
    let (k, _) = space_key(&standin, "mirror_restore");
    let before = log_ops(&standin, &sid, &k);
    let rows_before = standin.space(&sid).log.len();
    let now_liked = liked(&a_dir);
    assert_eq!(now_liked.len(), 63);

    // The copy put back (the same link beside it) and opened: it reads its own batches it had not seen and takes them in.
    for f in ["stash-sync.dat", "phone-link.json"] {
        if a_dir.join(f).exists() {
            std::fs::copy(a_dir.join(f), copy_dir.join(f)).unwrap();
        }
    }
    let restored = core(&copy_dir, &standin);
    let v = synced(&restored);
    assert_eq!(v["heldRemovals"], 0, "nothing looked like a mass unlike: {v}");
    assert_eq!(liked(&copy_dir), now_liked, "the likes made and taken off since the copy are here");
    assert_eq!(playlist_named(&copy_dir, "Mix"), Some(vec!["Kept 00".to_string(), "Later 0".to_string()]));
    // Not one op went from the copy: no unlike of the 5 newer likes, nothing that was in already.
    let after = log_ops(&standin, &sid, &k);
    assert_eq!(after.len(), before.len(), "{} rows before, {} after", rows_before, standin.space(&sid).log.len());
    assert_eq!(like_ops(&after), like_ops(&before));
}

// ------------------------------------------------------------------------------------------------ rotation, snapshots, gaps

#[test]
fn the_computer_rotates_after_a_sign_out_and_writes_the_snapshot_a_new_device_then_reads() {
    let standin = Standin::new();
    let (a_dir, a, sid) = made("rot-a", &standin, "mirror_rot", |d| seeded(d, &["Kept"], &[("Kept list", &["Kept"])], &[]));
    synced(&a);
    let (b_dir, b) = signed_in("rot-b", &standin, "mirror_rot", |_| {});
    synced(&b);
    let epoch = standin.space(&sid).epoch;
    // The second computer signs out: a rotation is due; the first makes it on its next run, then the snapshot under the new
    // key (the old-key log must go before any batch), then its push.
    let (status, _) = post(&b, "/api/account/signout", json!({}));
    assert_eq!(status, 200);
    assert!(standin.space(&sid).rotation_due);
    // Signed out: its mirror state and every playlist's mirror id go; the playlist and the likes it took stay.
    wait_until("the signed-out computer forgets the mirror", || {
        let l = lib(&b_dir);
        l.mirror_space().unwrap().is_none() && l.mirror_ids().unwrap().is_empty()
    });
    assert_eq!(playlist_named(&b_dir, "Kept list"), Some(vec!["Kept".to_string()]));
    assert_eq!(liked(&b_dir), titles(&["Kept"]));
    let liked_now = lib(&a_dir).search("Kept", 1).unwrap()[0].id;
    post(&a, "/api/tracks/like", json!({ "id": liked_now, "liked": false }));
    synced(&a);
    let sp = standin.space(&sid);
    assert_eq!(sp.epoch, epoch + 1);
    assert!(!sp.rotation_due && !sp.compact_due);
    let snap = sp.snapshot.clone().expect("a snapshot");
    assert_eq!(snap.epoch, epoch + 1);
    assert!(sp.log.iter().all(|r| r.epoch == epoch + 1 && r.seq > snap.upto_seq), "the old-key log is gone");
    // The snapshot under the new key landed: nothing left is sealed under the old one, whose key goes (a device signed out at
    // that rotation holds it too).
    assert_eq!(kept_epochs(&a_dir), vec![epoch + 1]);
    // A new computer signs in after it: it reads the snapshot, and the like taken off since.
    let (c_dir, c) = signed_in("rot-c", &standin, "mirror_rot", |_| {});
    synced(&c);
    assert!(liked(&c_dir).is_empty());
    assert_eq!(playlist_named(&c_dir, "Kept list"), Some(vec!["Kept".to_string()]));
    assert_eq!(kept_epochs(&c_dir), vec![epoch + 1]);
}

/// The space keys a computer keeps, by epoch, as its sealed file holds them.
fn kept_epochs(dir: &Path) -> Vec<i64> {
    let bytes = stash_core::secrets::read(&dir.join("stash-sync.dat")).unwrap().expect("the sealed file");
    let kept: Value = serde_json::from_slice(&bytes).unwrap();
    kept["space"]["keys"].as_object().unwrap().keys().map(|e| e.parse().unwrap()).collect()
}

#[test]
fn a_log_entry_under_a_key_never_held_is_a_gap_and_no_snapshot_is_written_over_it() {
    let standin = Standin::new();
    let (_, a, sid) = made("gap-a", &standin, "mirror_gap", |d| seeded(d, &["One"], &[], &[]));
    synced(&a);
    // An entry sealed under an epoch this computer never had a key for (a device of before it joined).
    {
        let mut w = standin.world();
        let now = w.time;
        let sp = w.spaces.get_mut(&sid).unwrap();
        let old = sp.epoch - 1;
        let env = seal(&data_key(&[7u8; 32], &sid), &sid, old.max(0), place::LOG, &ops_doc("d_someoneelse01", &[])).unwrap();
        sp.head += 1;
        let seq = sp.head;
        sp.log.push(LogRow { seq, device: "d_someoneelse01".into(), epoch: old, server_at: now, env: serde_json::to_value(env).unwrap() });
    }
    synced(&a);
    // Asked to compact now: it can't, so it says it waits for another device, and the log stays whole.
    standin.world().spaces.get_mut(&sid).unwrap().compact_due = true;
    let v = sync(&a);
    assert_eq!(v["outcome"], "failed", "{v}");
    assert_eq!(v["message"], "Mirroring waits for another of your devices to catch up.");
    assert!(standin.space(&sid).snapshot.is_none());
}

#[test]
fn a_like_from_the_future_is_skipped_and_an_hlc_far_ahead_comes_back_to_now() {
    let standin = Standin::new();
    let (a_dir, a, sid) = made("future-a", &standin, "mirror_future", |d| seeded(d, &[], &[], &[]));
    synced(&a);
    let (k, epoch) = space_key(&standin, "mirror_future");
    // A phone of the account writes a like stamped an hour ahead of the server, and one stamped now.
    let phone = Peer::new("phone", "Pixel");
    let t = standin.world().time;
    {
        let mut w = standin.world();
        let sp = w.spaces.get_mut(&sid).unwrap();
        sp.devices.push(phone.dev(&sid, epoch, &k, t));
    }
    let song = |t: &str| song_in(&json!({ "title": t, "artist": "The Band" }), 0).unwrap();
    let ops = vec![
        MirrorOp::Like { s: song("Ahead"), on: true, at: stash_core::link::mirror::clock::Hlc(t + 3_600_000, 0, phone.id.clone()), liked_on: None },
        MirrorOp::Like { s: song("Now"), on: true, at: stash_core::link::mirror::clock::Hlc(t, 0, phone.id.clone()), liked_on: None },
    ];
    let env = seal(&data_key(&k, &sid), &sid, epoch, place::LOG, &ops_doc(&phone.id, &ops)).unwrap();
    let (status, body) = phone.call(&standin, "POST", &format!("/spaces/{sid}/log"), Some(&json!({ "env": env })));
    assert_eq!(status, 201, "{body}");
    post(&a, "/api/link/refresh", json!({}));
    synced(&a);
    assert_eq!(liked(&a_dir), titles(&["Now"]));
}

// ------------------------------------------------------------------------------------------------ where a like was made

/// The likes here: title, the heart, and where the like was made (`None` unknown).
fn origins_here(dir: &Path) -> Vec<(String, bool, Option<Vec<&'static str>>)> {
    let mut rows: Vec<_> = lib(dir).liked_at(0, 100).unwrap().into_iter().map(|r| (r.title, r.liked, r.liked_on)).collect();
    rows.sort();
    rows
}

/// The library and its record as a build of before origins were kept left them: no origins in the library or in the record's
/// likes, and no catch-up mark.
fn as_before_origins(dir: &Path) {
    let conn = rusqlite::Connection::open(dir.join("library.db")).unwrap();
    conn.execute_batch(
        "UPDATE tracks SET liked_on = NULL;
         UPDATE mirror_rows SET value = json_remove(value, '$.likedOn') WHERE part IN ('view.likes', 'base.likes');
         DELETE FROM mirror_state WHERE key = 'likesUpto';",
    )
    .unwrap();
}

#[test]
fn a_like_keeps_where_it_was_made_the_heart_is_the_stash_like_and_a_record_from_before_catches_up() {
    use stash_core::liked_on::Origins;
    let standin = Standin::new();
    let (a_dir, a, sid) = made("origins-a", &standin, "mirror_origins", |d| seeded(d, &[], &[], &[]));
    synced(&a);
    let (k, epoch) = space_key(&standin, "mirror_origins");
    // A phone of the account likes three songs: one in its Spotify Liked Songs, one in Stash and on YouTube Music, and one as an
    // older phone does, saying nowhere.
    let phone = Peer::new("phone", "Pixel");
    let t = standin.world().time;
    {
        let mut w = standin.world();
        let sp = w.spaces.get_mut(&sid).unwrap();
        sp.devices.push(phone.dev(&sid, epoch, &k, t));
    }
    let song = |t: &str| song_in(&json!({ "title": t, "artist": "The Band" }), 0).unwrap();
    let at = |n| stash_core::link::mirror::clock::Hlc(t, n, phone.id.clone());
    let ops = vec![
        MirrorOp::Like { s: song("Spotify"), on: true, at: at(0), liked_on: Some(Origins::SPOTIFY) },
        MirrorOp::Like { s: song("Both"), on: true, at: at(1), liked_on: Some(Origins::STASH.with(Origins::YOUTUBE)) },
        MirrorOp::Like { s: song("Plain"), on: true, at: at(2), liked_on: None },
    ];
    let env = seal(&data_key(&k, &sid), &sid, epoch, place::LOG, &ops_doc(&phone.id, &ops)).unwrap();
    let (status, body) = phone.call(&standin, "POST", &format!("/spaces/{sid}/log"), Some(&json!({ "env": env })));
    assert_eq!(status, 201, "{body}");
    post(&a, "/api/link/refresh", json!({}));
    synced(&a);
    let s = |t: &str| t.to_string();
    // The Spotify like is listed and not hearted; one that says nowhere counts as made in Stash.
    assert_eq!(
        origins_here(&a_dir),
        [(s("Both"), true, Some(vec!["stash", "youtube"])), (s("Plain"), true, None), (s("Spotify"), false, Some(vec!["spotify"]))]
    );

    // The heart adds the Stash like to the Spotify one; taken off the other, it leaves that song liked on YouTube Music.
    let id = |title: &str| lib(&a_dir).liked_at(0, 100).unwrap().into_iter().find(|r| r.title == title).unwrap().id;
    let (_, hearted) = post(&a, "/api/tracks/like", json!({ "id": id("Spotify"), "liked": true }));
    assert_eq!((&hearted["liked"], &hearted["liked_on"]), (&json!(true), &json!(["stash", "spotify"])));
    let (_, unhearted) = post(&a, "/api/tracks/like", json!({ "id": id("Both"), "liked": false }));
    assert_eq!(
        (&unhearted["liked"], &unhearted["liked_any"], &unhearted["liked_on"]),
        (&json!(false), &json!(true), &json!(["youtube"]))
    );
    synced(&a);
    let now = [
        (s("Both"), false, Some(vec!["youtube"])),
        (s("Plain"), true, None),
        (s("Spotify"), true, Some(vec!["stash", "spotify"])),
    ];
    assert_eq!(origins_here(&a_dir), now);
    // What went out says the like as it is now, with where it was made: the heart taken off is no unlike.
    let mut mine: Vec<(String, bool, Option<Vec<&str>>)> = log_ops(&standin, &sid, &k)
        .into_iter()
        .filter(|(device, _)| device != &phone.id)
        .filter_map(|(_, o)| match o {
            MirrorOp::Like { s, on, liked_on, .. } => Some((s.title, on, liked_on.map(Origins::names))),
            _ => None,
        })
        .collect();
    mine.sort();
    assert_eq!(
        mine,
        [(s("Both"), true, Some(vec!["youtube"])), (s("Spotify"), true, Some(vec!["stash", "spotify"]))]
    );

    // A record saved by a build of before origins: the run reads the log's likes again, fills in where each was made, and
    // says nothing.
    as_before_origins(&a_dir);
    assert_eq!(origins_here(&a_dir).iter().filter(|(_, _, o)| o.is_some()).count(), 0);
    let posts = log_posts(&standin, &sid);
    synced(&a);
    assert_eq!(origins_here(&a_dir), now);
    assert_eq!(log_posts(&standin, &sid), posts, "nothing said");

    // Another computer reads them with their origins, and compacts the log; the first computer, from before origins again,
    // reads the snapshot's likes for them.
    let (b_dir, b) = signed_in("origins-b", &standin, "mirror_origins", |_| {});
    synced(&b);
    assert_eq!(origins_here(&b_dir), now);
    let head = standin.space(&sid).head;
    standin.world().log_limit = head;
    like_and_sync(&b, &b_dir, "S1");
    assert!(standin.space(&sid).snapshot.is_some());
    synced(&a);
    as_before_origins(&a_dir);
    let posts = log_posts(&standin, &sid);
    synced(&a);
    let mut then = now.to_vec();
    then.push((s("S1"), true, Some(vec!["stash"])));
    then.sort();
    assert_eq!(origins_here(&a_dir), then);
    assert_eq!(log_posts(&standin, &sid), posts, "nothing said");
}

// ------------------------------------------------------------------------------------------------ a Subsonic app's delete

#[test]
fn a_subsonic_app_s_delete_goes_from_every_device_too() {
    let standin = Standin::new();
    let (a_dir, a, _) = made("sub-a", &standin, "mirror_sub", |d| seeded(d, &[], &[("Gym", &["One"])], &[]));
    synced(&a);
    let (b_dir, b) = signed_in("sub-b", &standin, "mirror_sub", |_| {});
    synced(&b);
    assert!(playlist_named(&b_dir, "Gym").is_some());
    let port = free_port();
    let (_, on) = post(&a, "/api/lan", json!({ "on": true, "port": port }));
    assert_eq!(on["listening"], port, "{on}");
    let (_, added) = post(&a, "/api/lan/devices", json!({ "name": "My Phone" }));
    let device = &added["devices"][0];
    let (user, password) = (device["user"].as_str().unwrap(), device["password"].as_str().unwrap());
    let salt = "c0ffee";
    let token: String = md5::Md5::digest(format!("{password}{salt}").as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    let id = playlist_id(&a, "Gym");
    let url = format!("http://127.0.0.1:{port}/rest/deletePlaylist.view?u={user}&t={token}&s={salt}&v=1.16.1&c=test&f=json&id=pl-{id}");
    let answer: Value = ureq::get(&url).call().unwrap().body_mut().read_json().unwrap();
    assert_eq!(answer["subsonic-response"]["status"], "ok", "{answer}");
    assert!(playlist_named(&a_dir, "Gym").is_none());
    synced(&a);
    synced(&b);
    assert!(playlist_named(&b_dir, "Gym").is_none(), "deleted on the other computer too");
}

// ------------------------------------------------------------------------------------------------ a big library

#[test]
fn thousands_of_likes_go_up_once_in_batches_and_come_down_whole() {
    const N: usize = 3_400;
    let standin = Standin::new();
    // 3,400 likes seal to well under 768,000 bytes (one batch, as on the phone and the web): cut at 16 KB here, to see a push
    // of several batches, each base moved as it lands.
    let a_dir = scratch("mirror", "many-a");
    {
        let d = &a_dir;
        let mut library = Library::open(&d.join("library.db")).unwrap();
        let songs: Vec<Song> = (0..N)
            .map(|i| Song {
                title: format!("Track {i:04}"),
                artist: format!("Artist {}", i % 97),
                duration_ms: Some(150_000 + i as u64),
                ..Song::default()
            })
            .collect();
        let ids = library.adopt_songs(&songs).unwrap();
        for (i, id) in ids.iter().enumerate() {
            library.set_liked(*id, true, 1_000 + i as i64).unwrap();
        }
    }
    let a = core_cut(&a_dir, &standin, 16_000);
    let (status, view) = post(&a, "/api/account/create", json!({ "name": "mirror_many", "password": PASSWORD, "share": true }));
    assert_eq!(status, 200, "{view}");
    let sid = standin.world().accounts.by_name["mirror_many"].space_id.clone();
    synced(&a);
    let (k, _) = space_key(&standin, "mirror_many");
    let rows = standin.space(&sid).log.len();
    assert!(rows > 1, "cut into several batches, not one: {rows}");
    assert_eq!(like_ops(&log_ops(&standin, &sid, &k)), (N, 0));
    let ops_of_a = log_ops(&standin, &sid, &k).len();
    let (b_dir, b) = signed_in("many-b", &standin, "mirror_many", |_| {});
    synced(&b);
    assert_eq!(lib(&b_dir).mirror_liked().unwrap().len(), N);
    // The second computer sends that it joined, and none of the likes it took.
    let ops = log_ops(&standin, &sid, &k);
    assert!(ops[ops_of_a..].iter().all(|(_, o)| matches!(o, MirrorOp::Joined { .. })), "{:?}", &ops[ops_of_a..]);
    let rows = standin.space(&sid).log.len();
    // Neither sends anything again, nor an unlike, run after run.
    for _ in 0..2 {
        synced(&b);
        synced(&a);
    }
    assert_eq!(standin.space(&sid).log.len(), rows, "nothing sent again");
    assert_eq!(like_ops(&log_ops(&standin, &sid, &k)), (N, 0));
    assert_eq!(lib(&a_dir).mirror_liked().unwrap().len(), N);
    // One unlike on the second computer is one op, and the first computer has N - 1.
    let one = lib(&b_dir).mirror_liked().unwrap()[0].0;
    post(&b, "/api/tracks/like", json!({ "id": one, "liked": false }));
    synced(&b);
    synced(&a);
    assert_eq!(like_ops(&log_ops(&standin, &sid, &k)), (N, 1));
    assert_eq!(lib(&a_dir).mirror_liked().unwrap().len(), N - 1);
}

// ------------------------------------------------------------------------------------------------ pages, and the log full

#[test]
fn a_log_read_in_pages_and_a_full_log_compacted_before_the_push_and_read_by_one_behind_it() {
    let standin = Standin::new();
    let (a_dir, a, sid) = made("pages-a", &standin, "mirror_pages", |d| seeded(d, &["S0"], &[], &[]));
    synced(&a);
    standin.world().log_page = 2;
    let like = |t: &str| {
        let id = lib(&a_dir).adopt(&Song { title: t.into(), artist: "The Band".into(), ..Song::default() }).unwrap();
        post(&a, "/api/tracks/like", json!({ "id": id, "liked": true }));
        synced(&a);
    };
    for t in ["S1", "S2", "S3", "S4"] {
        like(t);
    }
    // A second computer reads the log 2 entries a page.
    let pages = |standin: &Standin| standin.calls("GET", &format!("/spaces/{sid}/log/after/*")).len();
    let before = pages(&standin);
    let (b_dir, b) = signed_in("pages-b", &standin, "mirror_pages", |_| {});
    synced(&b);
    assert_eq!(liked(&b_dir), titles(&["S0", "S1", "S2", "S3", "S4"]));
    let head = standin.space(&sid).head;
    assert!(pages(&standin) - before >= (head as usize).div_ceil(2), "{} pages for {head} entries", pages(&standin) - before);
    // Two more batches, then the service is full: the next push meets `409 compact`, writes the snapshot, then its batch.
    like("S5");
    like("S6");
    standin.world().log_limit = standin.space(&sid).head;
    like("S7");
    let sp = standin.space(&sid);
    let snap = sp.snapshot.clone().expect("a snapshot on 409 compact");
    assert!(sp.head == snap.upto_seq + 1, "the batch after the snapshot: head {}, snapshot {}", sp.head, snap.upto_seq);
    // The second computer was behind it: `409 snapshot`, the snapshot read, then the log after it.
    let snaps = standin.calls("GET", &format!("/spaces/{sid}/snapshot/*")).len();
    synced(&b);
    assert!(standin.calls("GET", &format!("/spaces/{sid}/snapshot/*")).len() > snaps);
    assert_eq!(liked(&b_dir), titles(&["S0", "S1", "S2", "S3", "S4", "S5", "S6", "S7"]));
}

// ------------------------------------------------------------------------------------------------ same songs = one (sync-v1 §7.4)

/// This computer's playlists by name, sorted.
fn playlist_names(base: &str) -> Vec<String> {
    let (_, rows) = get(base, "/api/playlists");
    let mut names: Vec<String> = rows["rows"].as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap().to_string()).collect();
    names.sort();
    names
}

fn songs(xs: &[&str]) -> Option<Vec<String>> {
    Some(xs.iter().map(|s| s.to_string()).collect())
}

/// The playlist ops `device` posted to the space's log after its first `after` posts (the stand-in's calls, so a compaction
/// can't hide one), opened with the key `k`: `(name, songs)`.
fn posted_playlists(standin: &Standin, sid: &str, k: &[u8], device: &str, after: usize) -> Vec<(String, Option<Vec<String>>)> {
    let key = data_key(k, sid);
    let mut out = Vec::new();
    for c in standin.calls("POST", &format!("/spaces/{sid}/log")).into_iter().skip(after) {
        let Ok(env) = serde_json::from_value::<Envelope>(c.body["env"].clone()) else { continue };
        let Ok(doc) = open(&key, sid, place::LOG, &env) else { continue };
        let (writer, ops) = read_ops(&doc, 0).unwrap();
        if writer != device {
            continue;
        }
        for o in ops {
            if let MirrorOp::Pl(p) = o {
                out.push((p.name, p.items.map(|i| i.into_iter().map(|s| s.title).collect())));
            }
        }
    }
    out
}

fn log_posts(standin: &Standin, sid: &str) -> usize {
    standin.calls("POST", &format!("/spaces/{sid}/log")).len()
}

/// The device that joined the space last (a computer that just signed in).
fn newest_device(standin: &Standin, sid: &str) -> String {
    standin.space(sid).devices.last().expect("a device").id.clone()
}

#[test]
fn signing_out_and_back_in_keeps_one_of_each_playlist_and_sends_nothing_for_them() {
    let standin = Standin::new();
    let (a_dir, a, sid) = made("same-out-a", &standin, "mirror_same_out", |d| {
        seeded(d, &[], &[("Late Night", &["Alpha", "Beta", "Gamma"]), ("Gym", &["Delta"])], &[])
    });
    synced(&a);
    let (b_dir, b) = signed_in("same-out-b", &standin, "mirror_same_out", |_| {});
    synced(&b);
    assert_eq!(playlist_names(&b), vec!["Gym", "Late Night"]);

    // Signed out: the mirror forgets its state and every playlist's mirror id (deliberately); the playlists stay.
    let (status, _) = post(&b, "/api/account/signout", json!({}));
    assert_eq!(status, 200);
    wait_until("the signed-out computer forgets the mirror", || {
        let l = lib(&b_dir);
        l.mirror_space().unwrap().is_none() && l.mirror_ids().unwrap().is_empty()
    });
    // Meanwhile this computer's copy loses a song and is put in another order: two of the account's three, Gamma first.
    let late = playlist_id(&b, "Late Night");
    post(&b, &format!("/api/playlists/{late}/remove"), json!({ "index": 1 }));
    post(&b, &format!("/api/playlists/{late}/move"), json!({ "from": 1, "to": 0 }));
    assert_eq!(playlist_named(&b_dir, "Late Night"), songs(&["Gamma", "Alpha"]));
    synced(&a); // the rotation due since the sign-out

    let after = log_posts(&standin, &sid);
    let (status, view) = post(&b, "/api/account/signin", json!({ "name": "mirror_same_out", "password": PASSWORD }));
    assert_eq!(status, 200, "{view}");
    synced(&b);
    synced(&b);
    // One of each, the account's: no "(computer)" copy, the song taken off here is back, in the account's order.
    assert_eq!(playlist_names(&b), vec!["Gym", "Late Night"]);
    assert_eq!(playlist_named(&b_dir, "Late Night"), songs(&["Alpha", "Beta", "Gamma"]));
    assert_eq!(playlist_named(&b_dir, "Gym"), songs(&["Delta"]));
    // Nothing went for them, so never a removal of the song this computer lacked.
    let (k, _) = space_key(&standin, "mirror_same_out");
    let me = newest_device(&standin, &sid);
    let sent = posted_playlists(&standin, &sid, &k, &me, after);
    assert!(sent.is_empty(), "no playlist op from the computer that signed in again: {sent:?}");
    synced(&a);
    assert_eq!(playlist_names(&a), vec!["Gym", "Late Night"]);
    assert_eq!(playlist_named(&a_dir, "Late Night"), songs(&["Alpha", "Beta", "Gamma"]));
}

#[test]
fn two_computers_holding_the_same_playlists_before_they_join_end_with_one_of_each() {
    let standin = Standin::new();
    let (a_dir, a, sid) = made("same-two-a", &standin, "mirror_same_two", |d| {
        seeded(d, &[], &[("Road trip", &["Alpha", "Gamma"]), ("Focus", &["Beta", "Delta", "Echo"])], &[])
    });
    synced(&a);
    let after = log_posts(&standin, &sid);
    // The second computer brought the same playlists in from the same phone: one alike, one short a song, in another order and
    // written another way; and one of its own.
    let (b_dir, b) = signed_in("same-two-b", &standin, "mirror_same_two", |d| {
        seeded(d, &[], &[("Road trip", &["Alpha", "Gamma"]), ("focus", &["Echo", "Beta"]), ("Chill", &["Zeta"])], &[])
    });
    synced(&b);
    synced(&a);
    for base in [&a, &b] {
        assert_eq!(playlist_names(base), vec!["Chill", "Focus", "Road trip"]);
    }
    assert_eq!(playlist_named(&b_dir, "Focus"), songs(&["Beta", "Delta", "Echo"]));
    assert_eq!(playlist_named(&a_dir, "Chill"), songs(&["Zeta"]));
    // Only the playlist of its own went from the second computer.
    let (k, _) = space_key(&standin, "mirror_same_two");
    let me = newest_device(&standin, &sid);
    let sent = posted_playlists(&standin, &sid, &k, &me, after);
    assert!(!sent.is_empty() && sent.iter().all(|(name, items)| name == "Chill" && *items == songs(&["Zeta"])), "{sent:?}");
}

/// A phone's library as "Export for Stash on the web" writes it: `(the file's id for the playlist, its name, its songs)`, and
/// its plays.
fn library_file(lists: &[(&str, &str, &[&str])], plays: &[(&str, i64)]) -> Value {
    let song = |t: &&str| json!({ "title": t, "artist": "The Band", "durationMs": 200_000 });
    let playlists: Vec<Value> = lists
        .iter()
        .map(|(id, name, titles)| {
            json!({ "id": id, "name": name, "items": titles.iter().map(song).collect::<Vec<_>>(), "createdAt": 1_000, "updatedAt": 1_000 })
        })
        .collect();
    let history: Vec<Value> = plays.iter().map(|(t, at)| json!({ "item": song(t), "playedAt": at })).collect();
    json!({ "kind": "stash-web-library", "v": 1, "playlists": playlists, "history": history })
}

#[test]
fn a_phone_s_library_brought_in_after_signing_in_makes_no_second_copy_of_a_playlist_or_a_play() {
    let standin = Standin::new();
    // What the phone made and sent to the account.
    let (a_dir, a, sid) = made("after-a", &standin, "mirror_after", |d| {
        let lists: &[(&str, &[&str])] =
            &[("Night drive", &["Alpha", "Beta", "Gamma"]), ("Gym", &["Delta"]), ("Focus", &["Echo", "Zeta"]), ("Chill", &["Eta"])];
        seeded(d, &[], lists, &[("Alpha", PLAYED), ("Delta", PLAYED + 1_000)])
    });
    synced(&a);
    // The computer signs in first, and then its owner brings the phone's library in.
    let (b_dir, b) = signed_in("after-b", &standin, "mirror_after", |_| {});
    synced(&b);
    assert_eq!(playlist_names(&b), vec!["Chill", "Focus", "Gym", "Night drive"]);
    let played = |base: &str| get(base, "/api/stats").1["totals"]["plays"].as_u64().unwrap();
    assert_eq!(played(&b), 2);
    let after = log_posts(&standin, &sid);
    let lists: &[(&str, &str, &[&str])] = &[
        ("app-1", "Night drive", &["Alpha", "Beta", "Gamma"]), // the same
        ("app-2", "gym", &["Delta", "Theta"]),                 // the phone has one more by now
        ("app-3", "Focus", &["Zeta"]),                         // a file from before a song was added
        ("app-4", "Chill", &["Iota"]),                         // another playlist with the same name
        ("app-5", "Daily Mix 1", &["Kappa"]),                  // one the phone keeps from the account
    ];
    let file = library_file(lists, &[("Alpha", PLAYED), ("Delta", PLAYED + 1_000), ("Kappa", PLAYED + 2_000)]);
    for time in ["the first time", "again"] {
        let (status, summary) = post(&b, "/api/import", file.clone());
        assert_eq!(status, 200, "{summary}");
        synced(&b);
        synced(&a);
        synced(&b);
        for (base, dir) in [(&a, &a_dir), (&b, &b_dir)] {
            assert_eq!(playlist_names(base), vec!["Chill", "Chill (computer)", "Daily Mix 1", "Focus", "Gym", "Night drive"], "{time}");
            assert_eq!(playlist_named(dir, "Night drive"), songs(&["Alpha", "Beta", "Gamma"]), "{time}");
            assert_eq!(playlist_named(dir, "Gym"), songs(&["Delta", "Theta"]), "{time}");
            assert_eq!(playlist_named(dir, "Focus"), songs(&["Echo", "Zeta"]), "{time}");
        }
        // Each play once: the two the account had brought, and the one only the file has.
        assert_eq!(played(&b), 3, "{time}");
        let (_, own) = get(&b, "/api/history?offset=0&limit=10");
        let (_, theirs) = get(&b, "/api/history/mirrored?offset=0&limit=10");
        assert_eq!((own["rows"].as_array().unwrap().len(), theirs["rows"].as_array().unwrap().len()), (3, 0), "{own} {theirs}");
        assert_eq!(played(&a), 3, "{time}");
    }
    // Nothing went for those that were the same.
    let (k, _) = space_key(&standin, "mirror_after");
    let me = newest_device(&standin, &sid);
    let sent = posted_playlists(&standin, &sid, &k, &me, after);
    assert!(!sent.iter().any(|(name, _)| name == "Night drive" || name == "Focus"), "{sent:?}");
}

// ------------------------------------------------------------------------------------------------ lists taken from a phone (sync-v1 §5.2 `from`)

/// The library in `dir` takes a phone's lists in ("Bring in your music"): `(the phone's id for the list, its name, its songs)`.
fn brought_in(dir: &Path, lists: &[(&str, &str, &[&str])]) {
    let song = |t: &&str| Song { title: t.to_string(), artist: "The Band".into(), duration_ms: Some(200_000), ..Song::default() };
    let playlists = lists
        .iter()
        .map(|(id, name, titles)| Playlist {
            external_id: id.to_string(),
            name: name.to_string(),
            items: titles.iter().map(song).collect(),
            created_at_ms: Some(1_000),
            ..Playlist::default()
        })
        .collect();
    lib(dir).import(&Incoming { source: "web-library", playlists, ..Incoming::default() }).unwrap();
}

#[test]
fn a_second_computer_that_takes_the_same_phone_s_lists_in_makes_no_second_copies() {
    let standin = Standin::new();
    let mix = "spotify-37i9dQZF1E35w5OSqpLQLs";
    let lists: &[(&str, &str, &[&str])] = &[(mix, "Daily Mix 1", &["Beta", "Gamma"]), ("custom_1760000000000", "Gym", &["Zeta"])];
    let (_, a, _) = made("second-a", &standin, "mirror_second", |d| brought_in(d, lists));
    synced(&a);
    // A new computer: it signs in, has the first one's lists from the account, and then takes the phone's in too.
    let (b_dir, b) = signed_in("second-b", &standin, "mirror_second", |_| {});
    synced(&b);
    assert_eq!(playlist_names(&b), vec!["Daily Mix 1", "Gym"]);
    let (status, summary) = post(&b, "/api/import", library_file(lists, &[]));
    assert_eq!((status, &summary["summary"]["playlists_added"]), (200, &json!(0)), "{summary}");
    synced(&b);
    synced(&a);
    for base in [&a, &b] {
        assert_eq!(playlist_names(base), vec!["Daily Mix 1", "Gym"]);
    }
    assert_eq!(playlist_named(&b_dir, "Daily Mix 1"), songs(&["Beta", "Gamma"]));
}

/// The space's settings as the other devices read them.
fn settings(standin: &Standin, sid: &str, k: &[u8]) -> MirrorConfig {
    let env: Envelope = serde_json::from_value(standin.space(sid).config.expect("settings").0).unwrap();
    read_config(&open(&data_key(k, sid), sid, place::CONFIG, &env).unwrap()).unwrap()
}

/// The space's settings as another app writes them, with these names of lists (none: it doesn't know them).
fn write_the_names(standin: &Standin, sid: &str, (k, epoch): &(Vec<u8>, i64), from: BTreeMap<String, String>) {
    let old = settings(standin, sid, k);
    let next = MirrorConfig { at: Hlc(old.at.0 + 1, 0, old.at.2.clone()), from, ..old };
    let env = seal(&data_key(k, sid), sid, *epoch, place::CONFIG, &config_doc(&next)).unwrap();
    let mut world = standin.world();
    let slot = &mut world.spaces.get_mut(sid).unwrap().config;
    let at = slot.as_ref().unwrap().1;
    *slot = Some((serde_json::to_value(env).unwrap(), at + 1));
}

#[test]
fn the_settings_say_which_list_of_a_phone_s_each_copy_was_taken_from() {
    let standin = Standin::new();
    let (_, a, sid) = made("from-a", &standin, "mirror_from", |d| {
        seeded(d, &[], &[("Made here", &["Alpha"])], &[]);
        brought_in(
            d,
            &[
                ("spotify-37i9dQZF1E35w5OSqpLQLs", "Daily Mix 1", &["Beta", "Gamma"]),
                ("spotify-album-6dVIqQ8qmQ5GBnJ9shOYGE", "An Album", &["Delta"]),
                ("stash-mix-daily-discover", "Daily Discover", &["Echo"]),
                // The phone's own playlists: it sends them itself.
                ("custom_1760000000000", "Gym", &["Zeta"]),
                ("qobuz-playlist-4711", "Saved from Qobuz", &["Eta"]),
                // An id no reader takes: left out, never written again and again.
                ("spotify-user:ann:collection", "Odd", &["Theta"]),
            ],
        );
    });
    synced(&a);
    let (k, epoch) = space_key(&standin, "mirror_from");
    // The lists named, each with the name of the playlist it is named for.
    let named = || -> Vec<(String, String)> {
        let ops = log_ops(&standin, &sid, &k);
        let name = |mid: &str| ops.iter().rev().find_map(|(_, o)| match o { MirrorOp::Pl(p) if p.id == mid => Some(p.name.clone()), _ => None });
        let mut out: Vec<_> = settings(&standin, &sid, &k).from.iter().map(|(mid, list)| (name(mid).expect("sent"), list.clone())).collect();
        out.sort();
        out
    };
    let copies: Vec<(String, String)> = [
        ("An Album", "spotify-album-6dVIqQ8qmQ5GBnJ9shOYGE"),
        ("Daily Discover", "stash-mix-daily-discover"),
        ("Daily Mix 1", "spotify-37i9dQZF1E35w5OSqpLQLs"),
    ]
    .map(|(n, l)| (n.to_string(), l.to_string()))
    .to_vec();
    assert_eq!(named(), copies);
    assert_eq!(settings(&standin, &sid, &k).ids.len(), 7);

    // Another computer whose copy of a Spotify list became the first one's own playlist (same songs) doesn't call it a copy.
    let (_, b) = signed_in("from-b", &standin, "mirror_from", |d| brought_in(d, &[("spotify-5QzYhZ4vJkq0q8bQp2n7Lw", "Made here", &["Alpha"])]));
    synced(&b);
    assert_eq!(playlist_names(&b).len(), 7);
    assert_eq!(named(), copies);

    // Settings written since by an app that leaves it out: said again, once.
    write_the_names(&standin, &sid, &(k.clone(), epoch), BTreeMap::new());
    let writes = || standin.calls("PUT", &format!("/spaces/{sid}/slots/config")).len();
    let before = writes();
    synced(&a);
    assert_eq!(named(), copies);
    synced(&b);
    synced(&a);
    assert_eq!(writes(), before + 1);
}

/// A listener's playlist on Spotify: one that Spotify changes by itself is never found by its name and its songs.
const WEEKLY: &str = "spotify-0wpFuhNdMabcDEF0000003";

/// The phone's Weekly with these songs, made at a time no other was, as it calls it: by its number in a file, [`WEEKLY`] by cable.
fn weekly(id: &str, titles: &[&str]) -> Incoming {
    let song = |t: &&str| Song { title: t.to_string(), artist: "The Band".into(), duration_ms: Some(200_000), ..Song::default() };
    let weekly = Playlist {
        external_id: id.into(),
        name: "Weekly".into(),
        items: titles.iter().map(song).collect(),
        created_at_ms: Some(1_700_000_000_007),
        updated_at_ms: Some(1_700_000_000_007),
        ..Playlist::default()
    };
    Incoming { source: "web-library", generator: Some("Stash for Android 0.9.128".into()), playlists: vec![weekly], ..Incoming::default() }
}

/// It comes into the library in `dir` by cable. The playlists that made.
fn weekly_by_cable(dir: &Path, titles: &[&str]) -> usize {
    let sent = weekly(WEEKLY, titles);
    lib(dir).import_mirroring(&sent, &[WEEKLY.to_string()].into(), &sent.playlists).unwrap().playlists_added
}

#[test]
fn a_list_found_in_the_account_by_cable_is_named_for_the_computers_after_it() {
    let standin = Standin::new();
    // The first computer has it from the phone's file, which doesn't say what it is.
    let (a_dir, a, sid) = made("named-a", &standin, "mirror_named", |d| {
        lib(d).import(&weekly("app-5", &["Alpha", "Beta"])).unwrap();
    });
    synced(&a);
    let key = space_key(&standin, "mirror_named");
    let named = || settings(&standin, &sid, &key.0).from.into_values().collect::<Vec<_>>();
    assert!(named().is_empty());
    let (b_dir, b) = signed_in("named-b", &standin, "mirror_named", |_| {});
    synced(&b);
    assert_eq!(weekly_by_cable(&b_dir, &["Alpha", "Beta"]), 0);
    synced(&b);
    assert_eq!(named(), [WEEKLY]);
    // The third gets it by cable a week later, with other songs. Those it had may be the listener's.
    let (c_dir, c) = signed_in("named-c", &standin, "mirror_named", |_| {});
    synced(&c);
    assert_eq!(weekly_by_cable(&c_dir, &["Gamma"]), 0);
    synced(&c);
    synced(&a);
    assert_eq!((playlist_names(&a), playlist_named(&a_dir, "Weekly")), (vec!["Weekly".to_string()], songs(&["Gamma", "Alpha", "Beta"])));
    // Another device that says it is the copy of another list is left to say so: two that both know better would write forever.
    let other = "youtube-PLabcdefghijklmnopqrstu0000005";
    let mine = settings(&standin, &sid, &key.0).from;
    write_the_names(&standin, &sid, &key, mine.into_keys().map(|mid| (mid, other.to_string())).collect());
    synced(&b);
    assert_eq!(named(), [other]);
}

#[test]
fn a_list_the_account_made_the_second_of_two_still_follows_the_phone() {
    let standin = Standin::new();
    let from_the_file = |dir: &Path| {
        lib(dir).import(&weekly("app-5", &["Beta", "Gamma"])).unwrap();
    };
    let other = |dir: &Path| seeded(dir, &[], &[("Weekly", &["Alpha"])], &[]);
    // The other of its name is in the account when this computer signs in.
    let (_, a, _) = made("one-name-a", &standin, "mirror_one_name", other);
    synced(&a);
    let after = signed_in("one-name-b", &standin, "mirror_one_name", from_the_file);
    synced(&after.1);
    // Both come into the account at once: the other computer adds its own before this one's songs are there.
    let (a_dir, a, sid) = made("one-moment-a", &standin, "mirror_one_moment", |_| {});
    synced(&a);
    let at_once = signed_in("one-moment-b", &standin, "mirror_one_moment", |_| {});
    synced(&at_once.1);
    from_the_file(&at_once.0);
    standin.queue("POST", &format!("/spaces/{sid}/log"), 503, "unavailable", json!({}));
    assert_eq!(sync(&at_once.1)["outcome"], "retry");
    other(&a_dir);
    synced(&a);
    synced(&at_once.1);
    for (dir, base) in [after, at_once] {
        assert_eq!(playlist_named(&dir, "Weekly (computer)"), songs(&["Beta", "Gamma"]));
        assert_eq!(weekly_by_cable(&dir, &["Delta"]), 0);
        assert_eq!(playlist_names(&base).len(), 2);
    }
}

/// `len` letters and digits as random as a service's ids, the same for the same `seed`.
fn random(seed: &str, len: usize) -> String {
    let bytes = [sha256(seed.as_bytes()), sha256(format!("{seed} on").as_bytes())].concat();
    b64u(&bytes).chars().filter(char::is_ascii_alphanumeric).take(len).collect()
}

/// `n` lists of a phone's by their ids there, as long as the real ones: of 25, five playlists, a mix and nineteen saved albums, from
/// Spotify and YouTube Music.
fn many_lists(n: usize) -> Vec<String> {
    let id = |i: usize, len: usize| random(&format!("list {i}"), len);
    (0..n)
        .map(|i| match i % 25 {
            0..4 => format!("spotify-{}", id(i, 22)),
            4 => format!("youtube-PL{}", id(i, 32)),
            5 => format!("spotify-37i9dQZF1E{}", id(i, 12)),
            6..20 => format!("spotify-album-{}", id(i, 22)),
            _ => format!("youtube-MPREb_{}", id(i, 11)),
        })
        .collect()
}

/// The settings name as many of `lists` as the service takes of them (65,536 characters), playlists before mixes and mixes before
/// saved albums, with room for what the phone adds.
fn names_what_fits(told: &MirrorConfig, lists: &[String]) {
    let sealed = |c: &MirrorConfig| seal(&[7; 32], "s_test", 1, place::CONFIG, &config_doc(c)).unwrap().c.len();
    let kind = |list: &str| match list {
        l if l.contains("-album-") || l.contains("-MPREb") => "album",
        l if l.contains("-37i9dQZF1E") => "mix",
        _ => "playlist",
    };
    // How many of a kind there are, and how many of them the settings name.
    let of = |k: &str| (lists.iter().filter(|l| kind(l) == k).count(), told.from.values().filter(|l| kind(l) == k).count());
    let ((playlists, named_playlists), (mixes, named_mixes), (albums, named_albums)) = (of("playlist"), of("mix"), of("album"));
    let counts = format!("{named_playlists} of {playlists} playlists, {named_mixes} of {mixes} mixes, {named_albums} of {albums} albums");
    assert!(named_mixes == 0 || named_playlists == playlists, "{counts}");
    assert!(named_albums == 0 || named_mixes == mixes, "{counts}");
    // Another name, or what the phone writes back with 200 playlists of its own, is still taken; names are left out only for that.
    let size = sealed(told);
    assert!(size <= 57_400 && (size > 57_250 || named_albums == albums), "{size} characters: {counts}");
    let mut back = told.clone();
    back.ids.extend((0..200).map(|i| format!("m_{}", random(&format!("the phone's {i}"), 16))));
    assert!(sealed(&back) <= 65_536, "{} characters", sealed(&back));
}

#[test]
fn the_settings_name_as_many_of_a_phone_s_lists_as_the_service_takes() {
    for n in [1_000, 1_500, 3_000] {
        let lists = many_lists(n);
        let ids: Vec<String> = (0..n).map(|i| format!("m_{}", random(&format!("mirror {i}"), 16))).collect();
        let mut told = MirrorConfig { ids: ids.clone(), ..MirrorConfig::off(Hlc(1_760_000_000_000, 0, "d_00000001".into())) };
        // One computer's copies, half of the lists; then another's, the other half: those named before stay, whichever writes next.
        for half in [0, 1] {
            let before = told.from.clone();
            told.from.extend(ids.iter().cloned().zip(lists.iter().cloned()).skip(half).step_by(2));
            told.fit_from(&before);
            let albums = |from: &BTreeMap<String, String>| from.values().filter(|l| l.contains("-album-") || l.contains("-MPREb")).count();
            let gone = before.iter().filter(|(mid, _)| !told.from.contains_key(*mid)).count();
            assert_eq!(gone, albums(&before).saturating_sub(albums(&told.from)), "only albums made room, and none for an album");
        }
        names_what_fits(&told, &lists);
        assert_eq!(told.from.len() == n, n == 1_000);
        // The same again at the next run, whatever its stamp.
        let mut next = MirrorConfig { at: Hlc(1_760_000_123_456, 7, "d_00000002".into()), from: ids.into_iter().zip(lists).collect(), ..told.clone() };
        next.fit_from(&told.from);
        assert_eq!(next.from, told.from);
    }
}

/// A computer with `n` lists taken from a phone, in an account: what is made on it is sent, and the names are said once.
fn with_lists_taken_from_a_phone(n: usize, account: &str) {
    let standin = Standin::new();
    let lists = many_lists(n);
    let (_, a, sid) = made(account, &standin, account, |d| {
        seeded(d, &["Alpha"], &[], &[]);
        let names: Vec<String> = (0..n).map(|i| format!("List {i}")).collect();
        let taken: Vec<(&str, &str, &[&str])> = lists.iter().zip(&names).map(|(id, name)| (id.as_str(), name.as_str(), &["Alpha"][..])).collect();
        brought_in(d, &taken);
    });
    synced(&a);
    let (k, _) = space_key(&standin, account);
    let told = settings(&standin, &sid, &k);
    assert_eq!(told.ids.len(), n);
    names_what_fits(&told, &lists);
    let writes = || standin.calls("PUT", &format!("/spaces/{sid}/slots/config")).len();
    let before = writes();
    post(&a, "/api/tracks/like", json!({ "id": lib_track(&a, "Alpha"), "liked": false }));
    synced(&a);
    assert_eq!(like_ops(&log_ops(&standin, &sid, &k)), (1, 1), "what was made here is sent");
    assert_eq!((writes(), settings(&standin, &sid, &k)), (before, told));
}

#[test]
fn a_computer_with_1500_lists_from_a_phone_goes_on_sending_what_is_made_on_it() {
    with_lists_taken_from_a_phone(1_500, "mirror_many");
}

#[test]
#[ignore = "takes a minute"]
fn a_computer_with_3000_lists_from_a_phone_goes_on_sending_what_is_made_on_it() {
    with_lists_taken_from_a_phone(3_000, "mirror_very_many");
}

#[test]
fn settings_that_refuse_the_names_keep_nothing_back_that_was_made_here() {
    let standin = Standin::new();
    let (_, a, sid) = made("from-refused", &standin, "mirror_from_refused", |d| {
        seeded(d, &["Alpha"], &[], &[]);
        brought_in(d, &[("spotify-5QzYhZ4vJkq0q8bQp2n7Lw", "Taken", &["Beta"])]);
    });
    synced(&a);
    let key = space_key(&standin, "mirror_from_refused");
    write_the_names(&standin, &sid, &key, BTreeMap::new());
    let slot = format!("/spaces/{sid}/slots/config");
    for _ in 0..1_000 {
        standin.queue("PUT", &slot, 400, "bad_request", json!({}));
    }
    post(&a, "/api/tracks/like", json!({ "id": lib_track(&a, "Beta"), "liked": true }));
    synced(&a);
    assert_eq!(like_ops(&log_ops(&standin, &sid, &key.0)), (2, 0), "Alpha and Beta");
    assert!(settings(&standin, &sid, &key.0).from.is_empty());
    // Said once the service takes them.
    standin.world().queued.clear();
    synced(&a);
    assert_eq!(settings(&standin, &sid, &key.0).from.len(), 1);
}

#[test]
fn a_playlist_with_a_song_the_account_s_lacks_stays_two() {
    let standin = Standin::new();
    let (a_dir, a, _) = made("same-extra-a", &standin, "mirror_same_extra", |d| seeded(d, &[], &[("Road trip", &["Alpha", "Gamma"])], &[]));
    synced(&a);
    let (b_dir, b) = signed_in("same-extra-b", &standin, "mirror_same_extra", |d| seeded(d, &[], &[("Road trip", &["Alpha", "Zeta"])], &[]));
    synced(&b);
    synced(&a);
    for (dir, base) in [(&a_dir, &a), (&b_dir, &b)] {
        assert_eq!(playlist_names(base), vec!["Road trip", "Road trip (computer)"]);
        assert_eq!(playlist_named(dir, "Road trip"), songs(&["Alpha", "Gamma"]));
        assert_eq!(playlist_named(dir, "Road trip (computer)"), songs(&["Alpha", "Zeta"]));
    }
}

#[test]
fn the_account_s_playlist_arriving_while_one_of_its_songs_waits_here_unsent_is_one() {
    let standin = Standin::new();
    let (_, a, sid) = made("same-arrive-a", &standin, "mirror_same_arrive", |d| seeded(d, &["Alpha", "Gamma"], &[], &[]));
    synced(&a);
    let (b_dir, b) = signed_in("same-arrive-b", &standin, "mirror_same_arrive", |_| {});
    synced(&b);
    // Both make "Road" between runs; the first computer's goes first and reaches the second in its pull, before it adds its own.
    let track = |dir: &Path, t: &str| lib(dir).search(t, 1).unwrap()[0].id;
    post(&a, "/api/playlists", json!({ "name": "Road" }));
    let road_a = playlist_id(&a, "Road");
    let (alpha, gamma) = (lib_track(&a, "Alpha"), lib_track(&a, "Gamma"));
    post(&a, &format!("/api/playlists/{road_a}/add"), json!({ "ids": [alpha, gamma] }));
    synced(&a);
    post(&b, "/api/playlists", json!({ "name": "Road" }));
    let road_b = playlist_id(&b, "Road");
    post(&b, &format!("/api/playlists/{road_b}/add"), json!({ "ids": [track(&b_dir, "Gamma")] }));
    let after = log_posts(&standin, &sid);
    synced(&b);
    assert_eq!(playlist_names(&b), vec!["Road"]);
    assert_eq!(playlist_id(&b, "Road"), road_b, "the second computer's own playlist became the first's");
    assert_eq!(playlist_named(&b_dir, "Road"), songs(&["Alpha", "Gamma"]));
    let (k, _) = space_key(&standin, "mirror_same_arrive");
    let sent = posted_playlists(&standin, &sid, &k, &newest_device(&standin, &sid), after);
    assert!(sent.is_empty(), "{sent:?}");
    synced(&a);
    assert_eq!(playlist_names(&a), vec!["Road"]);
}

/// A song's row on a running core, found by its title.
fn lib_track(base: &str, title: &str) -> i64 {
    let (_, rows) = get(base, "/api/tracks?offset=0&limit=200");
    rows["rows"].as_array().unwrap().iter().find(|t| t["title"] == title).unwrap()["id"].as_i64().unwrap()
}

#[test]
fn a_like_that_couldn_t_be_written_here_comes_in_on_the_next_run_and_is_never_sent_back_as_an_unlike() {
    let standin = Standin::new();
    let (a_dir, a, sid) = made("unwritten-a", &standin, "mirror_unwritten", |d| seeded(d, &["Alpha"], &[], &[]));
    synced(&a);
    let (b_dir, b) = signed_in("unwritten-b", &standin, "mirror_unwritten", |_| {});
    synced(&b);
    assert_eq!(liked(&b_dir), titles(&["Alpha"]));
    // The first computer likes another song.
    let beta = lib(&a_dir)
        .adopt(&Song { title: "Beta".into(), artist: "The Band".into(), duration_ms: Some(200_000), ..Song::default() })
        .unwrap();
    post(&a, "/api/tracks/like", json!({ "id": beta, "liked": true }));
    synced(&a);
    // On the second, the library refuses every like for one run (a full disk, a lock): the run stops, nothing applied.
    let db = rusqlite::Connection::open(b_dir.join("library.db")).unwrap();
    db.execute_batch(
        "CREATE TRIGGER test_like_fails BEFORE UPDATE OF liked_at_ms ON tracks WHEN NEW.liked_at_ms IS NOT NULL
         BEGIN SELECT RAISE(ABORT, 'the disk is full'); END;",
    )
    .unwrap();
    let v = sync(&b);
    assert_eq!(v["outcome"], "retry", "{v}");
    assert_eq!(liked(&b_dir), titles(&["Alpha"]));
    // Written again: the like comes in, and nothing goes back (before, the base said it was applied and the next run sent
    // an unlike for it to every device).
    db.execute_batch("DROP TRIGGER test_like_fails;").unwrap();
    synced(&b);
    assert_eq!(liked(&b_dir), titles(&["Alpha", "Beta"]));
    let (k, _) = space_key(&standin, "mirror_unwritten");
    assert_eq!(like_ops(&log_ops(&standin, &sid, &k)), (2, 0), "Alpha and Beta liked, nothing unliked");
    synced(&a);
    assert_eq!(liked(&a_dir), titles(&["Alpha", "Beta"]));
}

#[test]
fn a_batch_of_its_own_that_landed_behind_another_device_s_is_never_applied_back_over_a_later_edit() {
    let standin = Standin::new();
    let (a_dir, a, sid) = made("own-behind", &standin, "mirror_own_behind", |d| seeded(d, &[], &[("Road trip", &["Alpha"])], &[]));
    synced(&a);
    let road = playlist_id(&a, "Road trip");
    let beta = lib(&a_dir)
        .adopt(&Song { title: "Beta".into(), artist: "The Band".into(), duration_ms: Some(200_000), ..Song::default() })
        .unwrap();
    post(&a, &format!("/api/playlists/{road}/add"), json!({ "ids": [beta] }));
    // While this computer reads the log, another device posts: its own batch (Beta added) then lands one past what it read.
    let log_after = format!("/spaces/{sid}/log/after/*");
    standin.world().slow.push(("GET".into(), log_after.clone(), 1_500));
    let running = {
        let a = a.clone();
        std::thread::spawn(move || sync(&a))
    };
    std::thread::sleep(Duration::from_millis(600));
    {
        let (k, epoch) = space_key(&standin, "mirror_own_behind");
        let env = seal(&data_key(&k, &sid), &sid, epoch, place::LOG, &ops_doc("d_anotherdevice01", &[])).unwrap();
        let mut w = standin.world();
        let now = w.time;
        let sp = w.spaces.get_mut(&sid).unwrap();
        sp.head += 1;
        let seq = sp.head;
        sp.log.push(LogRow { seq, device: "d_anotherdevice01".into(), epoch, server_at: now, env: serde_json::to_value(env).unwrap() });
    }
    assert_eq!(running.join().unwrap()["outcome"], "done");
    standin.world().slow.retain(|(_, p, _)| *p != log_after);
    // Then Beta is taken off here again, and the next run reads both entries back.
    post(&a, &format!("/api/playlists/{road}/remove"), json!({ "index": 1 }));
    synced(&a);
    assert_eq!(playlist_named(&a_dir, "Road trip"), songs(&["Alpha"]), "its own older batch put Beta back");
    let (k, _) = space_key(&standin, "mirror_own_behind");
    let me = standin.space(&sid).devices.iter().find(|d| d.kind == "desktop").unwrap().id.clone();
    let sent = posted_playlists(&standin, &sid, &k, &me, 0);
    assert_eq!(sent.last(), Some(&("Road trip".to_string(), songs(&["Alpha"]))), "{sent:?}");
}

#[test]
fn a_playlist_made_after_a_delete_everywhere_that_takes_its_row_id_is_a_new_one_and_the_delete_goes() {
    let standin = Standin::new();
    let (a_dir, a, sid) = made("reused-a", &standin, "mirror_reused", |d| seeded(d, &[], &[("Old", &["Alpha"])], &[]));
    synced(&a);
    let (b_dir, b) = signed_in("reused-b", &standin, "mirror_reused", |_| {});
    synced(&b);
    assert_eq!(playlist_named(&b_dir, "Old"), songs(&["Alpha"]));
    let (k, _) = space_key(&standin, "mirror_reused");
    let me = standin.space(&sid).devices.iter().find(|d| d.kind == "desktop").unwrap().id.clone();
    let sent_before = log_posts(&standin, &sid);

    // Deleted on every device; before the mirror runs, a new playlist is made: it takes the same row id.
    let old = playlist_id(&a, "Old");
    let (status, _) = post(&a, &format!("/api/playlists/{old}/delete"), json!({}));
    assert_eq!(status, 200);
    let (_, made) = post(&a, "/api/playlists", json!({ "name": "New" }));
    let new = made["id"].as_i64().unwrap();
    assert_eq!(new, old, "the row id is taken again");
    let beta = lib(&a_dir)
        .adopt(&Song { title: "Beta".into(), artist: "The Band".into(), duration_ms: Some(200_000), ..Song::default() })
        .unwrap();
    post(&a, &format!("/api/playlists/{new}/add"), json!({ "ids": [beta] }));
    synced(&a);
    synced(&b);

    // The delete went, and the new playlist went as a new one: never as the old one's songs.
    let sent = posted_playlists(&standin, &sid, &k, &me, sent_before);
    assert!(sent.contains(&("Old".to_string(), None)), "no delete went: {sent:?}");
    assert!(sent.contains(&("New".to_string(), songs(&["Beta"]))), "{sent:?}");
    assert!(playlist_named(&b_dir, "Old").is_none());
    assert_eq!(playlist_named(&b_dir, "New"), songs(&["Beta"]));
    let mirror_ids: Vec<String> = lib(&a_dir).mirror_ids().unwrap().into_keys().collect();
    assert_eq!(mirror_ids.len(), 1, "{mirror_ids:?}");
}

/// A file with no tags in playlist `name` at `index`: a song the mirror can't describe (never sent, never another device's).
fn untagged_in(dir: &Path, name: &str, index: usize) -> i64 {
    let mut library = lib(dir);
    let file = stash_core::NewTrack {
        title: "untitled 07".into(),
        artist: stash_core::scan::UNKNOWN_ARTIST.into(),
        album_artist: None,
        album: None,
        year: None,
        disc_no: 1,
        track_no: 0,
        duration_ms: 200_000,
        isrc: None,
        origin: stash_core::Origin::File,
        addon_id: None,
        locator: dir.join("untitled 07.flac").to_string_lossy().into_owned(),
        codec: Some("flac".into()),
        sample_rate: Some(44_100),
        bit_depth: Some(16),
        added_at: 1_700_000_000,
        file_size: Some(1),
        file_mtime: Some(1),
    };
    library.add_tracks([file]).unwrap();
    let id = library.search("untitled 07", 1).unwrap()[0].id;
    let pl = library.playlists().unwrap().into_iter().find(|p| p.name == name).unwrap().id;
    let mut rows: Vec<i64> = library.playlist_tracks_at(pl, 0, 100).unwrap().into_iter().map(|t| t.id).collect();
    rows.insert(index, id);
    drop(library);
    rusqlite::Connection::open(dir.join("library.db")).unwrap().execute("DELETE FROM playlist_items WHERE playlist_id = ?1", [pl]).unwrap();
    lib(dir).add_to_playlist(pl, &rows, 1_000).unwrap();
    id
}

fn rows_of(dir: &Path, name: &str) -> Vec<String> {
    let library = lib(dir);
    let pl = library.playlists().unwrap().into_iter().find(|p| p.name == name).unwrap().id;
    library.playlist_tracks_at(pl, 0, 100).unwrap().into_iter().map(|t| t.title).collect()
}

#[test]
fn a_file_with_no_tags_stays_in_a_mirrored_playlist_another_device_edits() {
    let standin = Standin::new();
    let (a_dir, a, _) = made("untagged-a", &standin, "mirror_untagged", |d| {
        seeded(d, &[], &[("Road trip", &["Alpha", "Beta"])], &[]);
        untagged_in(d, "Road trip", 1);
    });
    assert_eq!(rows_of(&a_dir, "Road trip"), ["Alpha", "untitled 07", "Beta"]);
    synced(&a);
    let (b_dir, b) = signed_in("untagged-b", &standin, "mirror_untagged", |_| {});
    synced(&b);
    assert_eq!(playlist_named(&b_dir, "Road trip"), songs(&["Alpha", "Beta"]), "the file never went");
    // The other computer adds a song; this one takes the edit in, and its file stays where it was.
    let gamma = lib(&b_dir)
        .adopt(&Song { title: "Gamma".into(), artist: "The Band".into(), duration_ms: Some(200_000), ..Song::default() })
        .unwrap();
    let road = playlist_id(&b, "Road trip");
    post(&b, &format!("/api/playlists/{road}/add"), json!({ "ids": [gamma] }));
    synced(&b);
    synced(&a);
    assert_eq!(rows_of(&a_dir, "Road trip"), ["Alpha", "untitled 07", "Beta", "Gamma"]);
    synced(&b);
    assert_eq!(playlist_named(&b_dir, "Road trip"), songs(&["Alpha", "Beta", "Gamma"]));
}

#[test]
fn a_playlist_holding_a_file_with_no_tags_is_never_the_same_songs_as_one_in_the_space() {
    let standin = Standin::new();
    let (a_dir, a, _) = made("untagged-same-a", &standin, "mirror_untagged_same", |d| seeded(d, &[], &[("Road trip", &["Alpha", "Beta"])], &[]));
    synced(&a);
    let a_mid = lib(&a_dir).mirror_ids().unwrap().into_keys().next().expect("mirrored");
    // The second computer holds the same songs and a file of its own: two playlists, its own never filled from the space.
    let (b_dir, b) = signed_in("untagged-same-b", &standin, "mirror_untagged_same", |d| {
        seeded(d, &[], &[("Road trip", &["Alpha", "Beta"])], &[]);
        untagged_in(d, "Road trip", 2);
    });
    synced(&b);
    synced(&b);
    let library = lib(&b_dir);
    let mine = library.playlists().unwrap().into_iter().find(|p| rows_of(&b_dir, &p.name).contains(&"untitled 07".to_string())).unwrap();
    assert_eq!(rows_of(&b_dir, &mine.name), ["Alpha", "Beta", "untitled 07"]);
    let ids = library.mirror_ids().unwrap();
    assert_ne!(ids.iter().find(|(_, p)| **p == mine.id).map(|(m, _)| m.as_str()), Some(a_mid.as_str()), "adopted as the space's");
    assert_eq!(ids.len(), 2, "{ids:?}");
}

#[test]
fn a_library_signed_in_again_under_a_new_device_id_never_takes_its_own_plays_as_another_device_s() {
    let standin = Standin::new();
    let (_, a, _) = made("own-plays-a", &standin, "mirror_own_plays", |d| seeded(d, &[], &[], &[("Alpha", PLAYED)]));
    synced(&a);
    let (b_dir, b) = signed_in("own-plays-b", &standin, "mirror_own_plays", |d| seeded(d, &[], &[], &[("Beta", PLAYED + 10)]));
    synced(&b);
    synced(&a);
    let mirrored = |dir: &Path| -> Vec<String> {
        let mut t: Vec<String> = rusqlite::Connection::open(dir.join("library.db"))
            .unwrap()
            .prepare("SELECT title FROM mirror_plays")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        t.sort();
        t
    };
    assert_eq!(mirrored(&b_dir), ["Alpha"]);
    // Signed out, and the library taken to a new computer (or this one's link file lost): it signs in as a new device, and
    // its own play, sent under the id it had, is in the space as that device's.
    let (status, _) = post(&b, "/api/account/signout", json!({}));
    assert_eq!(status, 200);
    wait_until("the signed-out computer forgets the mirror", || lib(&b_dir).mirror_space().unwrap().is_none());
    let c_dir = scratch("mirror", "own-plays-c");
    {
        let conn = rusqlite::Connection::open(b_dir.join("library.db")).unwrap();
        conn.execute("VACUUM INTO ?1", [c_dir.join("library.db").to_string_lossy()]).unwrap();
    }
    let c = core(&c_dir, &standin);
    let (status, view) = post(&c, "/api/account/signin", json!({ "name": "mirror_own_plays", "password": PASSWORD }));
    assert_eq!(status, 200, "{view}");
    synced(&c);
    synced(&c);
    // Only the other computer's play is another device's there: its own Beta is in its own plays, once.
    assert_eq!(mirrored(&c_dir), ["Alpha"]);
    let (_, history) = get(&c, "/api/history/mirrored?offset=0&limit=10");
    assert_eq!(history["rows"].as_array().unwrap().len(), 1, "{history}");
    let (_, own) = get(&c, "/api/history?offset=0&limit=10");
    assert_eq!(own["rows"].as_array().unwrap().len(), 1, "{own}");
}

#[test]
fn a_mirrored_playlist_the_settings_don_t_name_now_is_not_deleted_until_the_delete_can_go() {
    let standin = Standin::new();
    let (_, a, _) = made("not-yet-a", &standin, "mirror_not_yet", |d| seeded(d, &[], &[("Road trip", &["Alpha"])], &[]));
    synced(&a);
    let (b_dir, b) = signed_in("not-yet-b", &standin, "mirror_not_yet", |_| {});
    synced(&b);
    let road = playlist_id(&b, "Road trip");
    let (_, removal) = get(&b, &format!("/api/mirror/removal/{road}"));
    assert_eq!(removal, json!({ "how": "allDevices", "send": true }));
    // The settings as last read here don't name it (another device's write took it out; the next run names it again).
    {
        let mut library = lib(&b_dir);
        let mut saved = stash_core::link::mirror::record::Saved::default();
        let mut r = library.mirror_load(&mut saved).unwrap().unwrap();
        let mid = r.map.iter().find(|(_, p)| **p == road).map(|(m, _)| m.clone()).unwrap();
        r.config.as_mut().unwrap().ids.retain(|id| *id != mid);
        library.mirror_save(&mut saved, &r).unwrap();
    }
    // Not "only here" (the other computer keeps its copy, and this one would come back): not yet, and nothing is deleted.
    let (_, removal) = get(&b, &format!("/api/mirror/removal/{road}"));
    assert_eq!(removal["how"], "notYet", "{removal}");
    let (status, _) = post(&b, &format!("/api/playlists/{road}/delete"), json!({}));
    assert_eq!(status, 409);
    assert_eq!(playlist_named(&b_dir, "Road trip"), songs(&["Alpha"]));
    // Named again by the next run: the delete goes from every device.
    synced(&b);
    let (_, removal) = get(&b, &format!("/api/mirror/removal/{road}"));
    assert_eq!(removal, json!({ "how": "allDevices", "send": true }));
}

#[test]
fn sending_held_unlikes_that_fails_asks_again_on_the_next_run() {
    let standin = Standin::new();
    let many: Vec<String> = (0..60).map(|i| format!("Song {i:02}")).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    let (a_dir, a, sid) = made("held-fail-a", &standin, "mirror_held_fail", |d| seeded(d, &many, &[], &[]));
    synced(&a);
    let (k, _) = space_key(&standin, "mirror_held_fail");
    {
        let mut library = lib(&a_dir);
        for (id, _) in library.mirror_liked().unwrap() {
            library.set_liked(id, false, 2_000).unwrap();
        }
    }
    assert_eq!(synced(&a)["heldRemovals"], 60);
    // "Send them", and the push fails (the service busy): nothing went.
    standin.queue("POST", &format!("/spaces/{sid}/log"), 503, "unavailable", json!({}));
    let (_, v) = post(&a, "/api/mirror/release", json!({ "send": true }));
    assert_eq!(v["outcome"], "retry", "{v}");
    assert_eq!(like_ops(&log_ops(&standin, &sid, &k)).1, 0);
    // The next run asks again (the allowance was for that push), rather than send 60 unlikes on its own later.
    assert_eq!(synced(&a)["heldRemovals"], 60);
    assert_eq!(like_ops(&log_ops(&standin, &sid, &k)).1, 0);
    let (_, v) = post(&a, "/api/mirror/release", json!({ "send": true }));
    assert_eq!(v["outcome"], "done", "{v}");
    assert_eq!(like_ops(&log_ops(&standin, &sid, &k)).1, 60);
}

#[test]
fn signing_out_forgets_the_mirror_before_it_answers() {
    let standin = Standin::new();
    let (_, a, _) = made("out-now-a", &standin, "mirror_out_now", |d| seeded(d, &[], &[("Road trip", &["Alpha"])], &[]));
    synced(&a);
    let (b_dir, b) = signed_in("out-now-b", &standin, "mirror_out_now", |_| {});
    synced(&b);
    assert!(!lib(&b_dir).mirror_ids().unwrap().is_empty());
    let (status, _) = post(&b, "/api/account/signout", json!({}));
    assert_eq!(status, 200);
    // At once, not when the mirror's thread next looks: no state, no playlist mirroring; the playlist stays.
    let l = lib(&b_dir);
    assert!(l.mirror_space().unwrap().is_none() && l.mirror_ids().unwrap().is_empty());
    assert_eq!(playlist_named(&b_dir, "Road trip"), songs(&["Alpha"]));
}

#[test]
fn a_run_in_progress_never_holds_up_the_delete_question_and_a_delete_waits_only_a_moment() {
    let standin = Standin::new();
    let (a_dir, a, sid) = made("busy-a", &standin, "mirror_busy", |d| seeded(d, &[], &[("Road trip", &["Alpha"])], &[]));
    synced(&a);
    let road = playlist_id(&a, "Road trip");
    // A run that takes a while (a slow read of the log).
    let log_after = format!("/spaces/{sid}/log/after/*");
    standin.world().slow.push(("GET".into(), log_after.clone(), 6_000));
    let running = {
        let a = a.clone();
        std::thread::spawn(move || sync(&a))
    };
    std::thread::sleep(Duration::from_millis(500));
    let asked = Instant::now();
    let (_, removal) = get(&a, &format!("/api/mirror/removal/{road}"));
    assert_eq!(removal, json!({ "how": "allDevices", "send": true }));
    assert!(asked.elapsed() < Duration::from_secs(2), "the question waited {:?}", asked.elapsed());
    // The delete itself waits a moment for the run, then says "still catching up": nothing removed.
    let asked = Instant::now();
    let (status, _) = post(&a, &format!("/api/playlists/{road}/delete"), json!({}));
    assert_eq!(status, 409);
    assert!(asked.elapsed() < Duration::from_secs(5), "the delete waited {:?}", asked.elapsed());
    assert_eq!(playlist_named(&a_dir, "Road trip"), songs(&["Alpha"]));
    running.join().unwrap();
    standin.world().slow.retain(|(_, p, _)| *p != log_after);
    // Once the run is over, it goes from every device.
    let (status, _) = post(&a, &format!("/api/playlists/{road}/delete"), json!({}));
    assert_eq!(status, 200);
    assert!(playlist_named(&a_dir, "Road trip").is_none());
}

#[test]
fn a_delete_from_another_device_that_couldn_t_be_done_here_is_done_on_the_next_run_and_never_comes_back() {
    let standin = Standin::new();
    let (a_dir, a, sid) = made("gone-a", &standin, "mirror_gone", |d| seeded(d, &[], &[("Road trip", &["Alpha"])], &[]));
    synced(&a);
    let (b_dir, b) = signed_in("gone-b", &standin, "mirror_gone", |_| {});
    synced(&b);
    assert_eq!(playlist_named(&b_dir, "Road trip"), songs(&["Alpha"]));
    let b_device = newest_device(&standin, &sid);
    // Deleted on the first computer, for every device.
    let road = playlist_id(&a, "Road trip");
    let (status, _) = post(&a, &format!("/api/playlists/{road}/delete"), json!({}));
    assert_eq!(status, 200);
    synced(&a);
    // On the second, the library refuses the delete for one run (a full disk, a lock): the run stops.
    let db = rusqlite::Connection::open(b_dir.join("library.db")).unwrap();
    db.execute_batch("CREATE TRIGGER test_delete_fails BEFORE DELETE ON playlists BEGIN SELECT RAISE(ABORT, 'the disk is full'); END;")
        .unwrap();
    let v = sync(&b);
    assert_eq!(v["outcome"], "retry", "{v}");
    assert_eq!(playlist_named(&b_dir, "Road trip"), songs(&["Alpha"]));
    // Written again: the delete is done here, and the playlist never goes out again as a new one (before, it was left here
    // unmapped and the next run sent it to every device).
    db.execute_batch("DROP TRIGGER test_delete_fails;").unwrap();
    synced(&b);
    assert!(playlist_named(&b_dir, "Road trip").is_none());
    synced(&a);
    assert!(playlist_named(&a_dir, "Road trip").is_none(), "the deleted playlist came back");
    let (k, _) = space_key(&standin, "mirror_gone");
    let sent = posted_playlists(&standin, &sid, &k, &b_device, 0);
    assert!(sent.is_empty(), "{sent:?}");
}

#[test]
fn a_run_that_stops_after_a_page_of_the_log_never_undoes_a_like_made_here_afterwards() {
    let standin = Standin::new();
    let (a_dir, a, sid) = made("page-a", &standin, "mirror_page", |d| seeded(d, &["Alpha", "Beta"], &[], &[]));
    synced(&a);
    let (b_dir, b) = signed_in("page-b", &standin, "mirror_page", |_| {});
    synced(&b);
    assert_eq!(liked(&b_dir), titles(&["Alpha", "Beta"]));
    // The first computer unlikes Beta (one batch), then likes Gamma (the next).
    post(&a, "/api/tracks/like", json!({ "id": lib_track(&a, "Beta"), "liked": false }));
    synced(&a);
    let unlike_seq = standin.space(&sid).head;
    let gamma = lib(&a_dir)
        .adopt(&Song { title: "Gamma".into(), artist: "The Band".into(), duration_ms: Some(200_000), ..Song::default() })
        .unwrap();
    post(&a, "/api/tracks/like", json!({ "id": gamma, "liked": true }));
    synced(&a);
    // The second reads the log a batch a page: the unlike is applied, then the next page doesn't come (the service busy).
    standin.world().log_page = 1;
    standin.queue("GET", &format!("/spaces/{sid}/log/after/{unlike_seq}"), 503, "unavailable", json!({}));
    let v = sync(&b);
    assert_eq!(v["outcome"], "retry", "{v}");
    assert_eq!(liked(&b_dir), titles(&["Alpha"]));
    // The listener likes Beta again here: the next run keeps it and sends it (before, the unlike was read again over it).
    post(&b, "/api/tracks/like", json!({ "id": lib_track(&b, "Beta"), "liked": true }));
    synced(&b);
    assert_eq!(liked(&b_dir), titles(&["Alpha", "Beta", "Gamma"]));
    synced(&a);
    assert_eq!(liked(&a_dir), titles(&["Alpha", "Beta", "Gamma"]));
}

#[test]
fn an_allowance_to_send_many_unlikes_is_never_kept_where_a_restart_would_find_it() {
    let standin = Standin::new();
    let many: Vec<String> = (0..60).map(|i| format!("Song {i:02}")).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    let (a_dir, a, sid) = made("held-kept-a", &standin, "mirror_held_kept", |d| seeded(d, &many, &[], &[]));
    synced(&a);
    {
        let mut library = lib(&a_dir);
        for (id, _) in library.mirror_liked().unwrap() {
            library.set_liked(id, false, 2_000).unwrap();
        }
    }
    assert_eq!(synced(&a)["heldRemovals"], 60);
    // "Send them", and the push takes a while: were the core stopped now (closed, the computer off), the next start must not
    // find an allowance it would send 60 unlikes with, unasked.
    let log = format!("/spaces/{sid}/log");
    standin.world().slow.push(("POST".into(), log.clone(), 1_500));
    let running = {
        let a = a.clone();
        std::thread::spawn(move || post(&a, "/api/mirror/release", json!({ "send": true })))
    };
    std::thread::sleep(Duration::from_millis(700));
    let kept: Option<String> = rusqlite::Connection::open(a_dir.join("library.db"))
        .unwrap()
        .query_row("SELECT value FROM mirror_state WHERE key = 'allowRemovals'", [], |r| r.get(0))
        .ok();
    assert!(kept.as_deref().is_none_or(|v| v != "true"), "kept: {kept:?}");
    let (_, v) = running.join().unwrap();
    assert_eq!(v["outcome"], "done", "{v}");
    standin.world().slow.retain(|(_, p, _)| *p != log);
}

#[test]
fn a_playlist_a_run_mirrors_while_it_is_being_deleted_here_is_never_deleted_here_alone() {
    let standin = Standin::new();
    let (a_dir, a, _) = made("race-a", &standin, "mirror_race", |d| seeded(d, &[], &[("Road trip", &["Alpha"])], &[]));
    synced(&a);
    let b_dir = scratch("mirror", "race-b");
    let b = core_pausing_deletes(&b_dir, &standin, 2_000);
    let (status, view) = post(&b, "/api/account/signin", json!({ "name": "mirror_race", "password": PASSWORD }));
    assert_eq!(status, 200, "{view}");
    synced(&b);
    // A playlist made here, not mirrored yet: this computer's own, deleted from here alone.
    let fresh = lib(&b_dir).create_playlist("Fresh", 2_000).unwrap();
    let (_, removal) = get(&b, &format!("/api/mirror/removal/{fresh}"));
    assert_eq!(removal, json!({ "how": "allDevices", "send": false }));
    // Deleted; between the question and the delete, a run mirrors it to every device.
    let deleting = {
        let b = b.clone();
        std::thread::spawn(move || post(&b, &format!("/api/playlists/{fresh}/delete"), json!({})))
    };
    std::thread::sleep(Duration::from_millis(300));
    synced(&b);
    synced(&a);
    assert!(playlist_named(&a_dir, "Fresh").is_some(), "mirrored to the other computer");
    // Not deleted here alone (the other computer would keep its copy for good): still catching up, nothing removed.
    let (status, _) = deleting.join().unwrap();
    assert_eq!(status, 409);
    assert!(playlist_named(&b_dir, "Fresh").is_some());
    // Tried again: it goes from every device.
    let (status, _) = post(&b, &format!("/api/playlists/{fresh}/delete"), json!({}));
    assert_eq!(status, 200);
    synced(&b);
    synced(&a);
    assert!(playlist_named(&b_dir, "Fresh").is_none());
    assert!(playlist_named(&a_dir, "Fresh").is_none(), "the other computer kept its copy");
}

#[cfg(windows)]
#[test]
fn a_kept_link_locked_as_the_core_starts_never_costs_the_mirror_its_state() {
    use std::os::windows::fs::OpenOptionsExt as _;
    let standin = Standin::new();
    let (a_dir, a, _) = made("locked-a", &standin, "mirror_locked", |d| seeded(d, &["Alpha"], &[("Road trip", &["Alpha"])], &[]));
    synced(&a);
    // The same computer started again (its folder as it is), while another program holds what it keeps of the link with no
    // sharing (a backup, an indexer): read as "couldn't be read", not "not linked".
    let c_dir = scratch("mirror", "locked-c");
    {
        let conn = rusqlite::Connection::open(a_dir.join("library.db")).unwrap();
        conn.execute("VACUUM INTO ?1", [c_dir.join("library.db").to_string_lossy()]).unwrap();
    }
    std::fs::copy(a_dir.join("stash-sync.dat"), c_dir.join("stash-sync.dat")).unwrap();
    let mapped = lib(&c_dir).mirror_ids().unwrap();
    assert_eq!(mapped.len(), 1);
    let lock = std::fs::OpenOptions::new().read(true).share_mode(0).open(c_dir.join("stash-sync.dat")).unwrap();
    let c = core(&c_dir, &standin);
    drop(lock);
    // The mirror's thread looks at the link as it starts, and a run is asked for: neither forgets the mirror's state (it is
    // the link's, unknown until the next start), so no playlist loses its mirror id.
    std::thread::sleep(Duration::from_millis(1_500));
    let (status, v) = post(&c, "/api/mirror/sync", json!({}));
    assert_eq!(status, 200, "{v}");
    let l = lib(&c_dir);
    assert!(l.mirror_space().unwrap().is_some(), "the mirror's state was forgotten");
    assert_eq!(l.mirror_ids().unwrap(), mapped);
    // A mirrored playlist isn't deleted from here alone meanwhile: still catching up.
    let road = playlist_id(&c, "Road trip");
    let (status, _) = post(&c, &format!("/api/playlists/{road}/delete"), json!({}));
    assert_eq!(status, 409);
}

#[test]
fn a_snapshot_another_device_took_over_is_never_taken_for_one_that_landed() {
    let standin = Standin::new();
    let (a_dir, a, sid) = made("snap-over-a", &standin, "mirror_snap_over", |d| seeded(d, &["Kept"], &[], &[]));
    synced(&a);
    let (_, b) = signed_in("snap-over-b", &standin, "mirror_snap_over", |_| {});
    synced(&b);
    let epoch = standin.space(&sid).epoch;
    let (status, _) = post(&b, "/api/account/signout", json!({}));
    assert_eq!(status, 200);
    // The first computer rotates and uploads the snapshot under the new key; another device takes the staging over as its part
    // goes (`200 {complete: false}`): it never lands, and the log under the old key is still there.
    standin.queue("PUT", &format!("/spaces/{sid}/snapshot/*"), 200, "", json!({ "complete": false }));
    let v = sync(&a);
    assert_ne!(v["outcome"], "done", "{v}");
    let sp = standin.space(&sid);
    assert_eq!((sp.epoch, sp.compact_due), (epoch + 1, true));
    assert!(kept_epochs(&a_dir).contains(&epoch), "the old key went with its log still there");
    // The next run uploads again; once it landed, the old key goes.
    synced(&a);
    assert!(!standin.space(&sid).compact_due);
    assert_eq!(kept_epochs(&a_dir), vec![epoch + 1]);
}

#[test]
fn a_batch_in_a_newer_format_keeps_what_its_page_applied_before_it() {
    let standin = Standin::new();
    let (a_dir, a, sid) = made("newer-page-a", &standin, "mirror_newer_page", |d| seeded(d, &["Alpha", "Beta"], &[], &[]));
    synced(&a);
    let (b_dir, b) = signed_in("newer-page-b", &standin, "mirror_newer_page", |_| {});
    synced(&b);
    // The first computer unlikes Beta; right after it in the log, a device with a newer Stash writes a batch this one can't read.
    post(&a, "/api/tracks/like", json!({ "id": lib_track(&a, "Beta"), "liked": false }));
    synced(&a);
    {
        let (k, epoch) = space_key(&standin, "mirror_newer_page");
        let mut doc = ops_doc("d_anotherdevice01", &[]);
        doc["v"] = json!(99);
        let env = seal(&data_key(&k, &sid), &sid, epoch, place::LOG, &doc).unwrap();
        let mut w = standin.world();
        let now = w.time;
        let sp = w.spaces.get_mut(&sid).unwrap();
        sp.head += 1;
        let seq = sp.head;
        sp.log.push(LogRow { seq, device: "d_anotherdevice01".into(), epoch, server_at: now, env: serde_json::to_value(env).unwrap() });
    }
    // The second reads both in one page: the unlike is applied, then the newer batch stops the run ("update Stash").
    let v = sync(&b);
    assert_eq!(v["outcome"], "failed", "{v}");
    assert_eq!(liked(&b_dir), titles(&["Alpha"]));
    // The listener likes Beta again: the run (stopped at the same batch) never reads the unlike over it again.
    post(&b, "/api/tracks/like", json!({ "id": lib_track(&b, "Beta"), "liked": true }));
    let v = sync(&b);
    assert_eq!(v["outcome"], "failed", "{v}");
    assert_eq!(liked(&b_dir), titles(&["Alpha", "Beta"]));
    let _ = a_dir;
}

#[test]
fn a_deletion_that_stopped_half_way_is_finished_by_the_next_run_never_mirrored_on() {
    let standin = Standin::new();
    let (dir, a, sid) = made("half-delete-run", &standin, "mirror_half_delete", |d| seeded(d, &["Alpha"], &[], &[]));
    synced(&a);
    standin.world().accounts.half_delete = true;
    let (status, _) = post(&a, "/api/account/delete", json!({ "password": PASSWORD }));
    assert_eq!(status, 400);
    // The space still answers this computer as a member: the run reads it, then an account route says the account is gone.
    sync(&a);
    let (_, link) = get(&a, "/api/link");
    assert_eq!((link["linked"].clone(), link["noticeKind"].clone()), (json!(false), json!("deleted")), "{link}");
    assert!(standin.world().spaces.get(&sid).is_none_or(|sp| sp.devices.iter().all(|d| d.kind != "desktop")), "still in the space");
    let _ = dir;
}

// ------------------------------------------------------------------------------------------------ playlist covers (sync-v1 §12)

/// A picture the mirror carries: the cover vectors' 3x2 JPEG with `n` bytes after its frame header (nothing after it is looked
/// at), so each `n` is another picture (another hash) that passes the same check.
fn jpeg(n: u8) -> Vec<u8> {
    let v: Value = serde_json::from_str(include_str!("../../stash-core/tests/fixtures/cover-vectors.json")).unwrap();
    let mut bytes = stash_core::link::crypto::unb64(v["seal"]["jpeg"].as_str().unwrap()).unwrap();
    bytes.extend(std::iter::repeat_n(n, n as usize));
    bytes
}

/// Gives playlist `id` this cover through the window's route (or takes it away with None): the status.
fn put_cover(base: &str, id: i64, picture: Option<&[u8]>) -> u16 {
    use base64::Engine as _;
    let jpeg = picture.map(|b| base64::engine::general_purpose::STANDARD.encode(b));
    post(base, &format!("/api/playlists/{id}/cover"), json!({ "jpeg": jpeg })).0
}

/// The cover of the playlist called `name` in the library under `dir`.
fn cover_of(dir: &Path, name: &str) -> Option<Vec<u8>> {
    let library = lib(dir);
    let id = library.playlists().unwrap().into_iter().find(|p| p.name == name)?.id;
    library.playlist_cover(id).unwrap().map(|c| c.jpeg)
}

/// Seeds the playlist `name` of `songs` and gives it a cover held here before any account.
fn seeded_with_cover(dir: &Path, name: &str, songs: &[&str], picture: &[u8]) {
    seeded(dir, &[], &[(name, songs)], &[]);
    let mut library = lib(dir);
    let id = library.playlists().unwrap().into_iter().find(|p| p.name == name).unwrap().id;
    library.set_playlist_cover(id, picture).unwrap();
}

fn cover_puts(standin: &Standin, sid: &str) -> usize {
    standin.calls("PUT", &format!("/spaces/{sid}/covers/*")).len()
}

#[test]
fn a_cover_goes_from_one_computer_to_the_other_and_a_new_one_and_a_removal_follow() {
    let standin = Standin::new();
    let (a_dir, a, sid) = made("cov-a", &standin, "mirror_cov", |d| seeded(d, &[], &[("Road trip", &["Alpha", "Gamma"])], &[]));
    let road_a = playlist_id(&a, "Road trip");
    assert_eq!(put_cover(&a, road_a, Some(&jpeg(1))), 200);
    synced(&a);
    let (b_dir, b) = signed_in("cov-b", &standin, "mirror_cov", |_| {});
    synced(&b);
    // Sealed on the service (which can't open it), and on the second computer as it was picked.
    assert_eq!(standin.space(&sid).covers.len(), 1);
    assert_eq!(cover_of(&b_dir, "Road trip"), Some(jpeg(1)));
    let (_, rows) = get(&b, "/api/playlists");
    assert!(rows["rows"][0]["cover"].is_string(), "the row says it has a cover: {rows}");

    // Another picture from the second computer replaces it everywhere; the first one is deleted from the service.
    let road_b = playlist_id(&b, "Road trip");
    assert_eq!(put_cover(&b, road_b, Some(&jpeg(2))), 200);
    synced(&b);
    assert_eq!(standin.space(&sid).covers.len(), 1, "the replaced picture is deleted from the service");
    synced(&a);
    assert_eq!(cover_of(&a_dir, "Road trip"), Some(jpeg(2)));
    // Taking one in is not an edit of the playlist: nothing about its songs or name went.
    let (k, _) = space_key(&standin, "mirror_cov");
    let covers = log_ops(&standin, &sid, &k).iter().filter(|(_, o)| matches!(o, MirrorOp::Cover(_))).count();
    assert_eq!(covers, 2, "one op for each picture, none for taking them in");
    synced(&a);
    synced(&b);
    assert_eq!(log_ops(&standin, &sid, &k).iter().filter(|(_, o)| matches!(o, MirrorOp::Cover(_))).count(), 2, "runs with nothing new send nothing");

    // Removed on the first: gone from the second, and from the service.
    assert_eq!(put_cover(&a, road_a, None), 200);
    synced(&a);
    synced(&b);
    assert_eq!(cover_of(&b_dir, "Road trip"), None);
    assert_eq!(standin.space(&sid).covers.len(), 0);
}

#[test]
fn a_cover_here_goes_up_only_when_the_account_has_none_for_that_playlist() {
    let standin = Standin::new();
    // The account has a cover for "Road trip" (the first computer's) and none for "Night drive".
    let (a_dir, a, sid) = made("only-a", &standin, "mirror_only", |d| {
        seeded(d, &[], &[("Road trip", &["Alpha", "Gamma"]), ("Night drive", &["Delta"])], &[]);
        let mut library = lib(d);
        let id = library.playlists().unwrap().into_iter().find(|p| p.name == "Road trip").unwrap().id;
        library.set_playlist_cover(id, &jpeg(1)).unwrap();
    });
    synced(&a);
    assert_eq!(cover_puts(&standin, &sid), 1);
    // The second computer holds its own covers for both, before it ever signed in.
    let (b_dir, b) = signed_in("only-b", &standin, "mirror_only", |d| {
        seeded_with_cover(d, "Road trip", &["Alpha", "Gamma"], &jpeg(3));
        let mut library = lib(d);
        let pl = library.create_playlist("Night drive", 1_000).unwrap();
        let delta = library.adopt(&Song { title: "Delta".into(), artist: "The Band".into(), duration_ms: Some(200_000), ..Song::default() }).unwrap();
        library.add_to_playlist(pl, &[delta], 1_000).unwrap();
        library.set_playlist_cover(pl, &jpeg(4)).unwrap();
    });
    synced(&b);
    // The account's cover wins where it has one, and the one here is not sent; where it has none, this one goes up.
    assert_eq!(cover_of(&b_dir, "Road trip"), Some(jpeg(1)));
    assert_eq!(cover_puts(&standin, &sid), 2, "only the cover of the playlist the account had none for was uploaded");
    assert_eq!(standin.space(&sid).covers.len(), 2);
    synced(&a);
    assert_eq!(cover_of(&a_dir, "Night drive"), Some(jpeg(4)));
    assert_eq!(cover_of(&a_dir, "Road trip"), Some(jpeg(1)));
}

#[test]
fn a_failing_cover_route_never_stops_the_rest_of_a_run_and_a_refused_picture_waits() {
    let standin = Standin::new();
    let (_a_dir, a, sid) = made("fail-a", &standin, "mirror_fail", |d| seeded(d, &["Alpha", "Beta"], &[("Road trip", &["Alpha"])], &[]));
    let road = playlist_id(&a, "Road trip");
    // The service fails the upload (a 5xx): the run is done, the likes and the playlist went, the cover waits for the next run.
    // It fails from before the picture is there, and as often as it is asked: a run of its own may follow the change at once.
    for _ in 0..50 {
        standin.queue("PUT", &format!("/spaces/{sid}/covers/*"), 503, "unavailable", json!({}));
    }
    assert_eq!(put_cover(&a, road, Some(&jpeg(1))), 200);
    synced(&a);
    let (k, _) = space_key(&standin, "mirror_fail");
    assert_eq!(like_ops(&log_ops(&standin, &sid, &k)), (2, 0));
    assert_eq!(standin.space(&sid).covers.len(), 0);
    standin.world().queued.clear();
    synced(&a);
    assert_eq!(standin.space(&sid).covers.len(), 1, "sent by the next run");

    // A service that has no cover routes (404): nothing goes, the run is done, and the picture is not offered again an hour long.
    let before = cover_puts(&standin, &sid);
    standin.queue("PUT", &format!("/spaces/{sid}/covers/*"), 404, "not_found", json!({}));
    assert_eq!(put_cover(&a, road, Some(&jpeg(2))), 200);
    synced(&a);
    assert_eq!(cover_puts(&standin, &sid), before + 1);
    synced(&a);
    synced(&a);
    assert_eq!(cover_puts(&standin, &sid), before + 1, "a refused picture waits: no second try");
    assert_eq!(standin.space(&sid).covers.len(), 1, "still the first picture");
}

#[test]
fn only_an_explicit_null_takes_a_cover_away_and_anything_malformed_is_refused() {
    let standin = Standin::new();
    let (a_dir, a, _sid) = made("nullcov", &standin, "mirror_nullcov", |d| seeded(d, &[], &[("Road trip", &["Alpha"])], &[]));
    let road = playlist_id(&a, "Road trip");
    assert_eq!(put_cover(&a, road, Some(&jpeg(1))), 200);
    for body in [json!({}), json!({ "jpeg": 5 }), json!({ "jpeg": true }), json!({ "jpeg": ["x"] })] {
        assert_eq!(post(&a, &format!("/api/playlists/{road}/cover"), body.clone()).0, 400, "{body}");
        assert_eq!(cover_of(&a_dir, "Road trip"), Some(jpeg(1)), "{body} left the cover alone");
    }
    assert_eq!(put_cover(&a, road, None), 200);
    assert_eq!(cover_of(&a_dir, "Road trip"), None);
}

// ------------------------------------------------------------------------------------------------ the first run with covers

/// A song liked on this computer and a run: with the service's log full, that push compacts first (the snapshot lands, then
/// the batch).
fn like_and_sync(base: &str, dir: &Path, title: &str) {
    let id = lib(dir).adopt(&Song { title: title.into(), artist: "The Band".into(), ..Song::default() }).unwrap();
    post(base, "/api/tracks/like", json!({ "id": id, "liked": true }));
    synced(base);
}

fn cover_ops_in_log(standin: &Standin, sid: &str, k: &[u8]) -> usize {
    log_ops(standin, sid, k).iter().filter(|(_, o)| matches!(o, MirrorOp::Cover(_))).count()
}

#[test]
fn a_record_saved_before_covers_catches_up_through_a_log_compacted_meanwhile() {
    let standin = Standin::new();
    let (_a_dir, a, sid) = made("catch-a", &standin, "mirror_catch", |d| seeded(d, &["S0"], &[("Road trip", &["Alpha", "Gamma"])], &[]));
    let road_a = playlist_id(&a, "Road trip");
    assert_eq!(put_cover(&a, road_a, Some(&jpeg(1))), 200);
    synced(&a);
    let (b_dir, b) = signed_in("catch-b", &standin, "mirror_catch", |_| {});
    synced(&b);
    assert_eq!(cover_of(&b_dir, "Road trip"), Some(jpeg(1)));
    assert_eq!(cover_puts(&standin, &sid), 1);

    // The second computer's record as a build before covers saved it: no covers in it, and no cover here yet (it never read them).
    {
        let mut library = lib(&b_dir);
        let road_b = library.playlists().unwrap().into_iter().find(|p| p.name == "Road trip").unwrap().id;
        library.remove_playlist_cover(road_b).unwrap();
        let conn = rusqlite::Connection::open(b_dir.join("library.db")).unwrap();
        assert_eq!(conn.execute("DELETE FROM mirror_state WHERE key = 'covers'", []).unwrap(), 1);
    }
    // The log is full: the first computer's next push compacts it, so the entry holding the cover is gone from the log.
    let head = standin.space(&sid).head;
    standin.world().log_limit = head;
    like_and_sync(&a, &_a_dir, "S1");
    assert!(standin.space(&sid).snapshot.is_some());

    let (k, _) = space_key(&standin, "mirror_catch");
    let sent = cover_ops_in_log(&standin, &sid, &k);
    synced(&b);
    // Found through the snapshot: the cover is here, and the second computer said nothing about covers.
    assert_eq!(cover_of(&b_dir, "Road trip"), Some(jpeg(1)));
    assert_eq!(cover_puts(&standin, &sid), 1, "nothing uploaded");
    assert_eq!(cover_ops_in_log(&standin, &sid, &k), sent, "nothing said");
    assert_eq!(standin.space(&sid).covers.len(), 1, "and the cover wasn't taken for dead");
}

#[test]
fn a_snapshot_without_covers_sends_no_cover_that_run_and_the_records_are_said_again_later() {
    let standin = Standin::new();
    let (a_dir, a, sid) = made("bare-a", &standin, "mirror_bare", |d| seeded(d, &["S0"], &[("Road trip", &["Alpha", "Gamma"])], &[]));
    let road_a = playlist_id(&a, "Road trip");
    assert_eq!(put_cover(&a, road_a, Some(&jpeg(1))), 200);
    synced(&a);
    let (b_dir, b) = signed_in("bare-b", &standin, "mirror_bare", |_| {});
    synced(&b);
    assert_eq!(cover_of(&b_dir, "Road trip"), Some(jpeg(1)));
    let (c_dir, c) = signed_in("bare-c", &standin, "mirror_bare", |_| {});
    synced(&c);
    assert_eq!(cover_of(&c_dir, "Road trip"), Some(jpeg(1)));

    // The second computer compacts; then a phone's own snapshot replaces it: the same state, no `covers` (phones still write
    // those), and the log up to it gone with the cover's entry.
    like_and_sync(&b, &b_dir, "S1");
    standin.world().log_limit = 1;
    like_and_sync(&b, &b_dir, "S1b");
    let (k, _) = space_key(&standin, "mirror_bare");
    {
        use stash_core::link::crypto::{open_parts, seal_parts};
        let key = data_key(&k, &sid);
        let mut w = standin.world();
        let snap = w.spaces.get_mut(&sid).unwrap().snapshot.as_mut().expect("a snapshot");
        let (upto, count) = (snap.upto_seq, snap.count);
        let envs: Vec<Envelope> = (0..count).map(|i| serde_json::from_value(snap.parts[&i].clone()).unwrap()).collect();
        let epoch = envs[0].e;
        let mut doc = open_parts(&key, &sid, |i, n| place::snapshot(upto, i, n), &envs).unwrap();
        assert!(doc.as_object_mut().unwrap().remove("covers").is_some(), "the computer's own snapshot carries them");
        let sealed = seal_parts(&key, &sid, epoch, |i, n| place::snapshot(upto, i, n), &doc, 200_000).unwrap();
        snap.count = sealed.len();
        snap.parts = sealed.into_iter().enumerate().map(|(i, e)| (i, serde_json::to_value(e).unwrap())).collect();
    }

    // The third computer, signed in and caught up before, changes its picture; it is behind the snapshot, which says nothing of
    // covers: so no cover goes from it that run.
    let road_c = playlist_id(&c, "Road trip");
    assert_eq!(put_cover(&c, road_c, Some(&jpeg(9))), 200);
    let (puts, ops) = (cover_puts(&standin, &sid), cover_ops_in_log(&standin, &sid, &k));
    synced(&c);
    assert_eq!(cover_puts(&standin, &sid), puts, "no upload that run");
    // What it says is the echo of the record it holds (the account's picture, which the snapshot lacks), never its own change.
    assert!(cover_ops_in_log(&standin, &sid, &k) > ops, "the record was said again");
    assert_eq!(standin.space(&sid).covers.len(), 1);

    // The first computer's run: nothing uploaded.
    like_and_sync(&a, &a_dir, "S2");
    assert_eq!(cover_puts(&standin, &sid), puts, "said again, not uploaded again");
    // The third computer's next run: the change made here goes now, and the first computer takes it.
    synced(&c);
    assert_eq!(cover_puts(&standin, &sid), puts + 1);
    synced(&a);
    assert_eq!(cover_of(&a_dir, "Road trip"), Some(jpeg(9)));
    assert_eq!(standin.space(&sid).covers.len(), 1);
}
