//! Playlist covers on the mirror (stash-player `docs/sync-v1.md` §12), as the web player's `mirror-covers.ts`: the records this
//! computer keeps of the space's covers, how they merge, what a snapshot and an echo carry, which covers are dead, what one
//! playlist's cover needs on a run, and the JPEG check. Pure: the run (network, keys, library) is in `engine.rs`. All of it
//! passes `tests/fixtures/cover-vectors.json`.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use super::clock::Hlc;
use super::wire::{CoverIn, CoverRef, cover_json, cover_ref_of, hlc_json, read_hlc};

/// Most bytes a cover's JPEG may hold (sync-v1 §12.1): a 512 px JPEG at quality 85 is a fraction of it.
pub const MAX_COVER_BYTES: usize = 300_000;
/// How long a deleted playlist's cover is kept (sync-v1 §12.6): an edit made before the delete was read can still bring it back.
pub const DELETE_GRACE_MS: i64 = 30 * 24 * 60 * 60 * 1000;
/// Covers a space holds at most, and their stored bytes (sync-v1 §12.7).
pub const MAX_SPACE_COVERS: i64 = 300;
pub const MAX_SPACE_COVER_BYTES: i64 = 24 * 1024 * 1024;
/// How long a refused picture waits before the space's totals are looked at again (sync-v1 §12.5).
pub const FULL_RETRY_MS: i64 = 60 * 60 * 1000;
/// Dead covers kept to delete at most (oldest go first: a cover left behind only uses room).
pub const DEAD_KEPT: usize = 2_000;

/// One playlist's cover as the space holds it: the winning op's `at` and cover (`None`: removed), and the log position that set it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoverRec {
    pub at: Hlc,
    pub cover: Option<CoverRef>,
    pub seq: i64,
}

/// Per mirror id.
pub type CoverRecs = BTreeMap<String, CoverRec>;

/// What this computer last agreed with the space on, for one playlist: the record's `at`, its cover id and picture hash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoverBase {
    pub at: Hlc,
    pub cid: Option<String>,
    pub sha: Option<String>,
}

impl CoverBase {
    pub fn of(at: &Hlc, cover: Option<&CoverRef>) -> CoverBase {
        CoverBase { at: at.clone(), cid: cover.map(|c| c.cid.clone()), sha: cover.map(|c| c.sha.clone()) }
    }
}

/// What one mirrored playlist's cover needs on a run (sync-v1 §12.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// Write the space's record here (fetch and open its cover, or remove the one here); it becomes the base.
    Take,
    /// Send the cover here (upload it, or a removal when there is none) in a `plCover` op; it becomes the base once it is in.
    Send,
    /// The space's record is already what is here: it becomes the base, nothing else.
    Agree,
    None,
}

impl Decision {
    pub fn word(self) -> &'static str {
        match self {
            Decision::Take => "take",
            Decision::Send => "send",
            Decision::Agree => "agree",
            Decision::None => "none",
        }
    }
}

/// What the mirror keeps of the space's playlist covers (sync-v1 §12; the rules are in this file).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CoverState {
    /// The log position the records go to. It trails `seen` only in a record saved before covers: a run then reads the log again
    /// from here for covers alone (`catch_up`).
    pub upto: i64,
    /// The newest snapshot whose covers this computer knows: one it wrote, read with a `covers` list, or found to lack none of its
    /// records (or echoed after). A newer one is looked at once for records it lacks (the echo).
    pub snap: i64,
    /// The newest snapshot found to have no `covers` (written by a device that predates them): not read again to tell.
    pub bare: i64,
    /// This run read a snapshot without `covers` for its view: the space's records may be missing until an echo, so no cover goes
    /// this run (sync-v1 §12.5 "Hold"). Never saved: the next run starts without it.
    pub hold: bool,
    pub recs: CoverRecs,
    /// Per mirror id, the cover this computer last agreed on with the space (absent: never yet, the first sync of §12.5).
    pub base: BTreeMap<String, CoverBase>,
    /// Per mirror id, a cover uploaded (or being uploaded) whose op isn't in yet: sent with the next batch.
    pub pending: BTreeMap<String, CoverRef>,
    /// Covers no record will ever name again: deleted from the service at the end of a run (sync-v1 §12.6).
    pub dead: Vec<String>,
    /// Pictures (by hash) the service refused, and when (server-corrected): not uploaded again until the space's totals show room,
    /// looked at most once an hour (sync-v1 §12.5).
    pub full: BTreeMap<String, i64>,
}

impl CoverState {
    /// Covers to delete from the service, once each.
    pub fn add_dead(&mut self, cids: &[String]) {
        if cids.is_empty() {
            return;
        }
        for c in cids {
            if !self.dead.contains(c) {
                self.dead.push(c.clone());
            }
        }
        if self.dead.len() > DEAD_KEPT {
            let drop = self.dead.len() - DEAD_KEPT;
            self.dead.drain(..drop);
        }
    }

    /// Playlist `id`'s pending upload is done with: it went (`keep` is its id), or it never will. Then it is dead: it may have
    /// landed, and nobody else knows its id (sync-v1 §12.6).
    pub fn drop_pending(&mut self, id: &str, keep: Option<&str>) {
        let Some(p) = self.pending.remove(id) else { return };
        if Some(p.cid.as_str()) != keep {
            self.add_dead(&[p.cid]);
        }
    }

    /// As kept in the library file.
    pub fn keep(&self) -> Value {
        let rec = |r: &CoverRec| json!({ "at": hlc_json(&r.at), "cover": cover_json(&r.cover), "seq": r.seq });
        let base = |b: &CoverBase| json!({ "at": hlc_json(&b.at), "cid": b.cid, "sha": b.sha });
        json!({
            "upto": self.upto, "snap": self.snap, "bare": self.bare,
            "recs": self.recs.iter().map(|(id, r)| (id.clone(), rec(r))).collect::<serde_json::Map<_, _>>(),
            "base": self.base.iter().map(|(id, b)| (id.clone(), base(b))).collect::<serde_json::Map<_, _>>(),
            "pending": self.pending.iter().map(|(id, c)| (id.clone(), cover_json(&Some(c.clone())))).collect::<serde_json::Map<_, _>>(),
            "dead": self.dead,
            "full": self.full,
        })
    }

    /// Read back what [`Self::keep`] wrote: what can't be read is left out (a missing cover state starts at log position 0).
    pub fn kept(v: &Value) -> CoverState {
        let obj = |k: &str| v[k].as_object().cloned().unwrap_or_default();
        CoverState {
            upto: v["upto"].as_i64().unwrap_or(0),
            snap: v["snap"].as_i64().unwrap_or(0),
            bare: v["bare"].as_i64().unwrap_or(0),
            hold: false,
            recs: obj("recs")
                .iter()
                .filter_map(|(id, r)| {
                    let cover = match &r["cover"] {
                        Value::Null => None,
                        c => Some(cover_ref_of(c)?),
                    };
                    Some((id.clone(), CoverRec { at: read_hlc(Some(&r["at"]))?, cover, seq: r["seq"].as_i64()? }))
                })
                .collect(),
            base: obj("base")
                .iter()
                .filter_map(|(id, b)| {
                    Some((
                        id.clone(),
                        CoverBase {
                            at: read_hlc(Some(&b["at"]))?,
                            cid: b["cid"].as_str().map(str::to_string),
                            sha: b["sha"].as_str().map(str::to_string),
                        },
                    ))
                })
                .collect(),
            pending: obj("pending").iter().filter_map(|(id, c)| Some((id.clone(), cover_ref_of(c)?))).collect(),
            dead: v["dead"].as_array().map(|xs| xs.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default(),
            full: obj("full").iter().filter_map(|(sha, at)| Some((sha.clone(), at.as_i64()?))).collect(),
        }
    }
}

fn cid_of(x: &Option<CoverRef>) -> &str {
    x.as_ref().map_or("", |c| c.cid.as_str())
}

/// The order of two records of one playlist (sync-v1 §12.4): by `at` (§4: wall, counter, device id), then, on an equal `at`, the
/// greater cover id in plain code-unit order, a removal lowest. Equal: the same record.
pub fn compare_cover(a: (&Hlc, &Option<CoverRef>), b: (&Hlc, &Option<CoverRef>)) -> std::cmp::Ordering {
    a.0.cmp(b.0).then_with(|| cid_of(a.1).as_bytes().cmp(cid_of(b.1).as_bytes()))
}

/// Drops from `dead` every cover a record still names (a re-sent upload names its id again, with a newer `at`).
fn alive(out: &CoverRecs, mut dead: BTreeSet<String>) -> Vec<String> {
    for r in out.values() {
        if let Some(c) = &r.cover {
            dead.remove(&c.cid);
        }
    }
    dead.into_iter().collect()
}

/// `incoming` (a batch's `plCover` ops, or a snapshot's `covers`, at log position `seq`) merged into `recs`: the greater record by
/// [`compare_cover`] wins. Returns the new records and the covers now dead: one a winning record replaced, one a losing op named
/// (never one a record still names). A cover is never dead because a record is missing, nor because its playlist was deleted: a
/// snapshot without `covers` passes nothing here, and deletes are [`expire_covers`]' (sync-v1 §12.4, §12.6).
pub fn apply_covers(recs: &CoverRecs, seq: i64, incoming: &[CoverIn]) -> (CoverRecs, Vec<String>) {
    let mut out = recs.clone();
    let mut dead = BTreeSet::new();
    for x in incoming {
        let order = out.get(&x.id).map(|cur| compare_cover((&x.at, &x.cover), (&cur.at, &cur.cover)));
        match order {
            None | Some(std::cmp::Ordering::Greater) => {
                if let Some(old) = out.get(&x.id).and_then(|c| c.cover.as_ref())
                    && Some(old.cid.as_str()) != x.cover.as_ref().map(|c| c.cid.as_str())
                {
                    dead.insert(old.cid.clone());
                }
                out.insert(x.id.clone(), CoverRec { at: x.at.clone(), cover: x.cover.clone(), seq });
            }
            Some(std::cmp::Ordering::Less) => {
                if let Some(c) = &x.cover
                    && out.get(&x.id).and_then(|cur| cur.cover.as_ref()).map(|c| c.cid.as_str()) != Some(c.cid.as_str())
                {
                    dead.insert(c.cid.clone());
                }
            }
            Some(std::cmp::Ordering::Equal) => {}
        }
    }
    let dead = alive(&out, dead);
    (out, dead)
}

/// Deleted playlists' covers (sync-v1 §12.6): a record whose playlist the view holds deleted everywhere (`deleted_at`: the delete's
/// `at`, else None) keeps its cover for [`DELETE_GRACE_MS`] after the delete's wall time; at `now` (server-corrected) past that, it
/// keeps its `at` and `seq`, loses its cover, and the cover is dead.
pub fn expire_covers(recs: &CoverRecs, deleted_at: &dyn Fn(&str) -> Option<Hlc>, now: i64) -> (CoverRecs, Vec<String>) {
    let mut out = recs.clone();
    let mut dead = BTreeSet::new();
    for (id, r) in recs {
        let Some(cover) = &r.cover else { continue };
        let Some(d) = deleted_at(id) else { continue };
        if now - d.0 < DELETE_GRACE_MS {
            continue;
        }
        dead.insert(cover.cid.clone());
        out.insert(id.clone(), CoverRec { at: r.at.clone(), cover: None, seq: r.seq });
    }
    let dead = alive(&out, dead);
    (out, dead)
}

/// An op or snapshot record read back that this computer stamped itself (`at`'s device is `me`; sync-v1 §12.5 "Read back"): it was
/// sent from what the library held, so the base moves to it when it is newer, and a pending upload it names went.
pub fn read_back(base: Option<&CoverBase>, pending: Option<&CoverRef>, me: &str, x: &CoverIn) -> (Option<CoverBase>, Option<CoverRef>) {
    if x.at.2 != me {
        return (base.cloned(), pending.cloned());
    }
    let moved = match base {
        Some(b) if x.at <= b.at => b.clone(),
        _ => CoverBase::of(&x.at, x.cover.as_ref()),
    };
    let still = match (pending, &x.cover) {
        (Some(p), Some(c)) if p.cid == c.cid => None,
        _ => pending.cloned(),
    };
    (Some(moved), still)
}

/// The `covers` a snapshot written from `recs` carries (sync-v1 §12.3): every record set after `since` (playlists' `since`, §5.2),
/// removals and deleted playlists' records too. Sorted by id (the order means nothing; this keeps the bytes stable).
pub fn covers_out(recs: &CoverRecs, since: i64) -> Vec<CoverIn> {
    recs.iter().filter(|(_, r)| r.seq > since).map(|(id, r)| CoverIn { id: id.clone(), at: r.at.clone(), cover: r.cover.clone() }).collect()
}

/// The echo after a snapshot up to `upto_seq` this computer didn't write or read whole (sync-v1 §12.4): each record it should hold
/// (set at or before it, after `since`) that it lacks: every one when it has no `covers` (`in_snapshot` None), else those it holds
/// no record of or an older one. Unchanged, sorted by id.
pub fn echo_ops(recs: &CoverRecs, since: i64, upto_seq: i64, in_snapshot: Option<&[CoverIn]>) -> Vec<CoverIn> {
    let there: BTreeMap<&str, &CoverIn> = in_snapshot.unwrap_or_default().iter().map(|x| (x.id.as_str(), x)).collect();
    covers_out(recs, since)
        .into_iter()
        .filter(|x| recs[&x.id].seq <= upto_seq)
        .filter(|x| match in_snapshot {
            None => true,
            Some(_) => there.get(x.id.as_str()).is_none_or(|s| compare_cover((&s.at, &s.cover), (&x.at, &x.cover)).is_lt()),
        })
        .collect()
}

/// What one mirrored playlist's cover needs on a run (sync-v1 §12.5). `rec`: the space's record (after `since`, of a playlist not
/// deleted everywhere), or None. `base`: None before the first agreement (the first sync, and after the playlist came back from a
/// delete). `local`: the hash of the cover here, or None. `sends` / `applies`: playlists' direction. `hold`: this run read a
/// snapshot without `covers`, so nothing is sent this run.
pub fn decide_cover(
    rec: Option<(&Hlc, &Option<CoverRef>)>,
    base: Option<&CoverBase>,
    local: Option<&str>,
    sends: bool,
    applies: bool,
    hold: bool,
) -> Decision {
    let rec_cid = rec.and_then(|(_, c)| c.as_ref()).map(|c| c.cid.as_str());
    // The space's record, unless it is older than what this computer already agreed on (its own op not read back yet).
    let fresh = rec.is_some_and(|(at, _)| base.is_none_or(|b| b.at <= *at));
    if fresh && rec.and_then(|(_, c)| c.as_ref()).map(|c| c.sha.as_str()) == local {
        let (at, _) = rec.expect("fresh");
        return match base {
            Some(b) if b.cid.as_deref() == rec_cid && b.at == *at => Decision::None,
            _ => Decision::Agree,
        };
    }
    let what = match base {
        // The first sync: the space's cover wins; with a removal or nothing there, the one here goes.
        None if applies && rec_cid.is_some() => Decision::Take,
        None if sends && local.is_some() => Decision::Send,
        None => Decision::None,
        // Changed here and not sent yet: it goes, and wins (stamped when it goes).
        Some(b) if sends && local != b.sha.as_deref() => Decision::Send,
        Some(b) if applies && fresh && rec_cid != b.cid.as_deref() => Decision::Take,
        Some(_) => Decision::None,
    };
    if what == Decision::Send && hold { Decision::None } else { what }
}

/// The JPEG check of sync-v1 §12.1, step for step: the size in the first frame header (SOF0–3, 5–7, 9–11, 13–15) met walking the
/// marker segments from the start, or None when the walk meets anything else first (not FF where a marker belongs, the scan, the
/// end, a length running past the bytes, a size of 0) or runs out. Nothing is decoded and nothing after that header is looked at.
/// Returns (width, height).
pub fn jpeg_size(b: &[u8]) -> Option<(u32, u32)> {
    if b.len() < 4 || b[0] != 0xff || b[1] != 0xd8 {
        return None;
    }
    let mut i = 2usize;
    while i + 1 < b.len() {
        if b[i] != 0xff {
            return None;
        }
        while i < b.len() && b[i] == 0xff {
            i += 1; // fill bytes
        }
        if i >= b.len() {
            return None;
        }
        let m = b[i];
        i += 1;
        if m == 0x01 || (0xd0..=0xd8).contains(&m) {
            continue; // markers without a length
        }
        if m == 0xd9 || m == 0xda {
            return None; // the end, or the scan, before any frame header
        }
        if i + 1 >= b.len() {
            return None;
        }
        let len = ((b[i] as usize) << 8) | b[i + 1] as usize;
        if len < 2 || i + len > b.len() {
            return None;
        }
        if (0xc0..=0xcf).contains(&m) && m != 0xc4 && m != 0xc8 && m != 0xcc {
            if len < 7 {
                return None;
            }
            let h = ((b[i + 3] as u32) << 8) | b[i + 4] as u32;
            let w = ((b[i + 5] as u32) << 8) | b[i + 6] as u32;
            return (w >= 1 && h >= 1).then_some((w, h));
        }
        i += len;
    }
    None
}

/// The most pixels a cover may have on either side when it is taken in from another device: a hostile device's picture can
/// claim a size that exhausts memory once decoded (sent covers are 512 px).
pub const MAX_COVER_SIDE: u32 = 4096;

/// Whether a cover taken in from another device is acceptable: carried ([`carried_size`]) and no more than [`MAX_COVER_SIDE`]
/// pixels on either side.
pub fn takeable(jpeg: &[u8]) -> bool {
    carried_size(jpeg).is_some_and(|(w, h)| w <= MAX_COVER_SIDE && h <= MAX_COVER_SIDE)
}

/// Whether `jpeg` is the picture a decision was made on: the same hash and the same size.
pub fn is_the_picture(jpeg: &[u8], sha: &str, w: u32, h: u32) -> bool {
    crate::link::crypto::b64u(&crate::link::crypto::sha256(jpeg)) == sha && jpeg_size(jpeg) == Some((w, h))
}

/// Whether `jpeg` is a cover the mirror carries: within [`MAX_COVER_BYTES`] and passing [`jpeg_size`].
pub fn carried_size(jpeg: &[u8]) -> Option<(u32, u32)> {
    if jpeg.len() > MAX_COVER_BYTES { None } else { jpeg_size(jpeg) }
}
