//! The covers' part of a run (stash-player `docs/sync-v1.md` §12.4, §12.5, §12.6): what the pull keeps of them (a batch's `plCover`
//! ops, a snapshot's `covers`, the catch-up of a record saved before covers), what one run decides for each playlist (take, send,
//! agree), the upload, the echo, and the dead covers' deletion. The web's `mirror.ts` (its covers section) step for step; the rules
//! themselves are `covers.rs`'.
//!
//! A cover problem never stops or stalls a run: every step here is fenced, so a failure other than "a key to settle" or "this
//! device was removed" ends that step alone (the cover waits for a later run) and likes, plays and playlists go on.

use std::collections::{BTreeMap, HashSet};

use super::*;
use crate::link::crypto::{b64u, mint_cover_id, open_cover, random_bytes, seal_cover, sha256, unb64};

use super::super::covers::{
    CoverBase, CoverRec, Decision, FULL_RETRY_MS, MAX_SPACE_COVER_BYTES, MAX_SPACE_COVERS, apply_covers, carried_size, covers_out,
    decide_cover, echo_ops, expire_covers, read_back,
};
use super::super::wire::{CoverIn, CoverRef};

/// Whether `stop` ends the whole run even where covers are concerned: a key to settle, or this device removed. Anything else
/// (offline, a `5xx`, a refusal, a library that is busy) only ends the cover step it came from.
pub(super) fn stops(stop: &Stop) -> bool {
    match stop {
        Stop::Settle => true,
        Stop::Api(r) => matches!(r.code.as_str(), "revoked" | "rotation_due" | "epoch"),
        _ => false,
    }
}

/// What an upload came to.
enum Upload {
    /// In the space (or it was already: `409 exists`): this is its record.
    Done(CoverRef),
    /// Refused (a full space, a size, a route the service lacks, any other `4xx`): this picture waits an hour and for room.
    Wait,
    /// Any other failure (a `5xx`, the network): this cover waits for the next run.
    Skip,
}

/// A cover here: its hash and size.
type Local = Option<(String, u32, u32)>;

impl<H: Host> Run<'_, H> {
    // -------------------------------------------------------------------------------------------- what the pull keeps

    /// The space's cover record of `id` as it counts here: after playlists' `since`, and none for a playlist deleted everywhere.
    fn cover_rec(&self, id: &str) -> Option<CoverRec> {
        let x = self.r.covers.recs.get(id)?;
        let deleted = self.r.view.playlists.get(id).is_some_and(|v| v.items.is_none());
        (x.seq > self.cfg.playlists.since && !deleted).then(|| x.clone())
    }

    /// Covers read (a batch's ops, a snapshot's records) at log position `seq`: own ones read back, then merged (§12.4, §12.5).
    pub(super) fn take_in_covers(&mut self, seq: i64, incoming: &[CoverIn]) {
        let me = self.me().to_string();
        let cv = &mut self.r.covers;
        for x in incoming {
            let (base, pending) = read_back(cv.base.get(&x.id), cv.pending.get(&x.id), &me, x);
            if let Some(b) = base {
                cv.base.insert(x.id.clone(), b);
            }
            match pending {
                Some(p) => cv.pending.insert(x.id.clone(), p),
                None => cv.pending.remove(&x.id),
            };
        }
        let (recs, dead) = apply_covers(&cv.recs, seq, incoming);
        cv.recs = recs;
        cv.add_dead(&dead);
    }

    /// A batch's covers, at `seq`: its `plCover` ops read back (this computer's own) and merged into the records. A playlist
    /// deleted everywhere keeps its record (`expire_covers` drops it later). The library follows in [`Self::reconcile_covers`].
    pub(super) fn cover_ops(&mut self, seq: i64, ops: &[MirrorOp]) {
        let incoming: Vec<CoverIn> = ops
            .iter()
            .filter_map(|o| match o {
                MirrorOp::Cover(c) => Some(c.clone()),
                _ => None,
            })
            .collect();
        if !incoming.is_empty() {
            self.take_in_covers(seq, &incoming);
        }
    }

    /// A snapshot's covers: merged into the records, never replacing them. One without `covers` says nothing (§12.4): the records
    /// it may have dropped come back only with an echo, so this run sends no cover (`hold`).
    pub(super) fn snapshot_covers(&mut self, st: &MirrorState) {
        match &st.covers {
            Some(list) => {
                self.take_in_covers(st.upto_seq, list);
                self.r.covers.snap = self.r.covers.snap.max(st.upto_seq);
            }
            None => {
                self.r.covers.bare = self.r.covers.bare.max(st.upto_seq);
                self.r.covers.hold = true;
            }
        }
    }

    /// Playlists that were deleted everywhere in the view before and are not any more (an edit newer than the delete won, §7.3):
    /// their cover base goes, so the run decides as on a first sync (§12.6).
    pub(super) fn come_back(&mut self, was_deleted: &[String]) {
        for id in was_deleted {
            if self.r.view.playlists.get(id).is_some_and(|v| v.items.is_some()) {
                self.r.covers.base.remove(id);
            }
        }
    }

    /// The space's snapshot, read and opened; None when it is under a key this computer never held.
    fn fetch_snapshot(&mut self, meta: &Value) -> R<Option<MirrorState>> {
        let upto = meta["uptoSeq"].as_i64().unwrap_or(0);
        let parts = meta["parts"].as_i64().unwrap_or(0).max(0) as usize;
        let epoch = meta["epoch"].as_i64().unwrap_or(-1);
        let mut envs = Vec::with_capacity(parts);
        for i in 0..parts {
            let (_, part) = self.call("GET", &format!("/spaces/{}/snapshot/{i}", self.sid()), None, None)?;
            if part["uptoSeq"].as_i64() != Some(upto) {
                return Err(Stop::Offline(UNFINISHED.into())); // replaced while reading: the next run reads the new one
            }
            envs.push(serde_json::from_value::<Envelope>(part["env"].clone()).map_err(|_| Stop::Bad("bad snapshot part".into()))?);
        }
        let Some(key) = self.key_or_settle(epoch)? else { return Ok(None) };
        let doc = open_parts(&key, self.sid(), |i, n| place::snapshot(upto, i, n), &envs).map_err(|e| Stop::Bad(e.to_string()))?;
        let st = match read_state(&doc, self.wall()) {
            Ok(st) => st,
            Err(WireError::Newer(_)) => return Err(Stop::Newer),
            Err(WireError::Bad(why)) => return Err(Stop::Bad(why)),
        };
        if st.upto_seq != upto {
            return Err(Stop::Offline(UNFINISHED.into()));
        }
        Ok(Some(st))
    }

    /// The covers of the log this computer read without keeping them (a record saved before covers): the log from `covers.upto`
    /// to `seen` again, for `plCover` ops alone, through the snapshot when the log was compacted meanwhile. What can't be read
    /// again (a key this computer no longer holds, a batch or snapshot that won't open or read) stays unknown: that never makes a
    /// cover dead. Saved after each page. It never stops the run (§12.4): on a failure other than a key to settle or a removal,
    /// the catch-up waits for the next run where it got to, and this run sends no cover (`hold`).
    pub(super) fn catch_up_covers(&mut self) -> R<()> {
        match self.catch_up_pages() {
            Ok(()) => Ok(()),
            Err(stop) if stops(&stop) => Err(stop),
            Err(_) => {
                self.r.covers.hold = true; // records may be missing here: no cover goes this run
                Ok(())
            }
        }
    }

    fn catch_up_pages(&mut self) -> R<()> {
        for _ in 0..LOG_PAGES {
            if self.r.covers.upto >= self.r.seen {
                break;
            }
            let path = format!("/spaces/{}/log/after/{}", self.sid(), self.r.covers.upto);
            let page = match self.call("GET", &path, None, None) {
                Ok((_, page)) => page,
                Err(Stop::Api(r)) if r.code == "snapshot" => {
                    self.info = self.space()?;
                    let meta = self.info["snapshot"].clone();
                    if meta["parts"].as_i64().unwrap_or(0) < 1 {
                        return Err(Stop::Api(r));
                    }
                    self.catch_up_snapshot(&meta)?;
                    self.save()?;
                    continue;
                }
                Err(e) => return Err(e),
            };
            let entries = page["entries"].as_array().cloned().unwrap_or_default();
            for x in &entries {
                let (Some(seq), Some(device), Some(server_at), Ok(env)) =
                    (x["seq"].as_i64(), x["device"].as_str(), x["serverAt"].as_i64(), serde_json::from_value::<Envelope>(x["env"].clone()))
                else {
                    continue;
                };
                if seq <= self.r.covers.upto {
                    continue;
                }
                if seq > self.r.seen {
                    break;
                }
                match self.data_key(env.e) {
                    None => self.r.covers.hold = true, // passed over: what it holds stays unknown
                    Some(key) => match open(&key, self.sid(), place::LOG, &env).ok().and_then(|doc| read_ops(&doc, self.wall()).ok()) {
                        Some((who, ops)) => {
                            if who == device {
                                let ops: Vec<MirrorOp> =
                                    ops.into_iter().filter(|op| op.stamp().is_none_or(|s| !from_the_future(s, server_at))).collect();
                                self.cover_ops(seq, &ops);
                            }
                        }
                        None => self.r.covers.hold = true,
                    },
                }
                self.r.covers.upto = seq;
            }
            self.save()?;
            if page["more"].as_bool() != Some(true) || entries.is_empty() {
                break;
            }
        }
        self.r.covers.upto = self.r.covers.upto.max(self.r.seen);
        Ok(())
    }

    /// A snapshot read for its covers alone (`catch_up_pages`). One that won't open or read (a changed byte, a newer format), or is
    /// under a key this computer never held, is passed over: what it holds stays unknown, so this run sends no cover.
    fn catch_up_snapshot(&mut self, meta: &Value) -> R<()> {
        let upto = meta["uptoSeq"].as_i64().unwrap_or(0);
        match self.fetch_snapshot(meta) {
            Ok(Some(st)) => self.snapshot_covers(&st),
            Ok(None) => self.r.covers.hold = true,
            Err(Stop::Bad(_) | Stop::Newer) => {
                self.r.covers.snap = self.r.covers.snap.max(upto);
                self.r.covers.hold = true;
            }
            Err(e) => return Err(e),
        }
        self.r.covers.upto = self.r.covers.upto.max(upto);
        Ok(())
    }

    // -------------------------------------------------------------------------------------------- what a run decides

    /// The chosen playlists held here whose covers mirror: playlists on and joined. (Read-only ones too, as the web: a cover isn't
    /// their songs; this computer holds none yet.) Mirror id, playlist, and the cover held here.
    fn cover_playlists(&mut self) -> R<Vec<(String, i64, Local)>> {
        if self.cfg.playlists.dir == Dir::Off || !self.joined_now(Kind::Playlists) {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for (mid, pid) in self.r.map.clone() {
            if !self.cfg.ids.contains(&mid) || self.r.let_go.contains(&mid) {
                continue;
            }
            if let Some(local) = self.lib(|l| l.playlist_cover_state(pid))? {
                out.push((mid, pid, local));
            }
        }
        Ok(out)
    }

    /// [`decide_cover`] for one held mirrored playlist.
    fn cover_decision(&self, mid: &str, local: &Local) -> (Decision, Option<CoverRec>) {
        let rec = self.cover_rec(mid);
        let d = decide_cover(
            rec.as_ref().map(|r| (&r.at, &r.cover)),
            self.r.covers.base.get(mid),
            local.as_ref().map(|(sha, _, _)| sha.as_str()),
            sends(self.cfg.playlists.dir),
            applies(self.cfg.playlists.dir),
            self.r.covers.hold,
        );
        (d, rec)
    }

    /// The space's covers written here where they are newer (or this is the first sync and the space has one), and agreed on where
    /// they are already here; first, deleted playlists' covers past their grace are dropped (§12.6). Each base moves only once the
    /// library holds the cover. Fenced: only a key to settle or a removal stops the run.
    pub(super) fn reconcile_covers(&mut self) -> R<()> {
        match self.reconcile_inner() {
            Err(stop) if !stops(&stop) => Ok(()),
            other => other,
        }
    }

    fn reconcile_inner(&mut self) -> R<()> {
        let now = self.wall();
        let view = self.r.view.clone();
        let (recs, dead) = expire_covers(&self.r.covers.recs, &|id| view.playlists.get(id).filter(|v| v.items.is_none()).map(|v| v.at.clone()), now);
        self.r.covers.recs = recs;
        self.r.covers.add_dead(&dead);
        for (mid, pid, local) in self.cover_playlists()? {
            let (what, rec) = self.cover_decision(&mid, &local);
            if let Some(rec) = rec
                && (what == Decision::Agree || (what == Decision::Take && self.take_cover(pid, &rec)?))
            {
                self.r.covers.base.insert(mid.clone(), CoverBase::of(&rec.at, rec.cover.as_ref()));
                // In step with the space: nothing of this computer's waits to go.
                self.r.covers.drop_pending(&mid, rec.cover.as_ref().map(|c| c.cid.as_str()));
            }
            // An upload whose picture isn't here any more (changed, removed, or replaced by the space's) never goes.
            if let Some(pending) = self.r.covers.pending.get(&mid).cloned() {
                let now_local = self.lib(|l| l.playlist_cover_info(pid))?;
                if now_local.is_none_or(|(sha, _, _)| sha != pending.sha) {
                    self.r.covers.drop_pending(&mid, None);
                }
            }
        }
        Ok(())
    }

    /// Writes the record's cover here: fetched, opened with its key, checked against its hash and size, and set; or removed. False
    /// when it can't be had: gone from the service, or not the picture its record names (not asked for again until this program
    /// starts again), or any other failure (asked again next run). The base stays; the rest of the run goes on. Not an edit.
    fn take_cover(&mut self, pid: i64, rec: &CoverRec) -> R<bool> {
        let Some(c) = &rec.cover else {
            if self.lib(|l| l.remove_playlist_cover(pid))? {
                self.h.wrote();
            }
            return Ok(true);
        };
        if self.missing.contains(&c.cid) {
            return Ok(false);
        }
        let path = format!("/spaces/{}/covers/{}", self.sid(), c.cid);
        let body = match self.call("GET", &path, None, None) {
            Ok((_, body)) => body,
            Err(Stop::Api(r)) if r.code == "not_found" => {
                self.missing.insert(c.cid.clone());
                return Ok(false);
            }
            Err(e) if stops(&e) => return Err(e),
            Err(_) => return Ok(false),
        };
        let jpeg = serde_json::from_value::<Envelope>(body["env"].clone())
            .ok()
            .and_then(|env| open_cover(&unb64(&c.k).ok()?, self.sid(), &c.cid, &env).ok())
            .filter(|j| b64u(&sha256(j)) == c.sha && carried_size(j).is_some());
        let Some(jpeg) = jpeg else {
            self.missing.insert(c.cid.clone());
            return Ok(false);
        };
        match self.lib(|l| l.set_playlist_cover(pid, &jpeg)) {
            Ok(CoverSet::Set { changed, .. }) => {
                if changed {
                    self.h.wrote();
                }
                Ok(true)
            }
            Ok(CoverSet::NoPlaylist) => Ok(false),
            Ok(CoverSet::NotCarried) => {
                self.missing.insert(c.cid.clone());
                Ok(false)
            }
            Err(_) => Ok(false),
        }
    }

    // -------------------------------------------------------------------------------------------- what a run sends

    /// Uploads the cover here for mirrored playlist `mid` (§12.5), first under a new id and key kept in `pending` (saved before the
    /// upload, so a run cut short after it still knows it). The same picture again takes the pending one: its upload landed when
    /// the service answers `409 exists` (only this computer had its id).
    fn upload_cover(&mut self, mid: &str, jpeg: &[u8], sha: &str, w: u32, h: u32) -> R<Upload> {
        if let Some(p) = self.r.covers.pending.get(mid).cloned()
            && p.sha != sha
        {
            self.r.covers.add_dead(&[p.cid]); // a picture that never went: nobody names it
            self.r.covers.pending.remove(mid);
        }
        let reference = match self.r.covers.pending.get(mid) {
            Some(p) => p.clone(),
            None => {
                let r = CoverRef { cid: mint_cover_id(), k: b64u(&random_bytes(32)), sha: sha.to_string(), w: w as i64, h: h as i64 };
                self.r.covers.pending.insert(mid.to_string(), r.clone());
                self.save()?;
                r
            }
        };
        let Ok(key) = unb64(&reference.k) else { return Ok(Upload::Skip) };
        let Ok(env) = seal_cover(&key, self.sid(), &reference.cid, jpeg) else { return Ok(Upload::Skip) };
        let path = format!("/spaces/{}/covers/{}", self.sid(), reference.cid);
        match self.call("PUT", &path, Some(&json!({ "env": env })), None) {
            Ok(_) => Ok(Upload::Done(reference)),
            Err(Stop::Api(r)) if r.code == "exists" => Ok(Upload::Done(reference)),
            Err(e) if stops(&e) => Err(e),
            Err(Stop::Api(r)) if matches!(r.code.as_str(), "covers_full" | "too_large") => {
                self.r.covers.pending.remove(mid); // checked after its id: nothing is stored under it
                Ok(Upload::Wait)
            }
            // Kept pending: an earlier try of it may have landed (its answer lost); a later one says so with `409 exists`.
            Err(Stop::Api(r)) if (400..500).contains(&r.status) => Ok(Upload::Wait),
            Err(_) => Ok(Upload::Skip),
        }
    }

    /// Whether the space has room for a cover of `jpeg_bytes` (§12.7), from its totals (`GET …/covers`, a read; asked at most once
    /// a run: `room` keeps the answer). False when it can't tell.
    fn cover_room(&mut self, room: &mut Option<Option<(i64, i64)>>, jpeg_bytes: usize) -> bool {
        if room.is_none() {
            let asked = self.call("GET", &format!("/spaces/{}/covers", self.sid()), None, None).ok();
            *room = Some(asked.and_then(|(_, b)| Some((b["count"].as_i64()?, b["bytes"].as_i64()?))));
        }
        // The envelope as stored: `{"e":0,"n":…,"c":…}` with the 16-byte tag, in base64url.
        let size = (((jpeg_bytes + 16) * 4).div_ceil(3) + 40) as i64;
        room.flatten().is_some_and(|(count, bytes)| count < MAX_SPACE_COVERS && bytes + size <= MAX_SPACE_COVER_BYTES)
    }

    /// The covers a push sends (§12.5): one changed here goes, uploaded first (a batch that fails leaves an upload the next run
    /// sends). A refused picture waits until the space's totals show room; a failed upload waits for the next run. Then the echo
    /// (§12.4). The ops, the bases the batch's landing moves, and the snapshot position an echo covers (0: none). Fenced.
    pub(super) fn push_covers(&mut self, at: &Hlc) -> R<(Vec<MirrorOp>, BTreeMap<String, CoverBase>, i64)> {
        let mut ops = Vec::new();
        let mut bases = BTreeMap::new();
        let mut echoed = 0;
        match self.push_covers_inner(at, &mut ops, &mut bases, &mut echoed) {
            Ok(()) => Ok((ops, bases, echoed)),
            Err(stop) if stops(&stop) => Err(stop),
            // What was ready before the failure still goes; the rest waits for the next run.
            Err(_) => Ok((ops, bases, echoed)),
        }
    }

    fn push_covers_inner(&mut self, at: &Hlc, ops: &mut Vec<MirrorOp>, bases: &mut BTreeMap<String, CoverBase>, echoed: &mut i64) -> R<()> {
        if sends(self.cfg.playlists.dir) {
            let mut room: Option<Option<(i64, i64)>> = None;
            let mut shas: HashSet<String> = HashSet::new();
            for (mid, pid, local) in self.cover_playlists()? {
                let (what, _) = self.cover_decision(&mid, &local);
                if let Some((sha, _, _)) = &local {
                    shas.insert(sha.clone());
                }
                if what != Decision::Send {
                    continue;
                }
                let mut reference: Option<CoverRef> = None;
                if let Some((sha, w, h)) = local {
                    let Some(stored) = self.lib(|l| l.playlist_cover(pid))? else { continue };
                    let now = self.wall();
                    if let Some(full) = self.r.covers.full.get(&sha).copied()
                        && (now - full < FULL_RETRY_MS || !self.cover_room(&mut room, stored.jpeg.len()))
                    {
                        if now - full >= FULL_RETRY_MS {
                            self.r.covers.full.insert(sha, now);
                        }
                        continue;
                    }
                    match self.upload_cover(&mid, &stored.jpeg, &sha, w, h)? {
                        Upload::Done(r) => {
                            self.r.covers.full.remove(&sha);
                            reference = Some(r);
                        }
                        Upload::Wait => {
                            self.r.covers.full.insert(sha, now);
                            continue; // it stays here only for now
                        }
                        Upload::Skip => continue,
                    }
                }
                bases.insert(mid.clone(), CoverBase::of(at, reference.as_ref()));
                ops.push(MirrorOp::Cover(CoverIn { id: mid, at: at.clone(), cover: reference }));
            }
            self.r.covers.full.retain(|sha, _| shas.contains(sha));
        }
        // The echo (§12.4): the records a newer snapshot lacks. An exception to §5.2's directions: it says again what the space
        // holds, not a change here, so it goes whatever playlists' direction, while they are on and joined here.
        if self.cfg.playlists.dir != Dir::Off && self.joined_now(Kind::Playlists) {
            let going: HashSet<String> = bases.keys().cloned().collect();
            let (due, upto) = self.echo_due()?;
            let echo: Vec<CoverIn> = due.into_iter().filter(|o| !going.contains(&o.id)).collect();
            if !echo.is_empty() {
                ops.extend(echo.into_iter().map(MirrorOp::Cover));
                *echoed = upto;
            } else if upto > 0 {
                self.r.covers.snap = self.r.covers.snap.max(upto);
            }
        }
        Ok(())
    }

    /// The echo due after the space's snapshot (§12.4), when it is newer than any this computer wrote or read with `covers`: the
    /// records this computer holds that it lacks. The snapshot is read once to tell (its `covers` merged in like any); one known to
    /// have none isn't read again; with nothing to echo it isn't read at all. Empty, and `snap` moved, when nothing is due.
    fn echo_due(&mut self) -> R<(Vec<CoverIn>, i64)> {
        let since = self.cfg.playlists.since;
        let meta = self.info["snapshot"].clone();
        let upto = meta["uptoSeq"].as_i64().unwrap_or(0);
        if meta["parts"].as_i64().unwrap_or(0) < 1 || upto <= self.r.covers.snap {
            return Ok((Vec::new(), 0));
        }
        let mut in_snapshot: Option<Vec<CoverIn>> = None;
        if !echo_ops(&self.r.covers.recs, since, upto, None).is_empty() && self.r.covers.bare != upto {
            let st = match self.fetch_snapshot(&meta) {
                Ok(st) => st,
                Err(Stop::Bad(_) | Stop::Newer) => None, // it won't open or read here
                // Offline, a 5xx, replaced while reading: no echo this run, the next one looks again. The push goes on.
                Err(e) if stops(&e) => return Err(e),
                Err(_) => return Ok((Vec::new(), 0)),
            };
            let Some(st) = st else {
                self.r.covers.snap = upto; // it can't be read here: nothing to tell from it
                return Ok((Vec::new(), 0));
            };
            match &st.covers {
                Some(list) => self.take_in_covers(st.upto_seq, list),
                None => self.r.covers.bare = st.upto_seq,
            }
            in_snapshot = st.covers.clone();
        }
        let ops = echo_ops(&self.r.covers.recs, since, upto, in_snapshot.as_deref());
        if ops.is_empty() {
            self.r.covers.snap = upto;
        }
        Ok((ops, upto))
    }

    /// The base moves for a cover op of this run's batch that landed: it said what this computer holds, and an upload (or an
    /// earlier one) it replaces is dead.
    pub(super) fn cover_landed(&mut self, op: &CoverIn) {
        if let Some(b) = self.cover_sent.get(&op.id).filter(|b| b.at == op.at).cloned() {
            self.r.covers.base.insert(op.id.clone(), b.clone());
            self.r.covers.drop_pending(&op.id, b.cid.as_deref());
        }
    }

    /// The snapshot's covers (§12.3), for [`Self::compact`].
    pub(super) fn snapshot_cover_list(&self) -> Vec<CoverIn> {
        covers_out(&self.r.covers.recs, self.cfg.playlists.since)
    }

    // -------------------------------------------------------------------------------------------- dead covers

    /// Deletes the dead covers from the service (§12.6), never one a record or a pending upload still names. One that is already
    /// gone is done; a failure keeps the rest for the next run (the run itself goes on).
    pub(super) fn delete_dead_covers(&mut self) -> R<()> {
        if self.r.covers.dead.is_empty() {
            return Ok(());
        }
        let named: HashSet<String> = self
            .r
            .covers
            .recs
            .values()
            .filter_map(|r| r.cover.as_ref().map(|c| c.cid.clone()))
            .chain(self.r.covers.pending.values().map(|p| p.cid.clone()))
            .collect();
        let mut left: Vec<String> = self.r.covers.dead.iter().filter(|c| !named.contains(*c)).cloned().collect();
        while let Some(cid) = left.first().cloned() {
            match self.call("DELETE", &format!("/spaces/{}/covers/{cid}", self.sid()), None, None) {
                Ok(_) => {}
                Err(Stop::Api(r)) if r.code == "not_found" => {}
                Err(e) if stops(&e) => return Err(e),
                Err(_) => break,
            }
            left.remove(0);
        }
        self.r.covers.dead = left;
        self.save()
    }
}
