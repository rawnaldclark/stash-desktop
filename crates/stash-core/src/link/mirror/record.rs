//! What this computer keeps for the mirror (plan §2.6; the phone's `MirrorRecord.kt`), and where: in the library file, in V29's
//! `mirror_state` (one keyed value per small field) and `mirror_rows` (the view and the base, one record a row), all written in
//! one transaction per save point. Never in the library file's export. A library copy put back brings the state it was made with,
//! so its base never says "every like made since is gone". The mirror id → playlist map is `playlists.mirror_id`, saved with the
//! rest.
//!
//! Saves are incremental: a [`Saved`] remembers the rows as last read or written, and a save writes only what changed.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use rusqlite::{OptionalExtension, params};
use serde_json::{Map, Value, json};

use super::clock::Hlc;
use super::covers::CoverState;
use super::merge::{Follow, LikeRec, Origins, PlVersion};
use super::song::{Art, MSong};
use super::view::{Playlists, SpaceView, ViewLike, ViewPl, ViewPlay};
use super::wire::{Kind, MirrorConfig, config_doc, hlc_json, read_config, read_hlc};
use crate::{Library, Result};

/// The record's own format.
pub const RECORD_V: i64 = 1;

/// A mirrored playlist's version this computer last agreed on, with its hash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BasePl {
    pub name: String,
    pub items: Option<Vec<MSong>>,
    pub follow: Option<Follow>,
    pub ro: bool,
    pub at: Hlc,
    pub hash: String,
}

impl BasePl {
    pub fn version(&self) -> PlVersion<MSong> {
        PlVersion { name: self.name.clone(), items: self.items.clone(), follow: self.follow.clone(), ro: self.ro, at: self.at.clone() }
    }
}

/// The plays base: this computer's own plays the space has. One that started before `floor` counts as in it (the newest 5,000
/// go on a first merge; after a push the floor moves up to two days ago), so `ids` stays small however long History is.
/// `covered_from`: the oldest own play the mirror ever covered (the first merge's floor; never moves up): a "Clear on all your
/// devices" from another device clears this computer's own plays from there on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BasePlays {
    pub floor: i64,
    pub ids: BTreeSet<String>,
    pub cleared_before: i64,
    pub covered_from: i64,
}

/// The first-merge answers: keep both, take the others' (`Theirs`), or this computer's (`Mine`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Combine,
    Theirs,
    Mine,
}

impl Choice {
    pub fn wire(self) -> &'static str {
        match self {
            Choice::Combine => "combine",
            Choice::Theirs => "theirs",
            Choice::Mine => "mine",
        }
    }
    pub fn of(s: &str) -> Option<Choice> {
        [Choice::Combine, Choice::Theirs, Choice::Mine].into_iter().find(|c| c.wire() == s)
    }
}

/// The first-merge question for likes (sync-v1 §7.4): counts here and there; `one_way` when this computer only receives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LikesQuestion {
    pub one_way: bool,
    pub here: usize,
    pub there: usize,
    pub both: usize,
    pub combined: usize,
    pub since: i64,
    /// Asked again: the likes changed after the listener answered.
    pub changed_since_answer: bool,
}

/// The answer, with the counts the listener answered: it applies only while they still hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LikesAnswer {
    pub since: i64,
    pub choice: Choice,
    pub here: usize,
    pub there: usize,
    pub both: usize,
}

/// Everything the mirror keeps (the phone's `MirrorRecord`, without what only a phone needs: no ghosts, since every song is held
/// here as a row, and no change digests, since the core counts edits).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Record {
    pub space_id: String,
    pub seen: i64,
    pub snap_upto: i64,
    /// The epoch whose key sealed the last snapshot this computer read or wrote (0: none yet): what is still to be read is
    /// sealed under that key or a newer one, so the link drops older keys.
    pub snap_epoch: i64,
    pub log_bytes: i64,
    pub view: SpaceView,
    /// The newest settings applied (never an older one: no rollback).
    pub config: Option<MirrorConfig>,
    pub config_server_at: i64,
    pub last: Option<Hlc>,
    /// Kind → the `since` this computer joined it under.
    pub joined: HashMap<Kind, i64>,
    pub base_likes: Vec<LikeRec<MSong>>,
    pub base_plays: BasePlays,
    pub base_playlists: BTreeMap<String, BasePl>,
    /// Per mirror id, the last few bases each playlist moved on from (oldest first).
    pub past_playlists: BTreeMap<String, Vec<BasePl>>,
    pub question: Option<LikesQuestion>,
    pub answer: Option<LikesAnswer>,
    /// `joined` marks to send.
    pub marks: Vec<(Kind, i64)>,
    pub waiting: bool,
    /// The space is an account's (sync-v1 §11.6), as last read.
    pub account: bool,
    pub new_ones_from: Option<i64>,
    /// Mirror id → this computer's playlist. Also written on the playlist (`playlists.mirror_id`), which goes with it: an entry
    /// whose playlist is gone stays here, so the run sees it gone.
    pub map: BTreeMap<String, i64>,
    /// The mirror ids this computer minted (its own playlists): a clash of names on a first merge renames these.
    pub mine: BTreeSet<String>,
    /// The mirror ids of other devices' playlists that are copies of a list the phone keeps, as its library that came in here says:
    /// the settings get it said (sync-v1 §5.2 `from`). An import writes them ([`are_copies`]), also while a run is on: its save leaves
    /// alone what it didn't read.
    pub copies: BTreeSet<String>,
    /// This computer's own history clear mark (raised only by a "Clear on all your devices" from another device).
    pub clear_mark: i64,
    /// Log positions (or a snapshot's `uptoSeq`) sealed under a key this computer never held: no snapshot while any is open.
    pub gaps: Vec<i64>,
    pub last_run_at: i64,
    pub last_result: Option<String>,
    pub last_push_at: i64,
    /// Mirror ids deleted here on every device, with the stamp of that choice: kept until a batch carries it.
    pub everywhere: BTreeMap<String, Hlc>,
    /// Mirror ids let go here that the shared settings still list: written by the next run.
    pub let_go: BTreeSet<String>,
    /// Log positions of this computer's own batches that landed (the base moved by them) after another device's it hadn't
    /// read yet, so not taken into the view as they landed: read back, they go into the view only, never into the library
    /// as anyone's (that would undo what changed here since).
    pub own_seqs: BTreeSet<i64>,
    /// Unlikes held back because one run would remove too many: the listener sends or keeps them.
    pub held_removals: usize,
    /// Playlist covers (sync-v1 §12). Absent from a record saved before them: a run starts them at log position 0.
    pub covers: CoverState,
    /// The log position up to which likes were read with their origins (sync-v1 §7.1 rule 10, `likesUpto`): 0 in a record
    /// saved before origins were kept, so a run reads the log's likes again from the start to fill them in.
    pub likes_upto: i64,
}

impl Record {
    pub fn new(space_id: &str) -> Record {
        Record { space_id: space_id.to_string(), ..Record::default() }
    }
}

// ------------------------------------------------------------------------------------------------ JSON as kept

/// A song as the record keeps it: every field verbatim, its key and when it was added too (read back with no cleaning).
pub fn song_keep(s: &MSong) -> Value {
    let refs = |r: &[(String, String)]| Value::Array(r.iter().map(|(k, v)| json!([k, v])).collect());
    let mut o = Map::new();
    o.insert("t".into(), json!(s.title));
    o.insert("a".into(), json!(s.artist));
    if let Some(al) = &s.album {
        o.insert("al".into(), json!(al));
    }
    if let Some(d) = s.duration_ms {
        o.insert("d".into(), json!(d));
    }
    if let Some(i) = &s.isrc {
        o.insert("i".into(), json!(i));
    }
    if !s.refs.is_empty() {
        o.insert("r".into(), refs(&s.refs));
    }
    if !s.artwork.is_empty() {
        o.insert("w".into(), Value::Array(s.artwork.iter().map(|a| json!([a.url, a.width, a.height])).collect()));
    }
    if !s.album_refs.is_empty() {
        o.insert("ar".into(), refs(&s.album_refs));
    }
    if !s.artist_refs.is_empty() {
        o.insert("rr".into(), refs(&s.artist_refs));
    }
    o.insert("at".into(), json!(s.added_at));
    o.insert("k".into(), json!(s.key));
    if s.phone_only {
        o.insert("p".into(), json!(true));
    }
    Value::Object(o)
}

pub fn song_kept(v: &Value) -> Option<MSong> {
    let refs = |v: Option<&Value>| -> Vec<(String, String)> {
        v.and_then(Value::as_array)
            .map(|xs| xs.iter().filter_map(|x| Some((x[0].as_str()?.to_string(), x[1].as_str()?.to_string()))).collect())
            .unwrap_or_default()
    };
    let artwork = v["w"]
        .as_array()
        .map(|xs| xs.iter().filter_map(|x| Some(Art { url: x[0].as_str()?.to_string(), width: x[1].as_i64(), height: x[2].as_i64() })).collect())
        .unwrap_or_default();
    let s = MSong {
        title: v["t"].as_str()?.to_string(),
        artist: v["a"].as_str()?.to_string(),
        album: v["al"].as_str().map(str::to_string),
        duration_ms: v["d"].as_i64(),
        isrc: v["i"].as_str().map(str::to_string),
        refs: refs(v.get("r")),
        artwork,
        album_refs: refs(v.get("ar")),
        artist_refs: refs(v.get("rr")),
        added_at: v["at"].as_i64().unwrap_or(0),
        key: v["k"].as_str()?.to_string(),
        phone_only: v["p"].as_bool() == Some(true),
    };
    Some(s)
}

fn songs_keep(items: Option<&[MSong]>) -> Value {
    items.map(|xs| Value::Array(xs.iter().map(song_keep).collect())).unwrap_or(Value::Null)
}

fn songs_kept(v: &Value) -> Option<Option<Vec<MSong>>> {
    match v {
        Value::Null => Some(None),
        Value::Array(xs) => Some(Some(xs.iter().map(song_kept).collect::<Option<Vec<_>>>()?)),
        _ => None,
    }
}

fn follow_keep(f: Option<&Follow>) -> Value {
    f.map(|f| json!({ "id": f.id, "version": f.version })).unwrap_or(Value::Null)
}

fn follow_kept(v: &Value) -> Option<Follow> {
    Some(Follow { id: v["id"].as_str()?.to_string(), version: v["version"].as_i64()? })
}

fn hlc_kept(v: &Value) -> Option<Hlc> {
    read_hlc(Some(v))
}

fn base_pl_keep(p: &BasePl) -> Value {
    json!({
        "name": p.name, "items": songs_keep(p.items.as_deref()), "follow": follow_keep(p.follow.as_ref()), "ro": p.ro,
        "at": hlc_json(&p.at), "hash": p.hash,
    })
}

fn base_pl_kept(v: &Value) -> Option<BasePl> {
    Some(BasePl {
        name: v["name"].as_str()?.to_string(),
        items: songs_kept(&v["items"])?,
        follow: follow_kept(&v["follow"]),
        ro: v["ro"].as_bool() == Some(true),
        at: hlc_kept(&v["at"])?,
        hash: v["hash"].as_str()?.to_string(),
    })
}

/// A like as kept, with its origins when they are known (`likedOn`, as on the wire; absent unknown).
fn with_liked_on(mut v: Value, on: bool, liked_on: Option<Origins>) -> Value {
    if on && let Some(o) = liked_on {
        v["likedOn"] = o.json();
    }
    v
}

fn liked_on_kept(v: &Value, on: bool) -> Option<Origins> {
    if on { Origins::read(v.get("likedOn")) } else { None }
}

/// The key of [`Record::copies`] in `mirror_state`.
const COPIES: &str = "copies";

// Parts of `mirror_rows`.
const VIEW_LIKES: &str = "view.likes";
/// Oldest first (the view's order reversed), so a new play is one more row.
const VIEW_PLAYS: &str = "view.plays";
const VIEW_PLAYLISTS: &str = "view.playlists";
const VIEW_JOINED: &str = "view.joined";
const BASE_LIKES: &str = "base.likes";
const BASE_PLAYS: &str = "base.plays";
const BASE_PLAYLISTS: &str = "base.playlists";
const PAST_PLAYLISTS: &str = "past.playlists";
const PARTS: [&str; 8] = [VIEW_LIKES, VIEW_PLAYS, VIEW_PLAYLISTS, VIEW_JOINED, BASE_LIKES, BASE_PLAYS, BASE_PLAYLISTS, PAST_PLAYLISTS];

/// The record as rows: small fields by key, list parts by part.
fn rows_of(r: &Record) -> (BTreeMap<String, String>, HashMap<&'static str, Vec<String>>) {
    let mut small: BTreeMap<String, Value> = BTreeMap::new();
    small.insert("v".into(), json!(RECORD_V));
    small.insert("space".into(), json!(r.space_id));
    small.insert("seen".into(), json!(r.seen));
    small.insert("snapUpto".into(), json!(r.snap_upto));
    small.insert("snapEpoch".into(), json!(r.snap_epoch));
    small.insert("logBytes".into(), json!(r.log_bytes));
    small.insert("clearedBefore".into(), json!(r.view.cleared_before));
    small.insert("clearedSeq".into(), json!(r.view.cleared_seq));
    small.insert("config".into(), r.config.as_ref().map(config_doc).unwrap_or(Value::Null));
    small.insert("configServerAt".into(), json!(r.config_server_at));
    small.insert("last".into(), r.last.as_ref().map(hlc_json).unwrap_or(Value::Null));
    small.insert("joined".into(), Value::Object(r.joined.iter().map(|(k, s)| (k.wire().to_string(), json!(s))).collect()));
    small.insert(
        "basePlays".into(),
        json!({ "floor": r.base_plays.floor, "clearedBefore": r.base_plays.cleared_before, "coveredFrom": r.base_plays.covered_from }),
    );
    small.insert(
        "question".into(),
        r.question
            .as_ref()
            .map(|q| {
                json!({ "oneWay": q.one_way, "here": q.here, "there": q.there, "both": q.both, "combined": q.combined,
                        "since": q.since, "changedSinceAnswer": q.changed_since_answer })
            })
            .unwrap_or(Value::Null),
    );
    small.insert(
        "answer".into(),
        r.answer
            .as_ref()
            .map(|a| json!({ "since": a.since, "choice": a.choice.wire(), "here": a.here, "there": a.there, "both": a.both }))
            .unwrap_or(Value::Null),
    );
    small.insert("marks".into(), Value::Array(r.marks.iter().map(|(k, s)| json!([k.wire(), s])).collect()));
    small.insert("waiting".into(), json!(r.waiting));
    small.insert("account".into(), json!(r.account));
    small.insert("newOnesFrom".into(), json!(r.new_ones_from));
    small.insert("clearMark".into(), json!(r.clear_mark));
    small.insert("gaps".into(), json!(r.gaps));
    small.insert("lastRunAt".into(), json!(r.last_run_at));
    small.insert("lastResult".into(), json!(r.last_result));
    small.insert("lastPushAt".into(), json!(r.last_push_at));
    small.insert("everywhere".into(), Value::Object(r.everywhere.iter().map(|(m, at)| (m.clone(), hlc_json(at))).collect()));
    small.insert("letGo".into(), json!(r.let_go));
    small.insert("map".into(), Value::Object(r.map.iter().map(|(m, id)| (m.clone(), json!(id))).collect()));
    small.insert("mine".into(), json!(r.mine));
    if !r.copies.is_empty() {
        small.insert(COPIES.into(), json!(r.copies));
    }
    small.insert("ownSeqs".into(), json!(r.own_seqs));
    small.insert("heldRemovals".into(), json!(r.held_removals));
    small.insert("covers".into(), r.covers.keep());
    small.insert("likesUpto".into(), json!(r.likes_upto));
    let small = small.into_iter().map(|(k, v)| (k, v.to_string())).collect();

    let mut parts: HashMap<&'static str, Vec<String>> = HashMap::new();
    let s = |v: Value| v.to_string();
    parts.insert(
        VIEW_LIKES,
        r.view
            .likes
            .iter()
            .map(|l| s(with_liked_on(json!({ "s": song_keep(&l.s), "on": l.on, "at": hlc_json(&l.at), "seq": l.seq }), l.on, l.liked_on)))
            .collect(),
    );
    parts.insert(
        VIEW_PLAYS,
        r.view
            .plays
            .iter()
            .rev()
            .map(|p| s(json!({ "s": song_keep(&p.s), "t": p.played_at, "d": p.device, "seq": p.seq })))
            .collect(),
    );
    parts.insert(
        VIEW_PLAYLISTS,
        r.view
            .playlists
            .iter()
            .map(|(id, p)| {
                s(json!({ "id": id, "name": p.name, "items": songs_keep(p.items.as_deref()), "follow": follow_keep(p.follow.as_ref()),
                          "ro": p.ro, "at": hlc_json(&p.at), "hash": p.hash, "seq": p.seq }))
            })
            .collect(),
    );
    parts.insert(VIEW_JOINED, r.view.joined.iter().map(|m| s(json!(m))).collect());
    parts.insert(
        BASE_LIKES,
        r.base_likes
            .iter()
            .map(|l| s(with_liked_on(json!({ "s": song_keep(&l.s), "on": l.on, "at": hlc_json(&l.at) }), l.on, l.liked_on)))
            .collect(),
    );
    parts.insert(BASE_PLAYS, r.base_plays.ids.iter().map(|id| s(json!(id))).collect());
    parts.insert(
        BASE_PLAYLISTS,
        r.base_playlists
            .iter()
            .map(|(id, p)| {
                let mut v = base_pl_keep(p);
                v["id"] = json!(id);
                s(v)
            })
            .collect(),
    );
    parts.insert(
        PAST_PLAYLISTS,
        r.past_playlists
            .iter()
            .map(|(id, past)| s(json!({ "id": id, "past": past.iter().map(base_pl_keep).collect::<Vec<_>>() })))
            .collect(),
    );
    (small, parts)
}

fn question_of(q: &Value) -> Option<LikesQuestion> {
    Some(LikesQuestion {
        one_way: q["oneWay"].as_bool()?,
        here: q["here"].as_u64()? as usize,
        there: q["there"].as_u64()? as usize,
        both: q["both"].as_u64()? as usize,
        combined: q["combined"].as_u64()? as usize,
        since: q["since"].as_i64()?,
        changed_since_answer: q["changedSinceAnswer"].as_bool() == Some(true),
    })
}

fn answer_of(a: &Value) -> Option<LikesAnswer> {
    Some(LikesAnswer {
        since: a["since"].as_i64()?,
        choice: Choice::of(a["choice"].as_str()?)?,
        here: a["here"].as_u64()? as usize,
        there: a["there"].as_u64()? as usize,
        both: a["both"].as_u64()? as usize,
    })
}

/// The record from its rows; None when it isn't one this build reads (it then starts over).
fn record_of(small: &BTreeMap<String, String>, parts: &HashMap<String, Vec<String>>, map: BTreeMap<String, i64>) -> Option<Record> {
    let v: HashMap<&str, Value> = small.iter().map(|(k, v)| (k.as_str(), serde_json::from_str(v).unwrap_or(Value::Null))).collect();
    let get = |k: &str| v.get(k).cloned().unwrap_or(Value::Null);
    if get("v").as_i64() != Some(RECORD_V) {
        return None;
    }
    let part = |p: &str| -> Vec<Value> {
        parts.get(p).map(|rows| rows.iter().map(|r| serde_json::from_str(r).unwrap_or(Value::Null)).collect()).unwrap_or_default()
    };
    let i = |k: &str| get(k).as_i64().unwrap_or(0);

    let mut playlists = Playlists::default();
    for p in part(VIEW_PLAYLISTS) {
        let id = p["id"].as_str()?.to_string();
        playlists.insert(
            &id,
            ViewPl {
                name: p["name"].as_str()?.to_string(),
                items: songs_kept(&p["items"])?,
                follow: follow_kept(&p["follow"]),
                ro: p["ro"].as_bool() == Some(true),
                at: hlc_kept(&p["at"])?,
                hash: p["hash"].as_str()?.to_string(),
                seq: p["seq"].as_i64()?,
            },
        );
    }
    let mut plays: Vec<ViewPlay> = part(VIEW_PLAYS)
        .iter()
        .map(|p| Some(ViewPlay { s: song_kept(&p["s"])?, played_at: p["t"].as_i64()?, device: p["d"].as_str()?.to_string(), seq: p["seq"].as_i64()? }))
        .collect::<Option<_>>()?;
    plays.reverse();
    let view = SpaceView {
        likes: part(VIEW_LIKES)
            .iter()
            .map(|l| {
                let on = l["on"].as_bool()?;
                Some(ViewLike { s: song_kept(&l["s"])?, on, at: hlc_kept(&l["at"])?, seq: l["seq"].as_i64()?, liked_on: liked_on_kept(l, on) })
            })
            .collect::<Option<_>>()?,
        plays,
        cleared_before: i("clearedBefore"),
        cleared_seq: i("clearedSeq"),
        playlists,
        joined: part(VIEW_JOINED).iter().filter_map(|m| m.as_str().map(str::to_string)).collect(),
    };
    let bp = get("basePlays");
    let question = get("question");
    let answer = get("answer");
    Some(Record {
        space_id: get("space").as_str()?.to_string(),
        seen: i("seen"),
        snap_upto: i("snapUpto"),
        snap_epoch: i("snapEpoch"),
        log_bytes: i("logBytes"),
        view,
        config: (!get("config").is_null()).then(|| read_config(&get("config")).ok()).flatten(),
        config_server_at: i("configServerAt"),
        last: hlc_kept(&get("last")),
        joined: get("joined")
            .as_object()
            .map(|o| o.iter().filter_map(|(k, s)| Some((Kind::of(k)?, s.as_i64()?))).collect())
            .unwrap_or_default(),
        base_likes: part(BASE_LIKES)
            .iter()
            .map(|l| {
                let on = l["on"].as_bool()?;
                Some(LikeRec::new(song_kept(&l["s"])?, on, hlc_kept(&l["at"])?, liked_on_kept(l, on)))
            })
            .collect::<Option<_>>()?,
        base_plays: BasePlays {
            floor: bp["floor"].as_i64().unwrap_or(0),
            ids: part(BASE_PLAYS).iter().filter_map(|x| x.as_str().map(str::to_string)).collect(),
            cleared_before: bp["clearedBefore"].as_i64().unwrap_or(0),
            covered_from: bp["coveredFrom"].as_i64().unwrap_or(0),
        },
        base_playlists: part(BASE_PLAYLISTS)
            .iter()
            .map(|p| Some((p["id"].as_str()?.to_string(), base_pl_kept(p)?)))
            .collect::<Option<_>>()?,
        past_playlists: part(PAST_PLAYLISTS)
            .iter()
            .map(|p| Some((p["id"].as_str()?.to_string(), p["past"].as_array()?.iter().map(base_pl_kept).collect::<Option<Vec<_>>>()?)))
            .collect::<Option<_>>()?,
        question: if question.is_null() { None } else { Some(question_of(&question)?) },
        answer: if answer.is_null() { None } else { Some(answer_of(&answer)?) },
        marks: get("marks")
            .as_array()
            .map(|xs| xs.iter().filter_map(|m| Some((Kind::of(m[0].as_str()?)?, m[1].as_i64()?))).collect())
            .unwrap_or_default(),
        waiting: get("waiting").as_bool() == Some(true),
        account: get("account").as_bool() == Some(true),
        new_ones_from: get("newOnesFrom").as_i64(),
        map: {
            let mut kept: BTreeMap<String, i64> = get("map")
                .as_object()
                .map(|o| o.iter().filter_map(|(m, id)| Some((m.clone(), id.as_i64()?))).collect())
                .unwrap_or_default();
            for (m, id) in map {
                kept.entry(m).or_insert(id);
            }
            kept
        },
        mine: get("mine").as_array().map(|xs| xs.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default(),
        copies: serde_json::from_value(get(COPIES)).unwrap_or_default(),
        clear_mark: i("clearMark"),
        gaps: get("gaps").as_array().map(|xs| xs.iter().filter_map(Value::as_i64).collect()).unwrap_or_default(),
        last_run_at: i("lastRunAt"),
        last_result: get("lastResult").as_str().map(str::to_string),
        last_push_at: i("lastPushAt"),
        everywhere: get("everywhere")
            .as_object()
            .map(|o| o.iter().filter_map(|(m, at)| Some((m.clone(), hlc_kept(at)?))).collect())
            .unwrap_or_default(),
        let_go: get("letGo").as_array().map(|xs| xs.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default(),
        own_seqs: get("ownSeqs").as_array().map(|xs| xs.iter().filter_map(Value::as_i64).collect()).unwrap_or_default(),
        held_removals: get("heldRemovals").as_u64().unwrap_or(0) as usize,
        covers: CoverState::kept(&get("covers")),
        likes_upto: i("likesUpto"),
    })
}

// ------------------------------------------------------------------------------------------------ in the library file

/// The rows as last read or written: a save writes what differs.
#[derive(Debug, Default, Clone)]
pub struct Saved {
    small: BTreeMap<String, String>,
    parts: HashMap<String, Vec<String>>,
    map: BTreeMap<String, i64>,
}

/// The copies the account's computers made of lists a phone keeps, by mirror id, each with the phone's id for its list: what the
/// newest settings kept here say (sync-v1 §5.2 `from`). None with no account.
pub(crate) fn copies_of_lists(conn: &rusqlite::Connection) -> Result<BTreeMap<String, String>> {
    let config: Option<String> =
        conn.query_row("SELECT value FROM mirror_state WHERE key = 'config'", [], |r| r.get(0)).optional()?;
    let config = config.and_then(|c| serde_json::from_str::<Value>(&c).ok()).and_then(|c| read_config(&c).ok());
    Ok(config.map(|c| c.from).unwrap_or_default())
}

/// The mirror ids kept under `key` in `mirror_state`.
fn ids_kept(conn: &rusqlite::Connection, key: &str) -> Result<BTreeSet<String>> {
    let text: Option<String> = conn.query_row("SELECT value FROM mirror_state WHERE key = ?1", [key], |r| r.get(0)).optional()?;
    Ok(text.and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default())
}

/// The mirror ids of the playlists that this computer put in the account ([`Record::mine`]).
pub(crate) fn put_there_here(conn: &rusqlite::Connection) -> Result<BTreeSet<String>> {
    ids_kept(conn, "mine")
}

/// The playlists `ids` here are copies of lists the phone keeps: of those another device put in the account, its settings get it said
/// ([`Record::copies`]).
pub(crate) fn are_copies(conn: &rusqlite::Connection, ids: impl Iterator<Item = i64>) -> Result<()> {
    let (mine, before) = (put_there_here(conn)?, ids_kept(conn, COPIES)?);
    let mut copies = before.clone();
    let mut mirror_id = conn.prepare("SELECT mirror_id FROM playlists WHERE id = ?1")?;
    for id in ids {
        copies.extend(mirror_id.query_row([id], |r| r.get::<_, Option<String>>(0))?.filter(|mid| !mine.contains(mid)));
    }
    if copies != before {
        conn.execute("INSERT OR REPLACE INTO mirror_state(key, value) VALUES (?1, ?2)", params![COPIES, json!(copies).to_string()])?;
    }
    Ok(())
}

impl Library {
    /// The mirror's record as kept, or None (none kept, or one this build doesn't read). `saved` now holds what was read.
    pub fn mirror_load(&self, saved: &mut Saved) -> Result<Option<Record>> {
        let mut small = BTreeMap::new();
        {
            let mut stmt = self.conn.prepare("SELECT key, value FROM mirror_state")?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                small.insert(row.get::<_, String>(0)?, row.get::<_, String>(1)?);
            }
        }
        let mut parts: HashMap<String, Vec<String>> = HashMap::new();
        {
            let mut stmt = self.conn.prepare("SELECT part, value FROM mirror_rows ORDER BY part, pos")?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                parts.entry(row.get(0)?).or_default().push(row.get(1)?);
            }
        }
        let map = self.mirror_ids()?;
        let mut record = if small.is_empty() { None } else { record_of(&small, &parts, map.clone()) };
        if let Some(r) = record.as_mut() {
            self.drop_reused(r)?;
        }
        *saved = Saved { small, parts, map };
        Ok(record)
    }

    /// A mapped playlist whose row now carries another mirror id, or none, is not that playlist: its id was taken again by
    /// one made later (a playlist's id is the next free one). It is gone, as a missing row is: let go, or deleted on every
    /// device when that was chosen. Never read as the mirrored playlist (its songs would go out as that playlist's).
    fn drop_reused(&self, r: &mut Record) -> Result<()> {
        if r.map.is_empty() {
            return Ok(());
        }
        let rows: HashMap<i64, Option<String>> = {
            let mut stmt = self.conn.prepare("SELECT id, mirror_id FROM playlists")?;
            stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?.collect::<rusqlite::Result<_>>()?
        };
        let reused: Vec<String> = r
            .map
            .iter()
            .filter(|(mid, pid)| rows.get(*pid).is_some_and(|row| row.as_deref() != Some(mid.as_str())))
            .map(|(mid, _)| mid.clone())
            .collect();
        for mid in reused {
            r.map.remove(&mid);
            // A delete chosen for every device still goes (its base names it); else let go, as the engine lets go a playlist
            // gone here with no choice made.
            if !r.everywhere.contains_key(&mid) {
                r.base_playlists.remove(&mid);
                r.past_playlists.remove(&mid);
                r.let_go.insert(mid);
            }
        }
        Ok(())
    }

    /// Mirror id → playlist, as the playlists say.
    pub fn mirror_ids(&self) -> Result<BTreeMap<String, i64>> {
        let mut stmt = self.conn.prepare("SELECT mirror_id, id FROM playlists WHERE mirror_id IS NOT NULL")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Whether playlist `id` came here through the account: another device put it there.
    pub fn mirrored_from_another(&self, id: i64) -> Result<bool> {
        let sql = "SELECT mirror_id FROM playlists p WHERE id = ?1 AND mirror_id IS NOT NULL AND NOT EXISTS
                   (SELECT 1 FROM mirror_state s, json_each(s.value) given WHERE s.key = 'mine' AND given.value = p.mirror_id)";
        Ok(self.conn.prepare_cached(sql)?.exists([id])?)
    }

    /// Writes `r` in one transaction: only the rows that differ from `saved`, and the playlists' mirror ids as `r.map` says.
    pub fn mirror_save(&mut self, saved: &mut Saved, r: &Record) -> Result<()> {
        self.mirror_save_deleting(saved, r, None).map(|_| ())
    }

    /// [`Self::mirror_save`], and deletes playlist `delete` in the same transaction (a delete chosen for every device: the
    /// record holds its intent, so the two can't come apart). Whether the playlist was there.
    pub fn mirror_save_deleting(&mut self, saved: &mut Saved, r: &Record, delete: Option<i64>) -> Result<bool> {
        let (small, parts) = rows_of(r);
        let tx = self.conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let mut deleted = false;
        {
            let mut put = tx.prepare_cached("INSERT OR REPLACE INTO mirror_state(key, value) VALUES (?1, ?2)")?;
            for (k, v) in &small {
                if saved.small.get(k) != Some(v) {
                    put.execute(params![k, v])?;
                }
            }
            let mut gone = tx.prepare_cached("DELETE FROM mirror_state WHERE key = ?1")?;
            for k in saved.small.keys().filter(|k| !small.contains_key(*k)) {
                gone.execute([k])?;
            }
            let mut put_row = tx.prepare_cached("INSERT OR REPLACE INTO mirror_rows(part, pos, value) VALUES (?1, ?2, ?3)")?;
            let mut cut = tx.prepare_cached("DELETE FROM mirror_rows WHERE part = ?1 AND pos >= ?2")?;
            for part in PARTS {
                let now = &parts[part];
                let had = saved.parts.get(part).map(Vec::as_slice).unwrap_or_default();
                for (pos, v) in now.iter().enumerate() {
                    if had.get(pos) != Some(v) {
                        put_row.execute(params![part, pos as i64, v])?;
                    }
                }
                if had.len() > now.len() {
                    cut.execute(params![part, now.len() as i64])?;
                }
            }
            if saved.map != r.map {
                // Cleared first: an id moved to another playlist must not meet itself.
                let mut clear = tx.prepare_cached("UPDATE playlists SET mirror_id = NULL WHERE mirror_id = ?1")?;
                let mut set = tx.prepare_cached("UPDATE playlists SET mirror_id = ?1 WHERE id = ?2")?;
                let current: Vec<(String, i64)> = {
                    let mut stmt = tx.prepare("SELECT mirror_id, id FROM playlists WHERE mirror_id IS NOT NULL")?;
                    stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?
                };
                for (mid, id) in &current {
                    if r.map.get(mid) != Some(id) {
                        clear.execute([mid])?;
                    }
                }
                for (mid, id) in &r.map {
                    if !current.iter().any(|(m, i)| m == mid && i == id) {
                        clear.execute([mid])?;
                        set.execute(params![mid, id])?;
                    }
                }
            }
            if let Some(id) = delete {
                deleted = tx.execute("DELETE FROM playlists WHERE id = ?1", [id])? > 0;
            }
        }
        tx.commit()?;
        saved.small = small;
        saved.parts = parts.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        saved.map = self.mirror_ids()?;
        Ok(deleted)
    }

    /// Forgets the mirror: its state, and every playlist's mirror id (the playlists stay as they are).
    pub fn mirror_clear(&mut self, saved: &mut Saved) -> Result<()> {
        let tx = self.conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        tx.execute_batch(
            "DELETE FROM mirror_state; DELETE FROM mirror_rows; UPDATE playlists SET mirror_id = NULL WHERE mirror_id IS NOT NULL;",
        )?;
        tx.commit()?;
        *saved = Saved::default();
        Ok(())
    }

    /// Whether the mirror keeps any state, and for which space.
    pub fn mirror_space(&self) -> Result<Option<String>> {
        let v: Option<String> =
            self.conn.query_row("SELECT value FROM mirror_state WHERE key = 'space'", [], |r| r.get(0)).optional()?;
        Ok(v.and_then(|v| serde_json::from_str::<Value>(&v).ok()).and_then(|v| v.as_str().map(str::to_string)))
    }
}
