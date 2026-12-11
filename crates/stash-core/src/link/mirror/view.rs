//! The space as this computer has read it (stash-player `docs/sync-v1.md` §5.4, §7), as the web player's `mirror-view.ts`:
//! every like, play and mirrored playlist any device put in the log. It is what a snapshot is written from and what a first
//! merge compares this computer's library with. Pure.
//!
//! Each record keeps the log position (`seq`) that last set it, so a kind turned on again (its `since` moved) leaves out what
//! the space held of it from before. Snapshot records count as written at the snapshot's `uptoSeq`.

use std::collections::{HashMap, HashSet};

use super::clock::Hlc;
use super::merge::{Follow, newest_first, play_id, playlist_hash};
use super::song::MSong;
use super::wire::{JoinMark, Kind, MirrorConfig, MirrorOp, MirrorState, StateLike, StatePl, StatePlay};
use crate::identity::SongIndex;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewLike {
    pub s: MSong,
    pub on: bool,
    pub at: Hlc,
    pub seq: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewPlay {
    pub s: MSong,
    pub played_at: i64,
    pub device: String,
    pub seq: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewPl {
    pub name: String,
    pub items: Option<Vec<MSong>>,
    pub follow: Option<Follow>,
    pub ro: bool,
    pub at: Hlc,
    pub hash: String,
    pub seq: i64,
}

/// Playlists by mirror id, in the order they first appeared (the web's object, the phone's `LinkedHashMap`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Playlists {
    order: Vec<(String, ViewPl)>,
    at: HashMap<String, usize>,
}

impl Playlists {
    pub fn get(&self, id: &str) -> Option<&ViewPl> {
        self.at.get(id).map(|i| &self.order[*i].1)
    }
    /// Sets `id`, keeping its place when it was there.
    pub fn insert(&mut self, id: &str, v: ViewPl) {
        match self.at.get(id) {
            Some(i) => self.order[*i].1 = v,
            None => {
                self.at.insert(id.to_string(), self.order.len());
                self.order.push((id.to_string(), v));
            }
        }
    }
    pub fn iter(&self) -> impl Iterator<Item = (&str, &ViewPl)> {
        self.order.iter().map(|(id, v)| (id.as_str(), v))
    }
    pub fn len(&self) -> usize {
        self.order.len()
    }
    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }
    pub fn retain(&self, keep: impl Fn(&ViewPl) -> bool) -> Playlists {
        let mut out = Playlists::default();
        for (id, v) in self.iter() {
            if keep(v) {
                out.insert(id, v.clone());
            }
        }
        out
    }
}

/// `joined`: `"<kind>|<since>|<device>"` for every `joined` mark read. `cleared_seq`: the log position of the clear that set
/// `cleared_before` (a snapshot's counts as its `uptoSeq`), for `since`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SpaceView {
    pub likes: Vec<ViewLike>,
    pub plays: Vec<ViewPlay>,
    pub cleared_before: i64,
    pub cleared_seq: i64,
    pub playlists: Playlists,
    pub joined: Vec<String>,
}

pub fn join_mark(kind: Kind, since: i64, device: &str) -> String {
    format!("{}|{}|{}", kind.wire(), since, device)
}

/// A mark read back: kind, since, device.
pub fn read_mark(m: &str) -> Option<JoinMark> {
    let mut parts = m.splitn(3, '|');
    let kind = Kind::of(parts.next()?)?;
    let since = parts.next()?.parse().ok()?;
    Some(JoinMark { kind, since, device: parts.next()?.to_string() })
}

/// One batch from `device` at log position `seq`, applied to the view. Likes: last writer wins by `at` (a like the view lacks
/// is added, tombstones too). Plays: grow-only; a clear drops the sender's plays before `before`, or with `all` every play and
/// raises the mark. Playlists: the last version in log order; a read-only one only from the phone.
pub fn apply_batch(view: &SpaceView, device: &str, seq: i64, ops: &[MirrorOp], from_phone: bool) -> SpaceView {
    let mut likes = view.likes.clone();
    let mut plays = view.plays.clone();
    let mut plays_changed = false;
    let mut cleared_before = view.cleared_before;
    let mut cleared_seq = view.cleared_seq;
    let mut playlists = view.playlists.clone();
    let mut joined = view.joined.clone();
    let mut like_idx: Option<SongIndex<usize>> = None;
    let mut play_ids: Option<HashSet<String>> = None;
    let mut new_plays: Vec<ViewPlay> = Vec::new();
    for op in ops {
        match op {
            MirrorOp::Like { s, on, at } => {
                let idx = like_idx.get_or_insert_with(|| {
                    let mut idx = SongIndex::new();
                    for (i, r) in likes.iter().enumerate() {
                        idx.add(&r.s, i);
                    }
                    idx
                });
                match idx.find(s).copied() {
                    None => {
                        idx.add(s, likes.len());
                        likes.push(ViewLike { s: s.clone(), on: *on, at: at.clone(), seq });
                    }
                    Some(i) if *at > likes[i].at => {
                        likes[i] = ViewLike { s: likes[i].s.clone(), on: *on, at: at.clone(), seq };
                    }
                    Some(_) => {}
                }
            }
            MirrorOp::Play { s, played_at } => {
                let ids = play_ids.get_or_insert_with(|| plays.iter().map(|p| play_id(&p.s, p.played_at)).collect());
                let id = play_id(s, *played_at);
                if *played_at < cleared_before || ids.contains(&id) {
                    continue;
                }
                ids.insert(id);
                new_plays.push(ViewPlay { s: s.clone(), played_at: *played_at, device: device.to_string(), seq });
            }
            MirrorOp::ClearPlays { before, all, .. } => {
                let mut every = std::mem::take(&mut plays);
                every.append(&mut new_plays);
                if *all {
                    if *before > cleared_before {
                        cleared_before = *before;
                        cleared_seq = seq;
                    }
                    every.retain(|p| p.played_at >= cleared_before);
                } else {
                    every.retain(|p| p.device != device || p.played_at >= *before);
                }
                plays = every;
                plays_changed = true;
                play_ids = None;
            }
            // Covers are not part of the view: `covers.rs` keeps them, beside it.
            MirrorOp::Cover(_) => {}
            MirrorOp::Joined { kind, since } => {
                let m = join_mark(*kind, *since, device);
                if !joined.contains(&m) {
                    joined.push(m);
                }
            }
            MirrorOp::Pl(p) => {
                if (playlists.get(&p.id).is_some_and(|c| c.ro) || p.ro) && !from_phone {
                    continue;
                }
                let hash = playlist_hash(&p.name, p.items.as_deref(), p.follow.as_ref());
                playlists.insert(
                    &p.id,
                    ViewPl { name: p.name.clone(), items: p.items.clone(), follow: p.follow.clone(), ro: p.ro, at: p.at.clone(), hash, seq },
                );
            }
        }
    }
    if !new_plays.is_empty() {
        plays.append(&mut new_plays);
        plays_changed = true;
    }
    if plays_changed {
        newest_first(&mut plays, |p| p.played_at);
    }
    SpaceView { likes, plays, cleared_before, cleared_seq, playlists, joined }
}

/// The view a snapshot gives: every record as written at `uptoSeq`.
pub fn view_from_state(st: &MirrorState) -> SpaceView {
    let mut playlists = Playlists::default();
    for p in &st.playlists {
        playlists.insert(
            &p.id,
            ViewPl {
                name: p.name.clone(),
                items: p.items.clone(),
                follow: p.follow.clone(),
                ro: p.ro,
                at: p.at.clone(),
                hash: p.hash.clone(),
                seq: st.upto_seq,
            },
        );
    }
    let mut plays: Vec<ViewPlay> = st
        .plays
        .iter()
        .map(|p| ViewPlay { s: p.s.clone(), played_at: p.played_at, device: p.device.clone(), seq: st.upto_seq })
        .collect();
    newest_first(&mut plays, |p| p.played_at);
    SpaceView {
        likes: st.likes.iter().map(|l| ViewLike { s: l.s.clone(), on: l.on, at: l.at.clone(), seq: st.upto_seq }).collect(),
        plays,
        cleared_before: st.plays_cleared_before,
        cleared_seq: if st.plays_cleared_before != 0 { st.upto_seq } else { 0 },
        playlists,
        joined: st.joined.iter().map(|j| join_mark(j.kind, j.since, &j.device)).collect(),
    }
}

/// Leaves out what the space held of each kind from before it was last turned on (`since`).
pub fn since_filter(view: &SpaceView, c: &MirrorConfig) -> SpaceView {
    let plays_since = c.plays.since;
    let clear_counts = view.cleared_seq > plays_since;
    SpaceView {
        likes: view.likes.iter().filter(|l| l.seq > c.likes.since).cloned().collect(),
        plays: view.plays.iter().filter(|p| p.seq > plays_since).cloned().collect(),
        // A clear of everyone's plays from before plays were last turned on belongs to that earlier time.
        cleared_before: if clear_counts { view.cleared_before } else { 0 },
        cleared_seq: if clear_counts { view.cleared_seq } else { 0 },
        playlists: view.playlists.retain(|p| p.seq > c.playlists.since),
        joined: view.joined.iter().filter(|m| read_mark(m).is_some_and(|j| j.since >= c.of(j.kind).since)).cloned().collect(),
    }
}

/// The snapshot of the view after log entry `upto_seq`: every record, tombstones (an unlike, a deleted playlist) however old.
pub fn state_of(view: &SpaceView, upto_seq: i64) -> MirrorState {
    MirrorState {
        upto_seq,
        covers: None,
        likes: view.likes.iter().map(|l| StateLike { s: l.s.clone(), on: l.on, at: l.at.clone() }).collect(),
        plays: view.plays.iter().map(|p| StatePlay { s: p.s.clone(), played_at: p.played_at, device: p.device.clone() }).collect(),
        plays_cleared_before: view.cleared_before,
        playlists: view
            .playlists
            .iter()
            .map(|(id, p)| StatePl {
                id: id.to_string(),
                name: p.name.clone(),
                items: p.items.clone(),
                follow: p.follow.clone(),
                ro: p.ro,
                at: p.at.clone(),
                hash: p.hash.clone(),
            })
            .collect(),
        joined: view.joined.iter().filter_map(|m| read_mark(m)).collect(),
    }
}
