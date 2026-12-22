//! The sync-v1 merge and mirror vectors (`fixtures/sync-merge-vectors.json`, `fixtures/sync-mirror-vectors.json`, the web
//! player's files, pinned in `sync_vectors.rs`): this computer merges likes, plays and playlists, hashes versions, counts a
//! first merge and reads and writes the mirror's documents exactly as the web player and the phone do. Every case is run; the
//! counts are asserted so a case can't drop out unnoticed.

use serde_json::{Map, Value, json};
use stash_core::identity::SongWords;
use stash_core::link::mirror::clock::Hlc;
use stash_core::link::mirror::first::{AdoptHere, AdoptThere, Wait, adopt_playlists, combined_name, first_merge_counts, likes_join_wait};
use stash_core::link::mirror::merge::{
    Follow, LikeRec, Liked, Origins, PlAction, PlMergeInput, PlRemote, PlVersion, PlayOp, PlayRec, PlaysBase, PlaysState,
    apply_likes, apply_plays, diff_likes, diff_plays, fill_likes, local_version_at, merge_playlist, play_id, playlist_hash,
    playlist_hash_input, queue_id, queue_id_input,
};
use stash_core::link::mirror::song::song_out;
use stash_core::link::mirror::view::{SpaceView, ViewLike, apply_batch, since_filter, view_from_state};
use stash_core::link::mirror::wire::{
    Dir, KindConfig, MirrorConfig, WireError, config_doc, hlc_json, ops_doc, read_config, read_ops, read_state, state_doc,
};

fn merge_vectors() -> Value {
    serde_json::from_str(include_str!("fixtures/sync-merge-vectors.json")).unwrap()
}
fn mirror_vectors() -> Value {
    serde_json::from_str(include_str!("fixtures/sync-mirror-vectors.json")).unwrap()
}

fn hlc(v: &Value) -> Hlc {
    serde_json::from_value(v.clone()).unwrap()
}
fn opt_hlc(v: &Value) -> Option<Hlc> {
    (!v.is_null()).then(|| hlc(v))
}
fn arr(v: &Value) -> &Vec<Value> {
    v.as_array().unwrap_or_else(|| panic!("not a list: {v}"))
}
fn name(c: &Value) -> String {
    c["name"].as_str().unwrap_or("?").to_string()
}

/// The merge file's songs by name; a result's song is named back by value.
struct Songs(Vec<(String, SongWords)>);

impl Songs {
    fn new(v: &Value) -> Songs {
        Songs(
            v["songs"]
                .as_object()
                .unwrap()
                .iter()
                .map(|(k, s)| {
                    let w = SongWords {
                        title: s["title"].as_str().unwrap().into(),
                        artist: s["artist"].as_str().unwrap().into(),
                        isrc: s["isrc"].as_str().map(str::to_string),
                        key: None,
                    };
                    (k.clone(), w)
                })
                .collect(),
        )
    }
    fn get(&self, n: &Value) -> SongWords {
        let n = n.as_str().unwrap();
        self.0.iter().find(|(k, _)| k == n).unwrap_or_else(|| panic!("no song {n}")).1.clone()
    }
    fn name(&self, s: &SongWords) -> Value {
        json!(self.0.iter().find(|(_, x)| x == s).map(|(k, _)| k.clone()).unwrap_or_else(|| format!("?{s:?}")))
    }
    fn list(&self, v: &Value) -> Option<Vec<SongWords>> {
        (!v.is_null()).then(|| arr(v).iter().map(|n| self.get(n)).collect())
    }
}

/// A case's `likedOn`, read as the wire reads it (sync-v1 §7.1 rule 2); the cases write it only on a like that is on.
fn origins_in(v: &Value) -> Option<Origins> {
    Origins::read((!v.is_null()).then_some(v))
}
fn like_in(s: &Songs, r: &Value) -> LikeRec<SongWords> {
    let on = r["on"].as_bool().unwrap();
    LikeRec::new(s.get(&r["s"]), on, hlc(&r["at"]), origins_in(&r["likedOn"]))
}
fn like_out(s: &Songs, r: &LikeRec<SongWords>) -> Value {
    let mut o = json!({ "s": s.name(&r.s), "on": r.on, "at": hlc_json(&r.at) });
    if r.on && let Some(liked_on) = r.liked_on {
        o["likedOn"] = liked_on.json();
    }
    o
}

#[test]
fn likes_apply_and_diff() {
    let v = merge_vectors();
    let s = Songs::new(&v);
    let cases = arr(&v["likes"]["apply"]);
    assert_eq!(cases.len(), 25);
    for c in cases {
        let state: Vec<_> = arr(&c["state"]).iter().map(|r| like_in(&s, r)).collect();
        let ops: Vec<_> = arr(&c["ops"]).iter().map(|r| like_in(&s, r)).collect();
        let got: Vec<Value> = apply_likes(&state, &ops).iter().map(|r| like_out(&s, r)).collect();
        assert_eq!(Value::Array(got), c["expect"], "{}", name(c));
    }
    let cases = arr(&v["likes"]["diff"]);
    assert_eq!(cases.len(), 30);
    let mut owned = 0;
    for c in cases {
        let base: Vec<_> = arr(&c["base"]).iter().map(|r| like_in(&s, r)).collect();
        let liked: Vec<_> = arr(&c["liked"])
            .iter()
            .map(|l| Liked {
                s: s.get(&l["s"]),
                external: l["external"].as_bool().unwrap_or(false),
                liked_on: origins_in(&l["likedOn"]),
            })
            .collect();
        // `owns`: the origins the writer decides (the phone's); absent, none (this computer's way).
        let owns = c.get("owns").map(|o| {
            owned += 1;
            Origins::of_names(arr(o).iter().map(|n| n.as_str().unwrap()))
        });
        let got: Vec<Value> = diff_likes(&base, &liked, &hlc(&c["at"]), owns).iter().map(|r| like_out(&s, r)).collect();
        assert_eq!(Value::Array(got), c["expect"], "{}", name(c));
    }
    assert_eq!(owned, 11, "the cases with owns");
}

#[test]
fn likes_fill() {
    let v = merge_vectors();
    let s = Songs::new(&v);
    let cases = arr(&v["likes"]["fill"]);
    assert_eq!(cases.len(), 7);
    for c in cases {
        let state: Vec<_> = arr(&c["state"]).iter().map(|r| like_in(&s, r)).collect();
        let reads: Vec<_> = arr(&c["reads"]).iter().map(|r| like_in(&s, r)).collect();
        let (recs, filled) = fill_likes(&state, &reads);
        let got: Vec<Value> = recs.iter().map(|r| like_out(&s, r)).collect();
        assert_eq!(Value::Array(got), c["expect"], "{}", name(c));
        // What was filled is what changed.
        let changed: Vec<usize> = (0..state.len()).filter(|i| state[*i] != recs[*i]).collect();
        let mut sorted = filled.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, changed, "{}", name(c));
    }
}

fn play_in(s: &Songs, p: &Value) -> PlayRec<SongWords> {
    PlayRec { s: s.get(&p["s"]), played_at: p["playedAt"].as_i64().unwrap(), origin: p["origin"].as_str().map(str::to_string) }
}
fn play_out(s: &Songs, p: &PlayRec<SongWords>) -> Value {
    let mut o = json!({ "s": s.name(&p.s), "playedAt": p.played_at });
    if let Some(origin) = &p.origin {
        o["origin"] = json!(origin);
    }
    o
}
fn plays_in(s: &Songs, v: &Value) -> PlaysState<SongWords> {
    PlaysState { plays: arr(&v["plays"]).iter().map(|p| play_in(s, p)).collect(), cleared_before: v["clearedBefore"].as_i64().unwrap() }
}
fn play_op_in(s: &Songs, o: &Value) -> PlayOp<SongWords> {
    match o["t"].as_str().unwrap() {
        "play" => PlayOp::Play { s: s.get(&o["s"]), played_at: o["playedAt"].as_i64().unwrap() },
        _ => PlayOp::Clear { before: o["before"].as_i64().unwrap(), at: hlc(&o["at"]), all: o["all"] == json!(true) },
    }
}
fn play_op_out(s: &Songs, o: &PlayOp<SongWords>) -> Value {
    match o {
        PlayOp::Play { s: song, played_at } => json!({ "t": "play", "s": s.name(song), "playedAt": played_at }),
        PlayOp::Clear { before, at, all } => {
            let mut r = json!({ "t": "clearPlays", "before": before, "at": hlc_json(at) });
            if *all {
                r["all"] = json!(true);
            }
            r
        }
    }
}

#[test]
fn plays_ids_apply_and_diff() {
    let v = merge_vectors();
    let s = Songs::new(&v);
    let ids = arr(&v["plays"]["ids"]);
    assert_eq!(ids.len(), 3);
    for c in ids {
        assert_eq!(play_id(&s.get(&c["s"]), c["playedAt"].as_i64().unwrap()), c["id"].as_str().unwrap());
    }
    let cases = arr(&v["plays"]["apply"]);
    assert_eq!(cases.len(), 10);
    for c in cases {
        let ops: Vec<_> = arr(&c["ops"]).iter().map(|o| play_op_in(&s, o)).collect();
        let r = apply_plays(&plays_in(&s, &c["state"]), &ops, c["origin"].as_str().unwrap());
        let got = json!({ "plays": r.plays.iter().map(|p| play_out(&s, p)).collect::<Vec<_>>(), "clearedBefore": r.cleared_before });
        assert_eq!(got, c["expect"], "{}", name(c));
    }
    let cases = arr(&v["plays"]["diff"]);
    assert_eq!(cases.len(), 6);
    for c in cases {
        let base = PlaysBase {
            ids: arr(&c["base"]["ids"]).iter().map(|i| i.as_str().unwrap().to_string()).collect(),
            cleared_before: c["base"]["clearedBefore"].as_i64().unwrap(),
        };
        let ops = diff_plays(&base, &plays_in(&s, &c["local"]), &hlc(&c["at"]), c["clearAll"] == json!(true));
        let got: Vec<Value> = ops.iter().map(|o| play_op_out(&s, o)).collect();
        assert_eq!(Value::Array(got), c["expect"], "{}", name(c));
    }
}

fn follow_in(v: &Value) -> Option<Follow> {
    (!v.is_null()).then(|| Follow { id: v["id"].as_str().unwrap().into(), version: v["version"].as_i64().unwrap() })
}
fn ver_in(s: &Songs, v: &Value) -> Option<PlVersion<SongWords>> {
    (!v.is_null()).then(|| PlVersion {
        name: v["name"].as_str().unwrap().into(),
        items: s.list(&v["items"]),
        follow: follow_in(&v["follow"]),
        ro: v["ro"] == json!(true),
        at: hlc(&v["at"]),
    })
}
fn ver_out(s: &Songs, v: &Option<PlVersion<SongWords>>) -> Value {
    let Some(v) = v else { return Value::Null };
    let mut o = Map::new();
    o.insert("name".into(), json!(v.name));
    o.insert("items".into(), v.items.as_ref().map_or(Value::Null, |i| Value::Array(i.iter().map(|x| s.name(x)).collect())));
    o.insert("at".into(), hlc_json(&v.at));
    if let Some(f) = &v.follow {
        o.insert("follow".into(), json!({ "id": f.id, "version": f.version }));
    }
    if v.ro {
        o.insert("ro".into(), json!(true));
    }
    Value::Object(o)
}
/// A version as the vectors write it, without the fields that aren't the version's (`hash`, `parent`, `fromPhone`).
fn plain(v: &Value) -> Value {
    let mut v = v.clone();
    if let Some(o) = v.as_object_mut() {
        for k in ["hash", "parent", "fromPhone"] {
            o.remove(k);
        }
    }
    v
}

#[test]
fn playlists_merge_three_ways() {
    let v = merge_vectors();
    let s = Songs::new(&v);
    let cases = arr(&v["playlists"]["merge"]);
    assert_eq!(cases.len(), 45);
    let mut with_step_4 = 0;
    for c in cases {
        let base = ver_in(&s, &c["base"]);
        let ancestor = ver_in(&s, &c["ancestor"]);
        let local = ver_in(&s, &c["local"]);
        let local_hash = c["local"]["hash"].as_str().unwrap_or_default().to_string();
        let remote = ver_in(&s, &c["remote"]).unwrap();
        let base_hash = c["baseHash"].as_str();
        with_step_4 += usize::from(base_hash.is_some());
        let r = merge_playlist(&PlMergeInput {
            phone: c["phone"].as_bool().unwrap(),
            base: base.as_ref(),
            base_hash,
            ancestor: ancestor.as_ref(),
            local: local.as_ref().map(|l| (l, local_hash.as_str())),
            remote: PlRemote {
                v: &remote,
                parent: c["remote"]["parent"].as_str(),
                from_phone: c["remote"]["fromPhone"].as_bool().unwrap(),
            },
        });
        let action = match r.action {
            PlAction::Take => "take",
            PlAction::Keep => "keep",
            PlAction::Merge => "merge",
        };
        assert_eq!(action, c["expect"]["action"].as_str().unwrap(), "{}", name(c));
        assert_eq!(ver_out(&s, &r.local), c["expect"]["local"], "{} (local)", name(c));
        let want_base = if c["expect"]["base"] == json!("remote") { plain(&c["remote"]) } else { plain(&c["base"]) };
        assert_eq!(ver_out(&s, &r.base), want_base, "{} (base)", name(c));
    }
    assert!(with_step_4 > 0, "the step-4 cases ran");
    let cases = arr(&v["playlists"]["localAt"]);
    assert_eq!(cases.len(), 4);
    for c in cases {
        let got = local_version_at(
            opt_hlc(&c["baseAt"]).as_ref(),
            opt_hlc(&c["editedAt"]).as_ref(),
            opt_hlc(&c["last"]).as_ref(),
            c["wall"].as_i64().unwrap(),
            c["device"].as_str().unwrap(),
        );
        assert_eq!(hlc_json(&got), c["expect"], "{}", name(c));
    }
}

#[test]
fn hashes_and_queue_ids_byte_for_byte() {
    let v = merge_vectors();
    let s = Songs::new(&v);
    let cases = arr(&v["playlists"]["hash"]);
    assert_eq!(cases.len(), 7);
    for c in cases {
        let items = s.list(&c["items"]);
        let follow = follow_in(&c["follow"]);
        let n = c["name"].as_str().unwrap();
        assert_eq!(playlist_hash_input(n, items.as_deref(), follow.as_ref()), c["input"].as_str().unwrap(), "{n}");
        assert_eq!(playlist_hash(n, items.as_deref(), follow.as_ref()), c["hash"].as_str().unwrap(), "{n}");
    }
    let cases = arr(&v["playlists"]["queueId"]);
    assert_eq!(cases.len(), 3);
    for c in cases {
        let items = s.list(&c["items"]).unwrap();
        let original: Option<Vec<i64>> = c["original"].as_array().map(|o| o.iter().map(|x| x.as_i64().unwrap()).collect());
        let offset = c["offset"].as_i64().unwrap();
        assert_eq!(queue_id_input(&items, offset, original.as_deref()), c["input"].as_str().unwrap());
        assert_eq!(queue_id(&items, offset, original.as_deref()), c["id"].as_str().unwrap());
    }
}

#[test]
fn first_merge_counts_and_names() {
    let v = merge_vectors();
    let s = Songs::new(&v);
    let cases = arr(&v["firstMerge"]["counts"]);
    assert_eq!(cases.len(), 4);
    for c in cases {
        let r = first_merge_counts(&s.list(&c["a"]).unwrap(), &s.list(&c["b"]).unwrap());
        let got = json!({ "a": r.a, "b": r.b, "both": r.both, "combined": r.combined, "onlyA": r.only_a, "onlyB": r.only_b });
        assert_eq!(got, c["expect"]);
    }
    let cases = arr(&v["firstMerge"]["names"]);
    assert_eq!(cases.len(), 6);
    for c in cases {
        let taken: Vec<String> = arr(&c["taken"]).iter().map(|t| t.as_str().unwrap().to_string()).collect();
        assert_eq!(combined_name(c["name"].as_str().unwrap(), &taken, "web"), c["expect"].as_str().unwrap(), "{}", name(c));
    }
    // This computer's own word, by the same rule.
    assert_eq!(combined_name("Night drive", &["night drive".into()], "computer"), "Night drive (computer)");
    let taken = ["Night drive".to_string(), "Night drive (computer)".to_string()];
    assert_eq!(combined_name("Night drive", &taken, "computer"), "Night drive (computer 2)");
}

/// A playlist case's side as the vectors write it: name, songs, follow's mix id, mirror id (here) or id (there), read-only.
type Side = (String, Option<Vec<SongWords>>, Option<String>, Option<String>, bool);

#[test]
fn first_merge_same_songs_are_one() {
    let v = merge_vectors();
    let s = Songs::new(&v);
    let cases = arr(&v["firstMerge"]["adopt"]);
    assert_eq!(cases.len(), 22);
    let side = |x: &Value, id: &str| -> Side {
        (
            x["name"].as_str().unwrap().to_string(),
            s.list(&x["items"]),
            x["follow"]["id"].as_str().map(str::to_string),
            x[id].as_str().map(str::to_string),
            x["ro"] == json!(true),
        )
    };
    for c in cases {
        let local: Vec<Side> = arr(&c["local"]).iter().map(|x| side(x, "mirrorId")).collect();
        let account: Vec<Side> = arr(&c["account"]).iter().map(|x| side(x, "id")).collect();
        let here: Vec<AdoptHere<SongWords>> = local
            .iter()
            .map(|(name, items, follow, mid, ro)| AdoptHere {
                name,
                items: items.as_deref().expect("a playlist here has songs"),
                follow: follow.as_deref(),
                mirror_id: mid.as_deref(),
                ro: *ro,
            })
            .collect();
        let there: Vec<AdoptThere<SongWords>> = account
            .iter()
            .map(|(name, items, follow, id, ro)| AdoptThere {
                id: id.as_deref().unwrap(),
                name,
                items: items.as_deref(),
                follow: follow.as_deref(),
                ro: *ro,
            })
            .collect();
        let got: Vec<Value> = adopt_playlists(&here, &there).into_iter().map(|x| x.map_or(Value::Null, |id| json!(id))).collect();
        assert_eq!(Value::Array(got), c["expect"], "{}", name(c));
    }
}

#[test]
fn mirror_documents_read_and_written_back() {
    let v = mirror_vectors();
    let cases = arr(&v["config"]["read"]);
    assert_eq!(cases.len(), 3);
    for c in cases {
        assert_eq!(config_doc(&read_config(&c["doc"]).unwrap()), c["expect"], "{}", name(c));
    }
    let cases = arr(&v["config"]["errors"]);
    assert_eq!(cases.len(), 2);
    for c in cases {
        let e = read_config(&c["doc"]).unwrap_err();
        let newer = matches!(e, WireError::Newer(_));
        assert_eq!(newer, c["error"] == json!("newer"), "{}", name(c));
    }
    let cases = arr(&v["ops"]["read"]);
    assert_eq!(cases.len(), 2);
    for c in cases {
        let (device, ops) = read_ops(&c["doc"], 1).unwrap();
        assert_eq!(ops_doc(&device, &ops), c["expect"], "{}", name(c));
    }
    let cases = arr(&v["state"]["read"]);
    assert_eq!(cases.len(), 2);
    for c in cases {
        assert_eq!(state_doc(&read_state(&c["doc"], 1).unwrap()), c["expect"], "{}", name(c));
    }
}

#[test]
fn the_wait_table() {
    let v = mirror_vectors();
    let rows = arr(&v["wait"]);
    assert_eq!(rows.len(), 15);
    for r in rows {
        let browsers: Vec<String> = arr(&r["browsers"]).iter().map(|b| b.as_str().unwrap().to_string()).collect();
        let got = likes_join_wait(
            r["self"] == json!("web"),
            r["me"].as_str().unwrap(),
            Dir::of(r["dir"].as_str()),
            r["by"].as_str(),
            r["phone"].as_str(),
            &browsers,
        );
        let got = match got {
            Wait::No => Value::Null,
            Wait::For(d) => json!(d),
            Wait::AnyBrowser => json!("anyBrowser"),
        };
        assert_eq!(got, r["expect"], "{}", name(r));
    }
}

fn view_like_out(l: &ViewLike) -> Value {
    let mut o = json!({ "s": song_out(&l.s), "on": l.on, "at": hlc_json(&l.at), "seq": l.seq });
    if l.on && let Some(liked_on) = l.liked_on {
        o["likedOn"] = liked_on.json();
    }
    o
}

fn view_out(v: &SpaceView) -> Value {
    let pl: Map<String, Value> = v
        .playlists
        .iter()
        .map(|(id, p)| {
            let mut o = json!({
                "name": p.name,
                "items": p.items.as_ref().map_or(Value::Null, |i| Value::Array(i.iter().map(song_out).collect())),
                "at": hlc_json(&p.at), "hash": p.hash, "seq": p.seq,
            });
            if let Some(f) = &p.follow {
                o["follow"] = json!({ "id": f.id, "version": f.version });
            }
            if p.ro {
                o["ro"] = json!(true);
            }
            (id.to_string(), o)
        })
        .collect();
    json!({
        "likes": v.likes.iter().map(view_like_out).collect::<Vec<_>>(),
        "plays": v.plays.iter().map(|p| json!({ "s": song_out(&p.s), "playedAt": p.played_at, "device": p.device, "seq": p.seq })).collect::<Vec<_>>(),
        "clearedBefore": v.cleared_before,
        "clearedSeq": v.cleared_seq,
        "playlists": pl,
        "joined": v.joined,
    })
}

#[test]
fn the_view_batch_by_batch_then_since() {
    let v = mirror_vectors();
    let steps = arr(&v["view"]["apply"]);
    assert_eq!(steps.len(), 5);
    let mut view = SpaceView::default();
    for (i, step) in steps.iter().enumerate() {
        let b = &step["batch"];
        let doc = json!({ "kind": "stash-mirror-ops", "v": 1, "device": b["device"], "ops": b["ops"] });
        let (device, ops) = read_ops(&doc, 1).unwrap();
        view = apply_batch(&view, &device, b["seq"].as_i64().unwrap(), &ops, b["fromPhone"].as_bool().unwrap());
        assert_eq!(view_out(&view), step["expect"], "after batch {i}");
    }
    let cases = arr(&v["view"]["since"]);
    assert_eq!(cases.len(), 3);
    for c in cases {
        let k = |since: &Value| KindConfig { dir: Dir::Both, since: since.as_i64().unwrap(), by: None };
        let config = MirrorConfig {
            at: Hlc(0, 0, "d_TestAAAAAAAAAAA".into()),
            likes: k(&c["since"]["likes"]),
            plays: k(&c["since"]["plays"]),
            playlists: k(&c["since"]["playlists"]),
            ids: Vec::new(),
            new_ones: false,
            from: Default::default(),
        };
        assert_eq!(view_out(&since_filter(&view, &config)), c["expect"], "since {}", c["since"]);
    }
}

/// Which list of a phone's each of a computer's copies was taken from (sync-v1 §5.2 `from`): the phone reads the same JSON
/// (`MirrorConfigFromTest.kt`).
#[test]
fn the_settings_from_is_read_and_written_as_the_other_devices_have_it() {
    let (a, b) = ("m_AAAAAAAAAAAAAAAA", "m_BBBBBBBBBBBBBBBB");
    let doc = |playlists: Value| {
        json!({ "kind": "stash-mirror-config", "v": 1, "at": [1760083200000i64, 0, "d_P7x2Lk9QwZr4Tn8M"],
                "likes": { "dir": "off", "since": 0 }, "plays": { "dir": "off", "since": 0 }, "playlists": playlists })
    };
    let from = |playlists: Value| read_config(&doc(playlists)).unwrap().from.into_iter().collect::<Vec<_>>();
    let whole = doc(json!({ "dir": "both", "since": 4, "ids": [a, b], "newOnes": true, "from": { a: "spotify-37i9dQZF1E35w5OSqpLQLs" } }));
    let read = read_config(&whole).unwrap();
    assert_eq!(read.from.get(a).map(String::as_str), Some("spotify-37i9dQZF1E35w5OSqpLQLs"));
    assert_eq!(config_doc(&read), whole);
    // Left out when there is none, so an older app sees the settings it always did.
    let none = MirrorConfig { from: Default::default(), ..read };
    assert!(config_doc(&none)["playlists"].get("from").is_none());
    // Not a list's id, a playlist that isn't chosen, anything but an object.
    assert!(from(json!({ "dir": "both", "ids": [a], "from": { a: "spotify:x", b: "spotify-x" } })).is_empty());
    assert_eq!(from(json!({ "dir": "both", "ids": [a, b], "from": { a: 12, b: "spotify-x" } })), [(b.to_string(), "spotify-x".to_string())]);
    assert!(from(json!({ "dir": "both", "ids": [a], "from": [a] })).is_empty());
}

/// The batches of a `likes` case, applied in order to an empty view.
fn view_of_batches(c: &Value) -> SpaceView {
    let mut view = SpaceView::default();
    for b in arr(&c["batches"]) {
        let doc = json!({ "kind": "stash-mirror-ops", "v": 1, "device": b["device"], "ops": b["ops"] });
        let (device, ops) = read_ops(&doc, 1).unwrap();
        view = apply_batch(&view, &device, b["seq"].as_i64().unwrap(), &ops, b["fromPhone"].as_bool().unwrap());
    }
    view
}

#[test]
fn likes_in_the_view_and_its_rebuild() {
    let v = mirror_vectors();
    let cases = arr(&v["likes"]["view"]);
    assert_eq!(cases.len(), 3);
    for c in cases {
        let view = view_of_batches(c);
        let got: Vec<Value> = view.likes.iter().map(view_like_out).collect();
        assert_eq!(Value::Array(got), c["expect"], "{}", name(c));
    }
    // A snapshot read over the view it replaces keeps the view's origins for the same record (rule 9).
    let cases = arr(&v["likes"]["rebuild"]);
    assert_eq!(cases.len(), 2);
    for c in cases {
        let view = view_of_batches(c);
        let st = read_state(&c["snapshot"], 1).unwrap();
        let got: Vec<Value> = view_from_state(&st, Some(&view)).likes.iter().map(view_like_out).collect();
        assert_eq!(Value::Array(got), c["expect"], "{}", name(c));
    }
}
