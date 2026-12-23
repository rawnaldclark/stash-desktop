//! The mirror's documents on the wire (stash-player `docs/sync-v1.md` §5.2–5.4), as the web player's `mirror-wire.ts`: the
//! shared settings (`stash-mirror-config`), a batch of changes (`stash-mirror-ops`) and a snapshot (`stash-mirror-state`).
//! Readers rebuild every value they keep, refuse a newer `v` of a kind they know ([`WireError::Newer`]: "Update Stash to keep
//! syncing"), refuse another kind, skip what they can't read (an op of a type they don't know, a song without a title) and
//! ignore unknown fields. Writers send only what the contract names. All three pass `tests/fixtures/sync-mirror-vectors.json`.

use std::collections::{BTreeMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value, json};

use super::clock::Hlc;
use super::first::{MAX_PLAYLIST_NAME, cut_units};
use super::merge::{Follow, Origins};
use super::song::{MSong, safe_int, song_in, song_out};
use crate::identity::js_space;
use crate::link::crypto::gzip;

pub const CONFIG_KIND: &str = "stash-mirror-config";
pub const OPS_KIND: &str = "stash-mirror-ops";
pub const STATE_KIND: &str = "stash-mirror-state";
pub const MIRROR_V: i64 = 1;
/// Songs a mirrored playlist holds at most (sync-v1 §8).
pub const MAX_PL_ITEMS: usize = 10_000;
/// Characters of the sealed settings the sync service takes at most (sync-v1 §6.4).
const CONFIG_CHARS: usize = 64 * 1024;
/// How many of them the names of a phone's lists leave free: the phone writes the same settings back, with playlists of its own
/// added and with every name it has read before.
const CONFIG_ROOM: usize = 8 * 1024;

static MIRROR_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new("^m_[A-Za-z0-9]{16}$").expect("a valid pattern"));
static LIST_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new("^[A-Za-z0-9_-]{1,64}$").expect("a valid pattern"));
static PL_HASH: LazyLock<Regex> = LazyLock::new(|| Regex::new("^h_[A-Za-z0-9_-]{22}$").expect("a valid pattern"));
static DEVICE_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new("^[A-Za-z0-9_-]{8,64}$").expect("a valid pattern"));
static COVER_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new("^c_[A-Za-z0-9_-]{21}[AQgw]$").expect("a valid pattern"));
/// 32 bytes in strict base64url: 43 characters, the last one's unused bits zero.
static B32: LazyLock<Regex> = LazyLock::new(|| Regex::new("^[A-Za-z0-9_-]{42}[AEIMQUYcgkosw048]$").expect("a valid pattern"));
static FOLLOW_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new("^[A-Za-z0-9_-]{4,64}$").expect("a valid pattern"));

/// `m_` + 16 of `A–Z a–z 0–9`.
pub fn is_mirror_id(s: &str) -> bool {
    MIRROR_ID.is_match(s)
}

/// A cover id (sync-v1 §12.1), exactly: `c_` + 16 bytes in strict base64url (22 characters, the last one's unused bits zero).
pub fn is_cover_id(s: &str) -> bool {
    COVER_ID.is_match(s)
}

pub fn is_device_id(s: &str) -> bool {
    DEVICE_ID.is_match(s)
}

/// A document this computer can't read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WireError {
    /// Not that kind, or a value of the wrong type.
    Bad(String),
    /// A newer `v` of a kind it knows: "Update Stash to keep syncing".
    Newer(String),
}

impl std::fmt::Display for WireError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WireError::Bad(m) => write!(f, "{m}"),
            WireError::Newer(m) => write!(f, "newer format: {m}"),
        }
    }
}
impl std::error::Error for WireError {}

pub type Result<T> = std::result::Result<T, WireError>;

/// Where a kind mirrors: `ToWeb` = phone → web, `ToPhone` = web → phone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Dir {
    #[default]
    Off,
    Both,
    ToWeb,
    ToPhone,
}

impl Dir {
    pub fn wire(self) -> &'static str {
        match self {
            Dir::Off => "off",
            Dir::Both => "both",
            Dir::ToWeb => "toWeb",
            Dir::ToPhone => "toPhone",
        }
    }
    pub fn of(v: Option<&str>) -> Dir {
        match v {
            Some("both") => Dir::Both,
            Some("toWeb") => Dir::ToWeb,
            Some("toPhone") => Dir::ToPhone,
            _ => Dir::Off,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Likes,
    Plays,
    Playlists,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Likes, Kind::Plays, Kind::Playlists];
    pub fn wire(self) -> &'static str {
        match self {
            Kind::Likes => "likes",
            Kind::Plays => "plays",
            Kind::Playlists => "playlists",
        }
    }
    pub fn of(v: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.wire() == v)
    }
}

/// One kind's settings: its direction, the log head when it was last turned on (`since`) and who turned it on (`by`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct KindConfig {
    pub dir: Dir,
    pub since: i64,
    pub by: Option<String>,
}

/// `stash-mirror-config` v1 (sync-v1 §5.2): one per space, last writer wins on `at`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MirrorConfig {
    pub at: Hlc,
    pub likes: KindConfig,
    pub plays: KindConfig,
    pub playlists: KindConfig,
    /// The chosen playlists' mirror ids.
    pub ids: Vec<String>,
    /// "Mirror new playlists too".
    pub new_ones: bool,
    /// Of `ids`, the ones a computer holds as its copy of a list it took from a phone ("Bring in your music"), each with that
    /// list's id as the phone's file names it (`spotify-<id>`, `stash-mix-…`; sync-v1 §5.2). The phone that has the list
    /// itself makes no second one of the copy.
    pub from: BTreeMap<String, String>,
}

/// Whether `from` can carry this id of a phone's list: every reader skips any other.
pub fn is_list_id(id: &str) -> bool {
    LIST_ID.is_match(id)
}

/// Whose names settings that are too long lose first, by the id the phone gives the list: a saved album's (2), then a mix's (1),
/// a playlist's last (0).
fn name_rank(list: &str) -> u8 {
    let begins = |with: &[&str]| with.iter().any(|w| list.starts_with(w));
    if begins(&["spotify-album-", "youtube-MPREb", "qobuz-album-", "album-h"]) {
        2
    } else if begins(&["stash-mix-", "spotify-37i9dQZF1E", "spotify-37i9dQZEVX", "youtube-RD", "soundcloud-mix_"]) {
        1
    } else {
        0
    }
}

impl MirrorConfig {
    /// Every kind off, nothing chosen (what a space starts with, and what replaces a config nobody can open).
    pub fn off(at: Hlc) -> MirrorConfig {
        MirrorConfig {
            at,
            likes: KindConfig::default(),
            plays: KindConfig::default(),
            playlists: KindConfig::default(),
            ids: Vec::new(),
            new_ones: false,
            from: BTreeMap::new(),
        }
    }
    /// `from` without the playlists no longer chosen.
    pub fn tidy_from(&mut self) {
        if !self.from.is_empty() {
            let chosen: HashSet<&String> = self.ids.iter().collect();
            self.from.retain(|mid, _| chosen.contains(mid));
        }
    }
    /// Leaves names out of `from` until the settings are short enough for the service: some thousand lists taken from a phone name
    /// more than it takes. [`name_rank`] says which go first; of one rank those the settings named `before` stay, so that two
    /// computers don't go on putting their own in each other's place. A list whose copy isn't named can show twice on the phone.
    pub fn fit_from(&mut self, before: &BTreeMap<String, String>) {
        if self.from_fits() {
            return;
        }
        let mut names: Vec<(String, String)> = std::mem::take(&mut self.from).into_iter().collect();
        names.sort_by_key(|(mid, list)| (name_rank(list), before.get(mid) != Some(list)));
        // The first `fit` of them fit, the first `over` don't.
        let (mut fit, mut over) = (0, names.len());
        while over - fit > 1 {
            let half = (fit + over) / 2;
            self.from = names[..half].iter().cloned().collect();
            if self.from_fits() {
                fit = half;
            } else {
                over = half;
            }
        }
        self.from = names.into_iter().take(fit).collect();
    }
    /// Whether the settings leave [`CONFIG_ROOM`] once sealed (base64url of the gzip and a 16-byte tag). Measured without their
    /// stamp, another at every write: the same names fit the next time.
    fn from_fits(&self) -> bool {
        let unstamped = MirrorConfig { at: Hlc(0, 0, String::new()), ..self.clone() };
        let sealed = gzip(config_doc(&unstamped).to_string().as_bytes()).len() + 16;
        (sealed * 4).div_ceil(3) <= CONFIG_CHARS - CONFIG_ROOM
    }
    pub fn of(&self, k: Kind) -> &KindConfig {
        match k {
            Kind::Likes => &self.likes,
            Kind::Plays => &self.plays,
            Kind::Playlists => &self.playlists,
        }
    }
    pub fn of_mut(&mut self, k: Kind) -> &mut KindConfig {
        match k {
            Kind::Likes => &mut self.likes,
            Kind::Plays => &mut self.plays,
            Kind::Playlists => &mut self.playlists,
        }
    }
}

/// A `pl` op: `items: None` = deleted everywhere; `parent` the hash of the version the edit started from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlOp {
    pub id: String,
    pub at: Hlc,
    pub parent: Option<String>,
    pub name: String,
    pub items: Option<Vec<MSong>>,
    pub follow: Option<Follow>,
    pub ro: bool,
}

/// A playlist's cover as the wire has it (sync-v1 §12.2): its id, its own key, the picture's hash and the uploader's word on its
/// size (advisory: never trusted for layout or memory).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoverRef {
    pub cid: String,
    pub k: String,
    pub sha: String,
    pub w: i64,
    pub h: i64,
}

/// A `plCover` op or a snapshot's cover record (sync-v1 §12.2, §12.3): `cover` None is a removal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoverIn {
    pub id: String,
    pub at: Hlc,
    pub cover: Option<CoverRef>,
}

/// One op of a `stash-mirror-ops` batch (sync-v1 §5.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MirrorOp {
    /// `liked_on`: where it was made (sync-v1 §7.1), read and written only on a like that is on; `None` unknown.
    Like { s: MSong, on: bool, at: Hlc, liked_on: Option<Origins> },
    Play { s: MSong, played_at: i64 },
    ClearPlays { before: i64, at: Hlc, all: bool },
    Pl(PlOp),
    /// The writer joined `kind` (turned on at `since`) and everything it holds of it is in this batch or an earlier one.
    Joined { kind: Kind, since: i64 },
    /// A playlist's cover was set (a record naming a picture) or removed (`None`): a record beside the playlist (sync-v1 §12.2).
    Cover(CoverIn),
}

impl MirrorOp {
    /// The op's stamp, for the ops that carry one.
    pub fn stamp(&self) -> Option<&Hlc> {
        match self {
            MirrorOp::Like { at, .. } | MirrorOp::ClearPlays { at, .. } => Some(at),
            MirrorOp::Pl(p) => Some(&p.at),
            MirrorOp::Cover(c) => Some(&c.at),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StateLike {
    pub s: MSong,
    pub on: bool,
    pub at: Hlc,
    /// As [`MirrorOp::Like`]'s.
    pub liked_on: Option<Origins>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatePlay {
    pub s: MSong,
    pub played_at: i64,
    pub device: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatePl {
    pub id: String,
    pub name: String,
    /// None: deleted everywhere (a tombstone: never left out).
    pub items: Option<Vec<MSong>>,
    pub follow: Option<Follow>,
    pub ro: bool,
    pub at: Hlc,
    pub hash: String,
}

/// "`device` joined `kind` when it was turned on at `since`".
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct JoinMark {
    pub kind: Kind,
    pub since: i64,
    pub device: String,
}

/// `stash-mirror-state` v1 (sync-v1 §5.4): the space after log entry `upto_seq`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MirrorState {
    pub upto_seq: i64,
    /// Every playlist's cover record (sync-v1 §12.3), removals too. None: a snapshot written by a device that predates covers,
    /// which says nothing about them (never "no covers"); a writer that knows covers always writes the list, empty or not.
    pub covers: Option<Vec<CoverIn>>,
    pub likes: Vec<StateLike>,
    pub plays: Vec<StatePlay>,
    pub plays_cleared_before: i64,
    pub playlists: Vec<StatePl>,
    pub joined: Vec<JoinMark>,
}

// ------------------------------------------------------------------------------------------------ values

fn header<'a>(doc: &'a Value, kind: &str) -> Result<&'a Map<String, Value>> {
    let d = doc.as_object().filter(|d| d.get("kind").and_then(Value::as_str) == Some(kind));
    let d = d.ok_or_else(|| WireError::Bad(format!("not a {kind}")))?;
    let v = d.get("v").and_then(safe_int).filter(|v| *v >= 1).ok_or_else(|| WireError::Bad(format!("bad {kind} version")))?;
    if v > MIRROR_V {
        return Err(WireError::Newer(format!("{kind} v{v}")));
    }
    Ok(d)
}

/// An integer ≥ 0 written as a JSON number.
pub fn nat(v: Option<&Value>) -> Option<i64> {
    v.and_then(safe_int).filter(|n| *n >= 0)
}

/// `[wallMs, counter, deviceId]` checked by type (sync-v1 §1: a number written as a string is refused).
pub fn read_hlc(v: Option<&Value>) -> Option<Hlc> {
    let a = v?.as_array().filter(|a| a.len() == 3)?;
    let w = nat(a.first())?;
    let c = nat(a.get(1))?;
    let d = a[2].as_str().filter(|d| DEVICE_ID.is_match(d))?;
    Some(Hlc(w, c, d.to_string()))
}

pub fn hlc_json(h: &Hlc) -> Value {
    json!([h.0, h.1, h.2])
}

fn str_of<'a>(o: &'a Map<String, Value>, k: &str) -> Option<&'a str> {
    o.get(k).and_then(Value::as_str)
}

fn is_true(o: &Map<String, Value>, k: &str) -> bool {
    o.get(k) == Some(&Value::Bool(true))
}

/// A playlist name: JavaScript white space runs one space, trimmed, cut to 100 UTF-16 units; empty is none.
pub fn name_of(v: Option<&Value>) -> Option<String> {
    let s = v?.as_str()?;
    let mut out = String::with_capacity(s.len());
    let mut gap = false;
    for c in s.chars() {
        if js_space(c) {
            gap = true;
            continue;
        }
        if gap && !out.is_empty() {
            out.push(' ');
        }
        gap = false;
        out.push(c);
    }
    let n = cut_units(&out, MAX_PLAYLIST_NAME);
    (!n.is_empty()).then_some(n)
}

fn follow_of(v: Option<&Value>) -> Option<Follow> {
    let o = v?.as_object()?;
    let id = str_of(o, "id").filter(|i| FOLLOW_ID.is_match(i))?;
    let version = o.get("version").and_then(safe_int).filter(|v| *v >= 1)?;
    Some(Follow { id: id.to_string(), version })
}

fn follow_json(f: &Follow) -> Value {
    json!({ "id": f.id, "version": f.version })
}

// ------------------------------------------------------------------------------------------------ config

pub fn read_config(doc: &Value) -> Result<MirrorConfig> {
    let d = header(doc, CONFIG_KIND)?;
    let at = read_hlc(d.get("at")).ok_or_else(|| WireError::Bad("bad at".into()))?;
    let kind = |v: Option<&Value>| -> KindConfig {
        let Some(o) = v.and_then(Value::as_object) else {
            return KindConfig::default();
        };
        KindConfig {
            dir: Dir::of(str_of(o, "dir")),
            since: nat(o.get("since")).unwrap_or(0),
            by: str_of(o, "by").filter(|b| DEVICE_ID.is_match(b)).map(str::to_string),
        }
    };
    let pl = d.get("playlists").and_then(Value::as_object);
    let mut ids: Vec<String> = Vec::new();
    for x in pl.and_then(|p| p.get("ids")).and_then(Value::as_array).into_iter().flatten() {
        if let Some(x) = x.as_str().filter(|x| MIRROR_ID.is_match(x))
            && !ids.iter().any(|i| i == x)
        {
            ids.push(x.to_string());
        }
    }
    let from = pl
        .and_then(|p| p.get("from"))
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(mid, list)| Some((mid.clone(), list.as_str().filter(|l| is_list_id(l))?.to_string())))
        .collect();
    let mut config = MirrorConfig {
        at,
        likes: kind(d.get("likes")),
        plays: kind(d.get("plays")),
        playlists: kind(d.get("playlists")),
        ids,
        new_ones: pl.is_some_and(|p| is_true(p, "newOnes")),
        from,
    };
    config.tidy_from();
    Ok(config)
}

fn kind_json(k: &KindConfig) -> Map<String, Value> {
    let mut o = Map::new();
    o.insert("dir".into(), json!(k.dir.wire()));
    o.insert("since".into(), json!(k.since));
    if let Some(by) = &k.by {
        o.insert("by".into(), json!(by));
    }
    o
}

pub fn config_doc(c: &MirrorConfig) -> Value {
    let mut pl = kind_json(&c.playlists);
    pl.insert("ids".into(), json!(c.ids));
    pl.insert("newOnes".into(), json!(c.new_ones));
    if !c.from.is_empty() {
        pl.insert("from".into(), json!(c.from));
    }
    json!({
        "kind": CONFIG_KIND, "v": MIRROR_V, "at": hlc_json(&c.at),
        "likes": kind_json(&c.likes), "plays": kind_json(&c.plays), "playlists": pl,
    })
}

// ------------------------------------------------------------------------------------------------ ops

/// A playlist's songs: None for a delete; Err when it isn't a list (or too long); songs that don't read are left out.
fn read_items(v: Option<&Value>, now: i64) -> std::result::Result<Option<Vec<MSong>>, ()> {
    match v {
        Some(Value::Null) => Ok(None),
        Some(Value::Array(a)) if a.len() <= MAX_PL_ITEMS => Ok(Some(a.iter().filter_map(|x| song_in(x, now)).collect())),
        _ => Err(()),
    }
}

/// A cover as the wire has it (sync-v1 §12.2): every field there and well formed, else None (the op or record is skipped).
pub fn cover_ref_of(v: &Value) -> Option<CoverRef> {
    let o = v.as_object()?;
    let cid = str_of(o, "cid").filter(|c| COVER_ID.is_match(c))?;
    let k = str_of(o, "k").filter(|c| B32.is_match(c))?;
    let sha = str_of(o, "sha").filter(|c| B32.is_match(c))?;
    let pixels = |key: &str| o.get(key).and_then(safe_int).filter(|n| (1..=65_535).contains(n));
    Some(CoverRef { cid: cid.to_string(), k: k.to_string(), sha: sha.to_string(), w: pixels("w")?, h: pixels("h")? })
}

/// A `plCover` op or a snapshot's record: `cover` must be there, null or a well-formed cover.
pub fn cover_in_of(o: &Map<String, Value>) -> Option<CoverIn> {
    let at = read_hlc(o.get("at"))?;
    let id = str_of(o, "id").filter(|i| MIRROR_ID.is_match(i))?;
    match o.get("cover")? {
        Value::Null => Some(CoverIn { id: id.to_string(), at, cover: None }),
        c => Some(CoverIn { id: id.to_string(), at, cover: Some(cover_ref_of(c)?) }),
    }
}

pub fn cover_ref_json(c: &CoverRef) -> Value {
    json!({ "cid": c.cid, "k": c.k, "sha": c.sha, "w": c.w, "h": c.h })
}

pub fn cover_json(c: &Option<CoverRef>) -> Value {
    c.as_ref().map_or(Value::Null, cover_ref_json)
}

/// A like's `likedOn` as read (sync-v1 §7.1 rule 2: [`Origins::read`]), only on one that is on (ignored on an unlike).
pub fn liked_on_in(o: &Map<String, Value>, on: bool) -> Option<Origins> {
    if on { Origins::read(o.get("likedOn")) } else { None }
}

/// Writes a like's `likedOn` (rule 3): when it is known, `[]` too, and only on one that is on.
pub fn liked_on_out(r: &mut Value, on: bool, liked_on: Option<Origins>) {
    if on && let Some(o) = liked_on {
        r["likedOn"] = o.json();
    }
}

fn read_op(v: &Value, now: i64) -> Option<MirrorOp> {
    let o = v.as_object()?;
    match str_of(o, "t")? {
        "like" => {
            let s = song_in(o.get("s")?, now)?;
            let at = read_hlc(o.get("at"))?;
            let on = o.get("on")?.as_bool()?;
            let liked_on = liked_on_in(o, on);
            Some(MirrorOp::Like { s, on, at, liked_on })
        }
        "play" => {
            let s = song_in(o.get("s")?, now)?;
            let played_at = nat(o.get("playedAt")).filter(|p| *p > 0)?;
            Some(MirrorOp::Play { s, played_at })
        }
        "clearPlays" => {
            let at = read_hlc(o.get("at"))?;
            let before = nat(o.get("before"))?;
            Some(MirrorOp::ClearPlays { before, at, all: is_true(o, "all") })
        }
        "pl" => {
            let at = read_hlc(o.get("at"));
            let name = name_of(o.get("name"));
            let items = read_items(o.get("items"), now).ok()?;
            let id = str_of(o, "id").filter(|i| MIRROR_ID.is_match(i))?;
            let at = at?;
            if items.is_some() && name.is_none() {
                return None;
            }
            let parent = str_of(o, "parent").filter(|p| PL_HASH.is_match(p)).map(str::to_string);
            Some(MirrorOp::Pl(PlOp {
                id: id.to_string(),
                at,
                parent,
                name: name.unwrap_or_default(),
                items,
                follow: follow_of(o.get("follow")),
                ro: is_true(o, "ro"),
            }))
        }
        "plCover" => cover_in_of(o).map(MirrorOp::Cover),
        "joined" => {
            let kind = Kind::of(str_of(o, "kind")?)?;
            let since = nat(o.get("since"))?;
            Some(MirrorOp::Joined { kind, since })
        }
        _ => None, // an op this computer doesn't know: skipped (sync-v1 §5.3)
    }
}

/// `stash-mirror-ops` v1: the writing device and the ops this computer can read.
pub fn read_ops(doc: &Value, now: i64) -> Result<(String, Vec<MirrorOp>)> {
    let d = header(doc, OPS_KIND)?;
    let device = str_of(d, "device").filter(|x| DEVICE_ID.is_match(x)).ok_or_else(|| WireError::Bad("bad device".into()))?;
    let ops = d.get("ops").and_then(Value::as_array).ok_or_else(|| WireError::Bad("bad ops".into()))?;
    Ok((device.to_string(), ops.iter().filter_map(|o| read_op(o, now)).collect()))
}

fn items_json(items: &Option<Vec<MSong>>) -> Value {
    items.as_ref().map_or(Value::Null, |i| Value::Array(i.iter().map(song_out).collect()))
}

pub fn op_json(o: &MirrorOp) -> Value {
    match o {
        MirrorOp::Like { s, on, at, liked_on } => {
            let mut r = json!({ "t": "like", "s": song_out(s), "on": on, "at": hlc_json(at) });
            liked_on_out(&mut r, *on, *liked_on);
            r
        }
        MirrorOp::Play { s, played_at } => json!({ "t": "play", "s": song_out(s), "playedAt": played_at }),
        MirrorOp::ClearPlays { before, at, all } => {
            let mut r = json!({ "t": "clearPlays", "before": before, "at": hlc_json(at) });
            if *all {
                r["all"] = Value::Bool(true);
            }
            r
        }
        MirrorOp::Pl(p) => {
            let mut r = json!({
                "t": "pl", "id": p.id, "at": hlc_json(&p.at), "parent": p.parent, "name": p.name, "items": items_json(&p.items),
            });
            if let Some(f) = &p.follow {
                r["follow"] = follow_json(f);
            }
            if p.ro {
                r["ro"] = Value::Bool(true);
            }
            r
        }
        MirrorOp::Joined { kind, since } => json!({ "t": "joined", "kind": kind.wire(), "since": since }),
        MirrorOp::Cover(c) => json!({ "t": "plCover", "id": c.id, "at": hlc_json(&c.at), "cover": cover_json(&c.cover) }),
    }
}

pub fn ops_doc(device: &str, ops: &[MirrorOp]) -> Value {
    json!({ "kind": OPS_KIND, "v": MIRROR_V, "device": device, "ops": ops.iter().map(op_json).collect::<Vec<_>>() })
}

// ------------------------------------------------------------------------------------------------ snapshot

pub fn read_state(doc: &Value, now: i64) -> Result<MirrorState> {
    let d = header(doc, STATE_KIND)?;
    let upto_seq = nat(d.get("uptoSeq")).ok_or_else(|| WireError::Bad("bad uptoSeq".into()))?;
    let list = |k: &str| d.get(k).and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    let mut st = MirrorState { upto_seq, plays_cleared_before: nat(d.get("playsClearedBefore")).unwrap_or(0), ..MirrorState::default() };
    for x in list("joined") {
        let Some(o) = x.as_object() else { continue };
        if let (Some(kind), Some(since), Some(device)) = (
            str_of(o, "kind").and_then(Kind::of),
            nat(o.get("since")),
            str_of(o, "device").filter(|x| DEVICE_ID.is_match(x)),
        ) {
            st.joined.push(JoinMark { kind, since, device: device.to_string() });
        }
    }
    for x in list("likes") {
        let Some(o) = x.as_object() else { continue };
        if let (Some(s), Some(at), Some(on)) =
            (o.get("s").and_then(|s| song_in(s, now)), read_hlc(o.get("at")), o.get("on").and_then(Value::as_bool))
        {
            st.likes.push(StateLike { s, on, at, liked_on: liked_on_in(o, on) });
        }
    }
    for x in list("plays") {
        let Some(o) = x.as_object() else { continue };
        if let (Some(s), Some(played_at), Some(device)) = (
            o.get("s").and_then(|s| song_in(s, now)),
            nat(o.get("playedAt")).filter(|p| *p > 0),
            str_of(o, "device").filter(|x| DEVICE_ID.is_match(x)),
        ) {
            st.plays.push(StatePlay { s, played_at, device: device.to_string() });
        }
    }
    let mut seen = std::collections::HashSet::new();
    for x in list("playlists") {
        let Some(o) = x.as_object() else { continue };
        let Some(id) = str_of(o, "id").filter(|i| MIRROR_ID.is_match(i) && !seen.contains(*i)) else { continue };
        let at = read_hlc(o.get("at"));
        let Ok(items) = read_items(o.get("items"), now) else { continue };
        let name = name_of(o.get("name"));
        let hash = str_of(o, "hash").filter(|h| PL_HASH.is_match(h));
        let (Some(at), Some(hash)) = (at, hash) else { continue };
        if items.is_some() && name.is_none() {
            continue;
        }
        seen.insert(id.to_string());
        st.playlists.push(StatePl {
            id: id.to_string(),
            name: name.unwrap_or_default(),
            items,
            follow: follow_of(o.get("follow")),
            ro: is_true(o, "ro"),
            at,
            hash: hash.to_string(),
        });
    }
    // Covers (sync-v1 §12.3): one record per id; should a writer repeat one, the greater by §12.4's order stands (`at`, then the
    // greater cover id, a removal lowest). A list that isn't an array reads as no key.
    if let Some(list) = d.get("covers").and_then(Value::as_array) {
        let mut by: std::collections::BTreeMap<String, CoverIn> = std::collections::BTreeMap::new();
        let cid = |x: &CoverIn| x.cover.as_ref().map(|c| c.cid.clone()).unwrap_or_default();
        for x in list {
            let Some(r) = x.as_object().and_then(cover_in_of) else { continue };
            let wins = by.get(&r.id).is_none_or(|cur| r.at > cur.at || (r.at == cur.at && cid(&r) > cid(cur)));
            if wins {
                by.insert(r.id.clone(), r);
            }
        }
        st.covers = Some(by.into_values().collect());
    }
    Ok(st)
}

pub fn state_doc(st: &MirrorState) -> Value {
    let likes: Vec<Value> = st
        .likes
        .iter()
        .map(|l| {
            let mut r = json!({ "s": song_out(&l.s), "on": l.on, "at": hlc_json(&l.at) });
            liked_on_out(&mut r, l.on, l.liked_on);
            r
        })
        .collect();
    let plays: Vec<Value> =
        st.plays.iter().map(|p| json!({ "s": song_out(&p.s), "playedAt": p.played_at, "device": p.device })).collect();
    let playlists: Vec<Value> = st
        .playlists
        .iter()
        .map(|p| {
            let mut r = json!({ "id": p.id, "name": p.name, "items": items_json(&p.items), "at": hlc_json(&p.at), "hash": p.hash });
            if let Some(f) = &p.follow {
                r["follow"] = follow_json(f);
            }
            if p.ro {
                r["ro"] = Value::Bool(true);
            }
            r
        })
        .collect();
    let joined: Vec<Value> =
        st.joined.iter().map(|j| json!({ "kind": j.kind.wire(), "since": j.since, "device": j.device })).collect();
    let mut doc = json!({
        "kind": STATE_KIND, "v": MIRROR_V, "uptoSeq": st.upto_seq, "likes": likes, "plays": plays,
        "playsClearedBefore": st.plays_cleared_before, "playlists": playlists, "joined": joined,
    });
    if let Some(covers) = &st.covers {
        doc["covers"] = Value::Array(
            covers.iter().map(|x| json!({ "id": x.id, "at": hlc_json(&x.at), "cover": cover_json(&x.cover) })).collect(),
        );
    }
    doc
}
