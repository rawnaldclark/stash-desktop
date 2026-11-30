//! The mirror's merge rules (stash-player `docs/sync-v1.md` §6, §7), pure, as the web player's `merge.ts` and `hash.ts` and the
//! phone's `weblink/merge/`: likes a last-writer-wins set with tombstones, plays a grow-only set, playlists a three-way merge
//! against the version both edits started from, and the content hashes that name a playlist's version. All three pass
//! `tests/fixtures/sync-merge-vectors.json`.

use std::collections::HashSet;

use super::clock::{Hlc, hlc_tick};
use crate::identity::{SongIndex, SongLike, key_of, match_occurrences, same_song, text_key};
use crate::link::crypto::{b64u, sha256};

// ------------------------------------------------------------------------------------------------ likes

/// A like's state, and the `like` op's body: `on: false` is a tombstone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LikeRec<S> {
    pub s: S,
    pub on: bool,
    pub at: Hlc,
}

/// Applies remote like ops in order. An op changes the record it matches (index lookup: own key first, then the words with a
/// compatible ISRC) only when its `at` is newer; the record keeps its own song. An op that matches nothing is added, tombstones
/// too. Records keep their order; new ones follow in op order.
pub fn apply_likes<S: SongLike + Clone>(state: &[LikeRec<S>], ops: &[LikeRec<S>]) -> Vec<LikeRec<S>> {
    let mut out = state.to_vec();
    let mut idx = SongIndex::new();
    for (i, r) in out.iter().enumerate() {
        idx.add(&r.s, i);
    }
    for op in ops {
        match idx.find(&op.s).copied() {
            None => {
                idx.add(&op.s, out.len());
                out.push(op.clone());
            }
            Some(i) if op.at > out[i].at => {
                out[i].on = op.on;
                out[i].at = op.at.clone();
            }
            Some(_) => {}
        }
    }
    out
}

/// A song this device likes; `external` when only a service's Liked Songs list likes it (never on this computer).
#[derive(Debug, Clone)]
pub struct Liked<S> {
    pub s: S,
    pub external: bool,
}

/// This device's like changes since `base`, all stamped `at`: a liked song with no base record, or a base `on: false`, becomes
/// `on: true` (an external one only when it has no base record); a base `on: true` song no longer liked becomes `on: false`.
/// Likes in `liked` order, then unlikes in `base` order.
pub fn diff_likes<S: SongLike + Clone>(base: &[LikeRec<S>], liked: &[Liked<S>], at: &Hlc) -> Vec<LikeRec<S>> {
    let mut idx = SongIndex::new();
    for (i, r) in base.iter().enumerate() {
        idx.add(&r.s, i);
    }
    let mut seen = vec![false; base.len()];
    let mut ops = Vec::new();
    for l in liked {
        match idx.find(&l.s).copied() {
            None => ops.push(LikeRec { s: l.s.clone(), on: true, at: at.clone() }),
            Some(i) => {
                seen[i] = true;
                if !base[i].on && !l.external {
                    ops.push(LikeRec { s: l.s.clone(), on: true, at: at.clone() });
                }
            }
        }
    }
    for (i, r) in base.iter().enumerate() {
        if r.on && !seen[i] {
            ops.push(LikeRec { s: r.s.clone(), on: false, at: at.clone() });
        }
    }
    ops
}

// ------------------------------------------------------------------------------------------------ plays

/// A play; `origin` is set on plays that came from another device (they never go back, never feed mixes or play counts; only
/// History and Statistics show them).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayRec<S> {
    pub s: S,
    pub played_at: i64,
    pub origin: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaysState<S> {
    pub plays: Vec<PlayRec<S>>,
    pub cleared_before: i64,
}

/// `clearPlays` without `all` clears only the sender's own plays; `all` ("Clear on all your devices") every play.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlayOp<S> {
    Play { s: S, played_at: i64 },
    Clear { before: i64, at: Hlc, all: bool },
}

/// A play's identity: the song's words and when it started, so ISRC and words keys dedupe.
pub fn play_id(s: &impl SongLike, played_at: i64) -> String {
    format!("{}|{}", text_key(s.title(), s.artist()), played_at)
}

/// Newest `playedAt` first, stable.
pub fn newest_first<T>(xs: &mut [T], at: impl Fn(&T) -> i64) {
    xs.sort_by_key(|x| std::cmp::Reverse(at(x)));
}

/// Applies remote play ops in order, from device `origin`. A clear drops `origin`'s plays before `before`; with `all` every
/// play before it, and raises `cleared_before`. A play older than `cleared_before` or already present is skipped. Newest first
/// (stable: existing plays before new ones on a tie).
pub fn apply_plays<S: SongLike + Clone>(state: &PlaysState<S>, ops: &[PlayOp<S>], origin: &str) -> PlaysState<S> {
    let mut plays = state.plays.clone();
    let mut cleared_before = state.cleared_before;
    let mut ids: HashSet<String> = plays.iter().map(|p| play_id(&p.s, p.played_at)).collect();
    for op in ops {
        match op {
            PlayOp::Clear { before, all: true, .. } => {
                if *before > cleared_before {
                    cleared_before = *before;
                    plays.retain(|p| p.played_at >= cleared_before);
                }
            }
            PlayOp::Clear { before, .. } => plays.retain(|p| p.origin.as_deref() != Some(origin) || p.played_at >= *before),
            PlayOp::Play { s, played_at } => {
                let id = play_id(s, *played_at);
                if *played_at >= cleared_before && !ids.contains(&id) {
                    ids.insert(id);
                    plays.push(PlayRec { s: s.clone(), played_at: *played_at, origin: Some(origin.to_string()) });
                }
            }
        }
    }
    newest_first(&mut plays, |p| p.played_at);
    PlaysState { plays, cleared_before }
}

/// The plays base: the play ids this device last agreed on, and its clear mark.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlaysBase {
    pub ids: Vec<String>,
    pub cleared_before: i64,
}

/// This device's play changes since `base`: a clear first when its own mark moved (`all` only when the listener chose "Clear on
/// all your devices"), then its own plays (no origin, not cleared) not in the base, in `local` order.
pub fn diff_plays<S: SongLike + Clone>(base: &PlaysBase, local: &PlaysState<S>, at: &Hlc, clear_all: bool) -> Vec<PlayOp<S>> {
    let mut ops = Vec::new();
    if local.cleared_before > base.cleared_before {
        ops.push(PlayOp::Clear { before: local.cleared_before, at: at.clone(), all: clear_all });
    }
    let known: HashSet<&str> = base.ids.iter().map(String::as_str).collect();
    for p in &local.plays {
        if p.origin.is_some() || p.played_at < local.cleared_before || known.contains(play_id(&p.s, p.played_at).as_str()) {
            continue;
        }
        ops.push(PlayOp::Play { s: p.s.clone(), played_at: p.played_at });
    }
    ops
}

// ------------------------------------------------------------------------------------------------ playlists

/// A followed shared mix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Follow {
    pub id: String,
    pub version: i64,
}

/// A mirrored playlist at one point: `items: None` = deleted. `ro`: synced from a service, only the phone writes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlVersion<S> {
    pub name: String,
    pub items: Option<Vec<S>>,
    pub follow: Option<Follow>,
    pub ro: bool,
    pub at: Hlc,
}

/// A remote `pl` op as the merge reads it.
#[derive(Debug, Clone)]
pub struct PlRemote<'a, S> {
    pub v: &'a PlVersion<S>,
    /// The hash of the version the edit started from; None for a new playlist.
    pub parent: Option<&'a str>,
    pub from_phone: bool,
}

#[derive(Debug, Clone)]
pub struct PlMergeInput<'a, S> {
    /// This device is the phone (never this computer).
    pub phone: bool,
    /// The version this device last agreed on with the space.
    pub base: Option<&'a PlVersion<S>>,
    /// The hash of `base` (step 4); None runs the rules without step 4.
    pub base_hash: Option<&'a str>,
    /// The version the op's `parent` names, when this device kept it among its earlier bases.
    pub ancestor: Option<&'a PlVersion<S>>,
    /// This device's current version and its hash, or None when it doesn't have the playlist.
    pub local: Option<(&'a PlVersion<S>, &'a str)>,
    pub remote: PlRemote<'a, S>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlAction {
    /// This device's playlist becomes the remote version.
    Take,
    /// It stays as it is.
    Keep,
    /// It becomes `local` (both sides' edits).
    Merge,
}

/// `base` is the new agreed version: the remote one, except when a read-only rule ignores the op (then the old base).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlMergeResult<S> {
    pub action: PlAction,
    pub local: Option<PlVersion<S>>,
    pub base: Option<PlVersion<S>>,
}

fn same_items<S: SongLike>(a: Option<&Vec<S>>, b: Option<&Vec<S>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a.len() == b.len() && a.iter().zip(b).all(|(x, y)| same_song(x, y)),
        (None, None) => true,
        _ => false,
    }
}

/// Same content: name, follow and items (pairwise the same song).
pub fn same_version<S: SongLike>(a: &PlVersion<S>, b: &PlVersion<S>) -> bool {
    a.name == b.name && a.follow == b.follow && same_items(a.items.as_ref(), b.items.as_ref())
}

/// Name: the side that changed it from the base; both changed it: the newer `at`.
fn merge_name<S>(base: Option<&PlVersion<S>>, l: &PlVersion<S>, r: &PlVersion<S>) -> String {
    if let Some(b) = base {
        if l.name == b.name {
            return r.name.clone();
        }
        if r.name == b.name {
            return l.name.clone();
        }
    }
    if r.at > l.at { r.name.clone() } else { l.name.clone() }
}

/// Three-way merge of the songs: the side with the newer `at` (`p`) gives the order; a base song removed on either side is
/// removed; a song added on either side is kept (the same song added on both once); the other side's additions go right after
/// their nearest preceding neighbour (in that side's list) that is in the result, else at the start.
fn merge_items<S: SongLike + Clone>(base: &[S], p: &[S], s: &[S]) -> Vec<S> {
    let p_to_base = match_occurrences(base, p);
    let s_to_base = match_occurrences(base, s);
    let mut in_p = vec![false; base.len()];
    let mut in_s = vec![false; base.len()];
    for b in p_to_base.iter().flatten() {
        in_p[*b] = true;
    }
    for b in s_to_base.iter().flatten() {
        in_s[*b] = true;
    }
    // Entries are ids into `songs`; `result` orders them.
    let mut songs: Vec<S> = Vec::new();
    let mut result: Vec<usize> = Vec::new();
    let mut by_base: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
    let mut p_added: Vec<usize> = Vec::new();
    for (i, song) in p.iter().enumerate() {
        let b = p_to_base[i];
        if let Some(b) = b
            && !in_s[b]
        {
            continue; // removed on the other side
        }
        let e = songs.len();
        songs.push(song.clone());
        result.push(e);
        match b {
            Some(b) => {
                by_base.insert(b, e);
            }
            None => p_added.push(e),
        }
    }
    let s_added: Vec<usize> = (0..s.len()).filter(|i| s_to_base[*i].is_none()).collect();
    let p_added_songs: Vec<S> = p_added.iter().map(|e| songs[*e].clone()).collect();
    let s_added_songs: Vec<S> = s_added.iter().map(|i| s[*i].clone()).collect();
    let s_added_to_p = match_occurrences(&p_added_songs, &s_added_songs);
    let mut same_add: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
    for (k, si) in s_added.iter().enumerate() {
        if let Some(j) = s_added_to_p[k] {
            same_add.insert(*si, p_added[j]);
        }
    }
    let mut anchor: Option<usize> = None;
    for (i, song) in s.iter().enumerate() {
        if let Some(b) = s_to_base[i] {
            if in_p[b]
                && let Some(e) = by_base.get(&b)
            {
                anchor = Some(*e);
            }
            continue;
        }
        if let Some(same) = same_add.get(&i) {
            anchor = Some(*same);
            continue;
        }
        let e = songs.len();
        songs.push(song.clone());
        let at = anchor.and_then(|a| result.iter().position(|x| *x == a)).map_or(0, |pos| pos + 1);
        result.insert(at, e);
        anchor = Some(e);
    }
    result.into_iter().map(|e| songs[e].clone()).collect()
}

/// The `at` of this device's version of a playlist when it differs from its base: the stamp taken when it was last edited, if
/// newer than the base's; else a fresh tick at merge time. Never the base's own `at`.
pub fn local_version_at(base_at: Option<&Hlc>, edited_at: Option<&Hlc>, last: Option<&Hlc>, wall: i64, device: &str) -> Hlc {
    if let Some(e) = edited_at
        && base_at.is_none_or(|b| e > b)
    {
        return e.clone();
    }
    hlc_tick(last, wall, device)
}

/// Merges a remote `pl` op into this device's playlist (sync-v1 §7.3, its steps in order).
pub fn merge_playlist<S: SongLike + Clone>(o: &PlMergeInput<'_, S>) -> PlMergeResult<S> {
    let base = o.base;
    let r = o.remote.v;
    let parent = o.remote.parent;
    let take = || PlMergeResult { action: PlAction::Take, local: Some(r.clone()), base: Some(r.clone()) };
    let keep = |b: Option<&PlVersion<S>>| PlMergeResult {
        action: PlAction::Keep,
        local: o.local.map(|(l, _)| l.clone()),
        base: b.cloned(),
    };

    // Read-only (service-synced) playlists: only the phone writes them.
    if o.local.is_some_and(|(l, _)| l.ro) || r.ro {
        if o.phone || !o.remote.from_phone {
            return keep(base);
        }
        return take();
    }
    let Some((local, local_hash)) = o.local else {
        return take();
    };
    if parent.is_some_and(|p| p == local_hash) {
        return take();
    }
    // Step 4: an op that didn't start from the base ran concurrently with it; its merge base is the version it started from,
    // when kept; with none kept, an unchanged playlist keeps the newer `at`.
    let concurrent = parent.is_some() && o.base_hash.is_some_and(|h| !h.is_empty()) && parent != o.base_hash;
    if concurrent
        && o.ancestor.is_none()
        && let Some(b) = base
        && same_version(local, b)
    {
        return if r.at > local.at { take() } else { keep(Some(r)) };
    }
    let b = if concurrent && o.ancestor.is_some() { o.ancestor } else { base };
    if let Some(b) = b {
        if same_version(local, b) {
            return take();
        }
        if same_version(r, b) {
            return keep(Some(r));
        }
    }

    // Both changed (since the merge base).
    let l = local;
    if r.items.is_none() || l.items.is_none() {
        if r.items.is_none() && l.items.is_none() {
            return take();
        }
        return if r.at > l.at { take() } else { keep(Some(r)) };
    }
    let name = merge_name(b, l, r);
    let at = if l.at >= r.at { l.at.clone() } else { r.at.clone() };
    let merged = if l.follow.is_some() || r.follow.is_some() {
        // A followed shared mix: its songs are never merged; the follow with the higher version (same mix) or the newer edit wins.
        let r_wins = match (&l.follow, &r.follow) {
            (Some(lf), Some(rf)) if lf.id == rf.id => rf.version > lf.version || (rf.version == lf.version && r.at > l.at),
            _ => r.at > l.at,
        };
        let w = if r_wins { r } else { l };
        PlVersion { name, items: w.items.clone(), follow: w.follow.clone(), ro: false, at }
    } else {
        let r_first = r.at > l.at;
        let empty = Vec::new();
        let (li, ri) = (l.items.as_ref().unwrap_or(&empty), r.items.as_ref().unwrap_or(&empty));
        let bi = b.and_then(|b| b.items.as_ref()).unwrap_or(&empty);
        let items = if r_first { merge_items(bi, ri, li) } else { merge_items(bi, li, ri) };
        PlVersion { name, items: Some(items), follow: None, ro: false, at }
    };
    if same_version(&merged, r) {
        return take();
    }
    if same_version(&merged, l) {
        return PlMergeResult { action: PlAction::Keep, local: Some(l.clone()), base: Some(r.clone()) };
    }
    PlMergeResult { action: PlAction::Merge, local: Some(merged), base: Some(r.clone()) }
}

// ------------------------------------------------------------------------------------------------ hashes

fn field(s: &str) -> String {
    format!("{}:{}\n", s.len(), s)
}

fn h16(text: &str) -> String {
    b64u(&sha256(text.as_bytes())[..16])
}

/// `stash-pl/1\n`, then `deleted\n` for a deleted playlist, else the fields name, follow (`<id>@<version>` or empty), item
/// count and each item's words key.
pub fn playlist_hash_input<S: SongLike>(name: &str, items: Option<&[S]>, follow: Option<&Follow>) -> String {
    let Some(items) = items else {
        return "stash-pl/1\ndeleted\n".to_string();
    };
    let mut s = String::from("stash-pl/1\n");
    s += &field(name);
    s += &field(&follow.map(|f| format!("{}@{}", f.id, f.version)).unwrap_or_default());
    s += &field(&items.len().to_string());
    for i in items {
        s += &field(&text_key(i.title(), i.artist()));
    }
    s
}

/// `h_` + the first 16 bytes of SHA-256 of [`playlist_hash_input`], base64url.
pub fn playlist_hash<S: SongLike>(name: &str, items: Option<&[S]>, follow: Option<&Follow>) -> String {
    format!("h_{}", h16(&playlist_hash_input(name, items, follow)))
}

/// A version's hash.
pub fn version_hash<S: SongLike>(v: &PlVersion<S>) -> String {
    playlist_hash(&v.name, v.items.as_deref(), v.follow.as_ref())
}

/// `stash-queue/1\n`, then the fields offset, item count, each item's key, and `original` joined by commas.
pub fn queue_id_input<S: SongLike>(items: &[S], offset: i64, original: Option<&[i64]>) -> String {
    let mut s = String::from("stash-queue/1\n");
    s += &field(&offset.to_string());
    s += &field(&items.len().to_string());
    for i in items {
        s += &field(&key_of(i));
    }
    let o: Vec<String> = original.unwrap_or_default().iter().map(i64::to_string).collect();
    s + &field(&o.join(","))
}

pub fn queue_id<S: SongLike>(items: &[S], offset: i64, original: Option<&[i64]>) -> String {
    format!("q_{}", h16(&queue_id_input(items, offset, original)))
}
