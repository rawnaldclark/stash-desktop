//! The mirror's run on this computer (stash-player `docs/sync-v1.md` §5, §7, §11.6): a port of the phone's `MirrorEngine.kt`
//! (its later fixes) with the web's `mirror.ts` where the desktop is a browser's like (it sends a kind on `both` / `toPhone`,
//! applies it on `both` / `toWeb`; the settings writer, its account defaults and the renaming of a clash of names).
//!
//! A run (one at a time: the caller holds the link's lock):
//!   1. reads the space; a key change due or missed is the link's to settle first ([`Outcome::Settle`]);
//!   2. reads the shared settings, never going back to an older one;
//!   3. pulls what the others wrote (the snapshot when behind it, then the log), keeps the view of the space and applies what
//!      this computer receives; saved after the snapshot and after each page of the log;
//!   4. in an account's space, makes the settings mirror everything both ways (§11.6), then joins a kind just turned on (the
//!      first merge); saved;
//!   5. diffs the library against the base and pushes; the base moves only as each batch lands, so the diff is the outbox;
//!   6. compacts the log into a snapshot when it is long or after a key change, never over entries it couldn't read.
//!
//! Where the desktop differs from both (each in the progress log): it mirrors only in an account's space; read-only (service)
//! playlists wait for phase A5 (never applied, never sent); every song is held (no ghosts); a batch of its own it reads back
//! past what its record has seen (a library copy put back, a run cut short after a batch landed) is applied as anyone's, so a
//! restored library catches up with what it had sent and sends nothing twice. A batch of its own whose landing it recorded
//! (the base moved by it) is never applied so, even when another device's came first and it wasn't taken into the view as
//! it landed (`own_seqs`): the phone and the web never apply their own batches at all.

use std::collections::{BTreeMap, HashSet};

use serde_json::{Value, json};

use super::covers::CoverBase;
use super::clock::{Hlc, MAX_FUTURE_MS, from_the_future, hlc_recv, hlc_tick};
use super::first::{AdoptHere, AdoptThere, account_likes_wait, adopt_playlists, combined_name, first_merge_counts};
use super::library::{LocalPlaylist, LocalVersion};
use super::merge::{
    LikeOver, LikeRec, Liked, Origins, PlAction, PlMergeInput, PlRemote, PlVersion, PlayOp, PlayRec, PlaysBase, PlaysState, apply_likes,
    diff_likes, diff_plays, like_over, local_version_at, merge_playlist, play_id, playlist_hash, same_version, version_hash,
};
use super::record::{BasePl, BasePlays, Choice, LikesAnswer, LikesQuestion, Record, Saved};
use super::song::MSong;
use super::view::{ViewPl, join_mark, since_filter, state_of, view_from_state};
use super::wire::{
    Dir, Kind, KindConfig, MirrorConfig, MirrorOp, MirrorState, PlOp, WireError, config_doc, ops_doc, read_config, read_ops, read_state, state_doc,
};
use crate::Library;
use crate::playlist_covers::CoverSet;
use crate::identity::{SongIndex, fold};
use crate::link::crypto::{Envelope, PART_BYTES, data_key, open, open_parts, place, seal, seal_parts};
use crate::link::transport::{Refused, SyncClient, SyncError, SyncRequest};

/// After this many log batches since the snapshot, a device compacts (the server refuses past 2,000).
pub const COMPACT_BATCHES: i64 = 500;
pub const COMPACT_BYTES: i64 = 4 * 1024 * 1024;
/// Own plays a first merge sends at most.
pub const FIRST_PLAYS: usize = 5_000;
/// How far behind now the plays base's floor stays (a play is recorded when it ends, with when it started).
pub const FLOOR_LAG_MS: i64 = 2 * 86_400_000;
/// This many unlikes or more in one run are held for the listener; so are [`MASS_REMOVALS_MIN`] or more when over a quarter.
pub const MASS_REMOVALS: usize = 200;
pub const MASS_REMOVALS_MIN: usize = 50;
/// Earlier bases kept per playlist for a concurrent op to name as its `parent`.
pub const PAST_BASES: usize = 4;
/// A delete intent whose playlist is still here after this long is stale (the delete never happened).
pub const STALE_INTENT_MS: i64 = 2 * 60 * 1000;
/// What this computer adds to the name of its copy in a clash of names: "Night drive (computer)".
pub const WORD: &str = "computer";
const OWN_PLAYS_MAX: usize = 50_000;
const LOG_PAGES: usize = 1_000;
const NO_DEVICE: &str = "d_00000000";

// The covers' part of a run (sync-v1 §12): see the file.
#[path = "engine_covers.rs"]
mod covers_run;

// The catch-up of like origins (sync-v1 §7.1 rule 10): see the file.
#[path = "engine_likes.rs"]
mod likes_run;

pub const OFFLINE: &str = "Can't reach your other devices right now. Mirroring tries again shortly.";
pub const UNFINISHED: &str = "Mirroring didn't finish. It tries again shortly.";
pub const SLOW: &str = "Mirroring waits a little: too many changes at once.";
pub const FULL: &str = "Your Stash holds too much to mirror more.";
pub const CANT_COMPACT: &str = "Mirroring waits for another of your devices to catch up.";
pub const UPDATE: &str = "Another device wrote with a newer Stash. Update Stash on this computer to keep mirroring.";

fn sends(d: Dir) -> bool {
    matches!(d, Dir::Both | Dir::ToPhone)
}

fn applies(d: Dir) -> bool {
    matches!(d, Dir::Both | Dir::ToWeb)
}

/// What a run knows of the link: this computer, the space, its keys and who is in it.
#[derive(Debug, Clone)]
pub struct Member {
    pub device: String,
    /// `Stash-Device <id>:<token>`.
    pub auth: String,
    pub space_id: String,
    pub epoch: i64,
    /// The space key of each epoch held (not the data keys).
    pub keys: BTreeMap<i64, Vec<u8>>,
    /// The other devices: id → type (`phone`, `web`, `desktop`).
    pub roster: BTreeMap<String, String>,
    /// The members an account's key envelope named, until the labels were first read.
    pub members: Option<Vec<String>>,
}

/// Where the library is: the core's (behind its lock, waiting out another writer) or a test's.
pub trait Host {
    fn lib<T>(&mut self, f: &mut dyn FnMut(&mut Library) -> crate::Result<T>) -> crate::Result<T>;
    /// The mirror changed the library (the window reads its lists again; no run is scheduled for it).
    fn wrote(&mut self) {}
    /// This computer's clock (ms).
    fn now(&self) -> i64 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
    }
}

impl Host for Library {
    fn lib<T>(&mut self, f: &mut dyn FnMut(&mut Library) -> crate::Result<T>) -> crate::Result<T> {
        f(self)
    }
}

/// How a run ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Reached the service and did everything there was to do.
    Done,
    /// The space has no account: the mirror doesn't run (a plain link stays remote-only).
    NoAccount,
    /// The key must be settled first (a rotation due, or one this computer missed): the link does it, then the run again.
    Settle,
    /// This device isn't in the space any more.
    Revoked,
    /// Couldn't reach the service, or it asked to slow down: tried again later. Nothing is lost (the diff waits).
    Retry(String),
    /// Stopped for a reason a retry soon won't fix.
    Failed(String),
}

/// What the listener asked a run to do besides its work.
#[derive(Debug, Clone)]
pub enum Ask {
    /// The first-merge answer, bound to the counts on the screen.
    Answer(LikesAnswer),
    /// The unlikes held back: send them (`true`), or keep the likes (`false`).
    Release(bool),
}

/// What removing playlist `id` here does in an account's space (the web's `Removal`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Removal {
    /// No account's mirror here: as it always was.
    Here,
    /// Goes from every device. `send`: a delete goes with the next run (it has been mirrored); else it is this computer's
    /// own, never sent, and goes from here alone.
    AllDevices { send: bool },
    /// It has been mirrored, but this computer hasn't joined playlists under the settings as they are: a delete kept now would be
    /// undone by the first merge. Nothing is removed ("still catching up").
    NotYet,
}

enum Stop {
    Api(Refused),
    Offline(String),
    Settle,
    CantCompact,
    Newer,
    Lib(crate::Error),
    Bad(String),
}

impl From<crate::Error> for Stop {
    fn from(e: crate::Error) -> Stop {
        Stop::Lib(e)
    }
}

type R<T> = std::result::Result<T, Stop>;

/// A change to the settings (the web's `ConfigChange`).
#[derive(Default)]
struct Change {
    dirs: Vec<(Kind, Dir)>,
    /// This computer's playlists to mirror.
    add: Vec<i64>,
    /// Mirror ids to take out of the shared choice.
    remove: Vec<String>,
    new_ones: Option<bool>,
}

/// A log entry as `log/after` lists it.
struct Entry {
    seq: i64,
    device: String,
    server_at: i64,
    env: Envelope,
}

/// The mirror on this computer: what it saved last, and how it mints ids and cuts batches.
pub struct Engine {
    saved: Saved,
    pub mint: fn() -> String,
    /// The most one pushed batch may seal to (a test seam).
    pub part_bytes: usize,
    /// Covers that couldn't be fetched or opened (gone, or not what their record says): not asked for again until this program
    /// starts again.
    missing: HashSet<String>,
}

impl Default for Engine {
    fn default() -> Engine {
        Engine { saved: Saved::default(), mint: mint_mirror_id, part_bytes: PART_BYTES, missing: HashSet::new() }
    }
}

/// `m_` + 16 of A–Z a–z 0–9, unbiased.
pub fn mint_mirror_id() -> String {
    const CHARS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    let mut s = String::from("m_");
    while s.len() < 18 {
        let b = crate::link::crypto::random_bytes(1)[0];
        if b < 248 {
            s.push(CHARS[(b % 62) as usize] as char);
        }
    }
    s
}

impl Engine {
    /// One run. The caller holds the link's lock, settles on [`Outcome::Settle`] and runs again.
    pub fn run<H: Host>(&mut self, client: &SyncClient, m: &Member, h: &mut H, ask: Option<Ask>) -> Outcome {
        let mut run = match Run::open(self, client, m, h) {
            Ok(Some(run)) => run,
            Ok(None) => return Outcome::NoAccount,
            Err(stop) => return outcome_of(stop).0,
        };
        let (outcome, why) = match run.once(ask) {
            Ok(()) => (Outcome::Done, "ok".to_string()),
            Err(stop) => outcome_of(stop),
        };
        // For diagnostics: when the last run ended and how (never ids, keys or names). A run that stopped keeps what its last
        // save point wrote, and only this is added: what it changed since may not be in the library (a write that failed),
        // and a base that says a change was applied when it wasn't sends the opposite to every device.
        let at = run.h.now();
        if outcome == Outcome::Done {
            run.r.last_run_at = at;
            run.r.last_result = Some(why);
            let _ = run.save();
        } else {
            run.save_how_it_ended(at, why);
        }
        outcome
    }

    /// The record as kept, for the window (no network).
    pub fn load<H: Host>(&mut self, h: &mut H) -> crate::Result<Option<Record>> {
        let saved = &mut self.saved;
        h.lib(&mut |l| l.mirror_load(saved))
    }

    /// Forgets the mirror: its state and every playlist's mirror id (signed out, or the link ended). The library stays.
    pub fn forget<H: Host>(&mut self, h: &mut H) -> crate::Result<()> {
        let saved = &mut self.saved;
        h.lib(&mut |l| l.mirror_clear(saved))
    }

    /// [`Self::removal`] read from the library alone (a run in progress holds the engine, never the library for long): what
    /// a screen asks before it offers a delete.
    pub fn removal_in(l: &crate::Library, space_id: &str, id: i64) -> crate::Result<Removal> {
        let r = l.mirror_load(&mut Saved::default())?;
        Ok(removal_of(r.as_ref(), space_id, id))
    }

    /// What removing playlist `id` does (from the saved state: offline too). As the web's `removal`: a playlist with no mirror
    /// id is this computer's own, never sent, and goes from here alone; one that mirrors goes from every device once this
    /// computer can send that (chosen, sent, joined), and until then not at all. That includes one mapped here whose id the
    /// settings don't name now: the next run names it again (every playlist mirrors in an account's space), so a copy left on
    /// the other devices would stay there while this one went.
    pub fn removal<H: Host>(&mut self, h: &mut H, space_id: &str, id: i64) -> crate::Result<Removal> {
        let r = self.load(h)?;
        Ok(removal_of(r.as_ref(), space_id, id))
    }

    /// Deletes playlist `id` on every device: the intent (stamped `wall`, so a delete chosen offline still beats an older edit
    /// elsewhere and loses to a newer one) and the delete here in one transaction. False when it wasn't one to send (then
    /// nothing was done: the caller deletes it as [`Self::removal`] said).
    pub fn delete_everywhere<H: Host>(&mut self, h: &mut H, m: &Member, wall: i64, id: i64) -> crate::Result<bool> {
        if self.removal(h, &m.space_id, id)? != (Removal::AllDevices { send: true }) {
            return Ok(false);
        }
        let Some(mut r) = self.load(h)? else { return Ok(false) };
        let Some(mid) = r.map.iter().find(|(_, p)| **p == id).map(|(m, _)| m.clone()) else { return Ok(false) };
        let stamp = hlc_tick(r.last.as_ref(), wall, &m.device);
        r.last = Some(stamp.clone());
        // Unmapped with it: a playlist made later may get the same row id, and must not take its place (the delete would
        // go as that playlist's songs under this id, to every device).
        r.map.remove(&mid);
        r.everywhere.insert(mid, stamp);
        let saved = &mut self.saved;
        h.lib(&mut |l| l.mirror_save_deleting(saved, &r, Some(id)))?;
        h.wrote();
        Ok(true)
    }
}

/// What removing playlist `id` does, by the saved record `r` ([`Engine::removal`]).
fn removal_of(r: Option<&Record>, space_id: &str, id: i64) -> Removal {
    let Some(r) = r.filter(|r| r.space_id == space_id && r.account) else { return Removal::Here };
    let Some(mid) = r.map.iter().find(|(_, p)| **p == id).map(|(m, _)| m.clone()) else {
        return Removal::AllDevices { send: false };
    };
    let Some(cfg) = &r.config else { return Removal::NotYet };
    let joined = cfg.playlists.dir != Dir::Off && r.joined.get(&Kind::Playlists) == Some(&cfg.playlists.since);
    if cfg.ids.contains(&mid) && sends(cfg.playlists.dir) && joined {
        return Removal::AllDevices { send: true };
    }
    Removal::NotYet
}

/// How a run that stopped ended, and in a few words why (kept for diagnostics).
fn outcome_of(stop: Stop) -> (Outcome, String) {
    match stop {
        Stop::Api(r) => {
            let why = format!("{} {}", r.status, r.code);
            let outcome = match r.code.as_str() {
                "revoked" => Outcome::Revoked,
                "rotation_due" | "epoch" => Outcome::Settle,
                _ if r.status == 429 || r.status >= 500 => Outcome::Retry(SLOW.into()),
                "space_full" | "too_large" => Outcome::Failed(FULL.into()),
                _ => Outcome::Failed(UNFINISHED.into()),
            };
            (outcome, why)
        }
        Stop::Offline(why) => (Outcome::Retry(OFFLINE.into()), format!("offline: {why}")),
        Stop::Settle => (Outcome::Settle, "settle".into()),
        Stop::CantCompact => (Outcome::Failed(CANT_COMPACT.into()), "gaps".into()),
        Stop::Newer => (Outcome::Failed(UPDATE.into()), "newer".into()),
        Stop::Lib(e) => (Outcome::Retry(UNFINISHED.into()), format!("library: {e}")),
        Stop::Bad(why) => (Outcome::Retry(UNFINISHED.into()), format!("bad: {why}")),
    }
}

struct Run<'a, H: Host> {
    client: &'a SyncClient,
    m: &'a Member,
    h: &'a mut H,
    saved: &'a mut Saved,
    mint: fn() -> String,
    part_bytes: usize,
    missing: &'a mut HashSet<String>,
    /// The cover records this run's push says, by playlist: the base moves to each once the batch holding it is in.
    cover_sent: BTreeMap<String, CoverBase>,
    r: Record,
    info: Value,
    cfg: MirrorConfig,
    /// The space's settings were read, and are [`Self::cfg`]: not ones this computer couldn't open or wouldn't go back to.
    cfg_read: bool,
    /// Songs whose like changed here since the base and wasn't sent: a remote op read in the same run doesn't undo them.
    pending: Option<SongIndex<()>>,
    /// The listener allowed this run's push to send many unlikes at once ("Send them", or "Use this computer's"). Never
    /// saved: a run that stops (or a core stopped mid-run) leaves nothing a later run would send them with unasked.
    allow_removals: bool,
}

impl<'a, H: Host> Run<'a, H> {
    /// Reads the saved state and the space. None: the space has no account.
    fn open(e: &'a mut Engine, client: &'a SyncClient, m: &'a Member, h: &'a mut H) -> R<Option<Run<'a, H>>> {
        let saved = &mut e.saved;
        let missing = &mut e.missing;
        let kept = h.lib(&mut |l| l.mirror_load(saved))?;
        let r = match kept {
            Some(r) if r.space_id == m.space_id => r,
            // Another space's (a library copy from another account, a new sign-in): started over; its mirror ids go at the save.
            Some(_) => Record::new(&m.space_id),
            // None kept, or one this build can't read: the playlists' mirror ids stay theirs, so a rejoin merges, not copies.
            None => {
                let mut r = Record::new(&m.space_id);
                r.map = h.lib(&mut |l| l.mirror_ids())?;
                r
            }
        };
        let mut run = Run {
            client,
            m,
            h,
            saved,
            mint: e.mint,
            part_bytes: e.part_bytes,
            missing,
            cover_sent: BTreeMap::new(),
            r,
            info: Value::Null,
            cfg: MirrorConfig::off(Hlc(0, 0, NO_DEVICE.into())),
            cfg_read: false,
            pending: None,
            allow_removals: false,
        };
        run.info = run.space()?;
        let server_time = run.info["serverTime"].as_i64().unwrap_or(0);
        // Stamps taken while this computer's clock ran ahead left the HLC in the future, and `tick` never goes below it: every op
        // it sent would be skipped by every reader as from the future. Back to now.
        if server_time > 0 && run.r.last.as_ref().is_some_and(|l| l.wall() > server_time + MAX_FUTURE_MS) {
            run.r.last = Some(Hlc(server_time, 0, m.device.clone()));
        }
        run.r.account = run.info["account"].is_object();
        if !run.r.account {
            return Ok(None);
        }
        let epoch = run.info["epoch"].as_i64().unwrap_or(m.epoch);
        if run.info["rotationDue"].as_bool() == Some(true) || epoch > m.epoch {
            return Err(Stop::Settle);
        }
        if let Some(c) = &run.r.config {
            run.cfg = c.clone();
        }
        Ok(Some(run))
    }

    fn once(&mut self, ask: Option<Ask>) -> R<()> {
        self.read_config()?;
        self.settle_let_go()?;
        self.pending = self.pending_likes()?;
        self.pull()?;
        self.save()?;
        if let Some(ask) = ask {
            self.ask(ask)?;
            self.save()?;
        }
        self.account_defaults()?;
        self.join()?;
        self.mirror_new_ones()?;
        // The names only spare the phone a second copy of its own lists: refused, they keep back nothing that was made here.
        match self.name_copies() {
            Err(stop) if !covers_run::stops(&stop) => {}
            other => other?,
        }
        self.reconcile_covers()?;
        self.save()?;
        // After a key change the service takes no batch before a snapshot under the new key: that first, then the push.
        if self.info["compactDue"].as_bool() == Some(true) {
            self.compact(true)?;
        }
        self.push()?;
        self.save()?;
        self.compact_if_due()?;
        // A cover problem never fails the run: it ends here with what went before it done.
        match self.delete_dead_covers() {
            Err(stop) if !covers_run::stops(&stop) => {}
            other => other?,
        }
        Ok(())
    }

    // -------------------------------------------------------------------------------------------- plumbing

    fn me(&self) -> &str {
        &self.m.device
    }

    fn sid(&self) -> &str {
        &self.m.space_id
    }

    /// Server-corrected time (the HLC's wall clock).
    fn wall(&self) -> i64 {
        self.client.server_now()
    }

    fn save(&mut self) -> R<()> {
        let (saved, r) = (&mut *self.saved, &self.r);
        self.h.lib(&mut |l| l.mirror_save(saved, r))?;
        Ok(())
    }

    /// [`Self::save`], and deletes playlist `pid` in the same transaction: the record that says it is gone and the delete
    /// land together or not at all.
    fn save_deleting(&mut self, pid: i64) -> R<()> {
        let (saved, r) = (&mut *self.saved, &self.r);
        self.h.lib(&mut |l| l.mirror_save_deleting(saved, r, Some(pid)))?;
        Ok(())
    }

    /// A run that stopped: the record as its last save point wrote it, with when and how the run ended.
    fn save_how_it_ended(&mut self, at: i64, why: String) {
        let saved = &mut *self.saved;
        let _ = self.h.lib(&mut |l| {
            let Some(mut kept) = l.mirror_load(saved)? else { return Ok(()) };
            kept.last_run_at = at;
            kept.last_result = Some(why.clone());
            l.mirror_save(saved, &kept)
        });
    }

    fn lib<T>(&mut self, mut f: impl FnMut(&mut Library) -> crate::Result<T>) -> R<T> {
        Ok(self.h.lib(&mut f)?)
    }

    fn call(&self, method: &str, path: &str, body: Option<&Value>, if_match: Option<&str>) -> R<(u16, Value)> {
        let mut req = SyncRequest::new(method, path).auth(&self.m.auth);
        if let Some(b) = body {
            req = req.body(b);
        }
        if let Some(i) = if_match {
            req = req.if_match(i);
        }
        self.client.call(&req).map_err(|e| match e {
            SyncError::Refused(r) => Stop::Api(r),
            SyncError::Unreached(u) => Stop::Offline(u.0),
        })
    }

    fn space(&self) -> R<Value> {
        let (_, info) = self.call("GET", &format!("/spaces/{}", self.sid()), None, None)?;
        if info["epoch"].as_i64().is_none() {
            return Err(Stop::Bad("bad space".into()));
        }
        Ok(info)
    }

    fn data_key(&self, epoch: i64) -> Option<zeroize::Zeroizing<Vec<u8>>> {
        self.m.keys.get(&epoch).map(|k| data_key(k, self.sid()))
    }

    /// The data key of an envelope's epoch; a newer epoch than this computer holds means a rotation it hasn't caught up with.
    fn key_or_settle(&self, epoch: i64) -> R<Option<zeroize::Zeroizing<Vec<u8>>>> {
        let k = self.data_key(epoch);
        if k.is_none() && epoch > self.m.epoch {
            return Err(Stop::Settle);
        }
        Ok(k)
    }

    fn joined_now(&self, k: Kind) -> bool {
        let kc = self.cfg.of(k);
        kc.dir != Dir::Off && self.r.joined.get(&k) == Some(&kc.since)
    }

    fn is_phone(&self, device: &str) -> bool {
        self.m.roster.get(device).map(String::as_str) == Some("phone")
    }

    fn mapped_to(&self, id: i64) -> Option<String> {
        self.r.map.iter().find(|(_, p)| **p == id).map(|(m, _)| m.clone())
    }

    /// The songs liked here, each with where it was liked (sync-v1 §7.1: this computer decides no origin, so it sends the
    /// ones it holds), as the diff reads them: never external.
    fn liked(&mut self) -> R<Vec<Liked<MSong>>> {
        Ok(self.lib(|l| l.mirror_liked_on())?.into_iter().map(|(_, s, liked_on)| Liked { s, external: false, liked_on }).collect())
    }

    fn set_likes(&mut self, on: &[(MSong, Option<Origins>)], off: &[MSong]) -> R<()> {
        if on.is_empty() && off.is_empty() {
            return Ok(());
        }
        let at = self.wall();
        if self.lib(|l| l.mirror_set_likes(on, off, at))? > 0 {
            self.h.wrote();
        }
        Ok(())
    }

    // -------------------------------------------------------------------------------------------- the listener's asks

    fn ask(&mut self, ask: Ask) -> R<()> {
        match ask {
            Ask::Answer(a) => self.r.answer = Some(a),
            Ask::Release(true) => {
                self.allow_removals = true;
                self.r.held_removals = 0;
            }
            Ask::Release(false) => {
                // Kept: liked here again, with the origins the space has, so nothing goes.
                let liked: SongIndex<()> = index(&self.liked()?.into_iter().map(|l| l.s).collect::<Vec<_>>());
                let keep: Vec<(MSong, Option<Origins>)> =
                    self.r.base_likes.iter().filter(|b| b.on && !liked.has(&b.s)).map(|b| (b.s.clone(), b.liked_on)).collect();
                self.set_likes(&keep, &[])?;
                self.r.held_removals = 0;
            }
        }
        Ok(())
    }

    // -------------------------------------------------------------------------------------------- settings

    fn read_config(&mut self) -> R<()> {
        self.cfg_read = false;
        let (status, body) = self.call("GET", &format!("/spaces/{}/slots/config", self.sid()), None, None)?;
        if status == 204 || body.is_null() {
            self.r.config_server_at = 0;
            return Ok(());
        }
        let server_at = body["serverAt"].as_i64().unwrap_or(0);
        self.r.config_server_at = server_at;
        let Ok(env) = serde_json::from_value::<Envelope>(body["env"].clone()) else { return Ok(()) };
        let Some(key) = self.key_or_settle(env.e)? else { return Ok(()) };
        let Ok(doc) = open(&key, self.sid(), place::CONFIG, &env) else { return Ok(()) };
        let cfg = match read_config(&doc) {
            Ok(c) => c,
            Err(WireError::Newer(_)) => return Err(Stop::Newer),
            Err(WireError::Bad(_)) => return Ok(()), // unreadable: keep what this computer had
        };
        if from_the_future(&cfg.at, server_at) {
            return Ok(());
        }
        self.r.last = Some(hlc_recv(self.r.last.as_ref(), &cfg.at, self.wall(), self.me()));
        let cur = self.r.config.clone();
        if cur.as_ref().is_some_and(|c| c.at > cfg.at) {
            return Ok(()); // never back to an older one
        }
        if cfg.new_ones && !cur.as_ref().is_some_and(|c| c.new_ones) {
            self.r.new_ones_from = Some(self.r.new_ones_from.unwrap_or(self.h.now()));
        }
        if !cfg.new_ones {
            self.r.new_ones_from = None;
        }
        // A playlist no longer mirrored: its base goes; every copy stays where it is.
        self.r.base_playlists.retain(|id, _| cfg.ids.contains(id));
        self.r.past_playlists.retain(|id, _| cfg.ids.contains(id));
        self.r.covers.base.retain(|id, _| cfg.ids.contains(id));
        self.r.config = Some(cfg.clone());
        self.cfg = cfg;
        self.cfg_read = true;
        Ok(())
    }

    /// Writes the settings with `change` (`If-Match` the slot as read; `412 changed` reads it again and makes the change on
    /// top). `never`: the space never had settings, so a kind turned on starts at 0. What it does here (a mirror id, a rename)
    /// is done only once the settings are in.
    fn write_config(&mut self, change: &Change, never: bool) -> R<()> {
        for attempt in 0..3 {
            let cur = self.cfg.clone();
            let mut next = cur.clone();
            for (k, dir) in &change.dirs {
                let kc = next.of_mut(*k);
                if cur.of(*k).dir == Dir::Off && *dir != Dir::Off {
                    // Turned on: what the space held of it from before is stale (since = the log's head this run pulled to).
                    *kc = KindConfig { dir: *dir, since: if never && self.r.config.is_none() { 0 } else { self.r.seen }, by: Some(self.me().to_string()) };
                } else {
                    kc.dir = *dir;
                }
            }
            if let Some(n) = change.new_ones {
                next.new_ones = n;
            }
            let view = since_filter(&self.r.view, &next);
            let playlists = self.lib(|l| l.mirror_playlists())?;
            let mut after_map: Vec<(String, i64)> = Vec::new();
            let mut after_names: Vec<(i64, String)> = Vec::new();
            // "Same songs = one" (sync-v1 §7.4): a playlist the space already holds song for song becomes that one before any id
            // is minted for it (no copy, no rename). Only where this computer takes the space's playlists in.
            let adopt = if applies(next.playlists.dir) {
                let adding: Vec<LocalPlaylist> = change
                    .add
                    .iter()
                    .filter_map(|pid| playlists.iter().find(|p| p.id == *pid))
                    .filter(|p| self.mapped_to(p.id).is_none())
                    .cloned()
                    .collect();
                let offered: Vec<(String, ViewPl)> =
                    next.ids.iter().filter_map(|id| view.playlists.get(id).map(|v| (id.clone(), v.clone()))).collect();
                self.adoption(&adding, &offered)?
            } else {
                Vec::new()
            };
            let mut after_adopt: Vec<(i64, String, ViewPl)> = Vec::new();
            for pid in &change.add {
                let Some(p) = playlists.iter().find(|p| p.id == *pid) else { continue };
                if let Some(a) = adopt.iter().find(|(x, _, _)| *x == p.id) {
                    after_adopt.push(a.clone());
                    continue;
                }
                let mid = self.mapped_to(p.id).unwrap_or_else(|| (self.mint)());
                if !next.ids.contains(&mid) {
                    // Two playlists with one name stay two: this computer's copy is renamed "Night drive (computer)".
                    let mut taken: Vec<String> =
                        next.ids.iter().filter_map(|id| view.playlists.get(id)).filter(|v| v.items.is_some()).map(|v| v.name.clone()).collect();
                    for x in &playlists {
                        if x.id != p.id && self.mapped_to(x.id).is_some_and(|m| next.ids.contains(&m)) {
                            taken.push(x.name.clone());
                        }
                    }
                    let name = combined_name(&p.name, &taken, WORD);
                    if name != p.name {
                        after_names.push((p.id, name));
                    }
                    next.ids.push(mid.clone());
                }
                after_map.push((mid, p.id));
            }
            if !change.remove.is_empty() {
                next.ids.retain(|id| !change.remove.contains(id));
            }
            let mut seen = HashSet::new();
            next.ids.retain(|id| seen.insert(id.clone()));
            next.from.extend(self.taken_from(&playlists));
            for (mid, pid) in &after_map {
                if let Some(list) = playlists.iter().find(|p| p.id == *pid).and_then(|p| p.from.clone()) {
                    next.from.insert(mid.clone(), list);
                }
            }
            next.tidy_from();
            next.fit_from(&cur.from);
            let since_of = |r: &Option<Hlc>| match r {
                Some(l) if *l > cur.at => l.clone(),
                _ => cur.at.clone(),
            };
            let stamp = hlc_tick(Some(&since_of(&self.r.last)), self.wall(), self.me());
            next.at = stamp.clone();
            self.r.last = Some(stamp);
            let key = self.data_key(self.m.epoch).ok_or(Stop::Settle)?;
            let env = seal(&key, self.sid(), self.m.epoch, place::CONFIG, &config_doc(&next)).map_err(|e| Stop::Bad(e.to_string()))?;
            let body = json!({ "env": env });
            let at = self.r.config_server_at.to_string();
            match self.call("PUT", &format!("/spaces/{}/slots/config", self.sid()), Some(&body), Some(&at)) {
                Ok((_, answer)) => {
                    self.r.config_server_at = answer["serverAt"].as_i64().unwrap_or(self.r.config_server_at);
                    if next.new_ones && !cur.new_ones {
                        self.r.new_ones_from = Some(self.h.now());
                    }
                    self.r.config = Some(next.clone());
                    self.cfg = next;
                    for (mid, pid) in after_map {
                        self.r.map.retain(|m, p| *p != pid || *m == mid);
                        self.r.map.insert(mid.clone(), pid);
                        self.r.mine.insert(mid);
                    }
                    // The settings are in: what they name here is kept before the library work that follows.
                    self.save()?;
                    for (pid, mid, v) in after_adopt {
                        self.adopt_one(pid, &mid, &v)?;
                    }
                    let now = self.h.now();
                    for (pid, name) in after_names {
                        self.lib(|l| l.mirror_rename_playlist(pid, &name, now))?;
                        self.h.wrote();
                    }
                    for id in &change.remove {
                        self.r.base_playlists.remove(id);
                        self.r.past_playlists.remove(id);
                    }
                    return Ok(());
                }
                Err(Stop::Api(r)) if r.code == "changed" && attempt < 2 => self.read_config()?,
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    /// An account's space (§11.6): every kind `both`, "new playlists too" on, and every one of this computer's playlists among
    /// the chosen ones. Settings this computer can't open are left alone: a device that can read them decides.
    fn account_defaults(&mut self) -> R<()> {
        let never = self.r.config.is_none() && self.r.config_server_at == 0;
        if self.r.config.is_none() && !never {
            return Ok(());
        }
        let mut change = Change::default();
        for k in Kind::ALL {
            if self.cfg.of(k).dir != Dir::Both {
                change.dirs.push((k, Dir::Both));
            }
        }
        if !self.cfg.new_ones {
            change.new_ones = Some(true);
        }
        let playlists = self.lib(|l| l.mirror_playlists())?;
        change.add = playlists
            .iter()
            .filter(|p| !self.mapped_to(p.id).is_some_and(|m| self.cfg.ids.contains(&m)))
            .map(|p| p.id)
            .collect();
        if change.dirs.is_empty() && change.new_ones.is_none() && change.add.is_empty() {
            return Ok(());
        }
        self.write_config(&change, never)
    }

    /// "Mirror new playlists too": playlists made here since it was turned on join the chosen ones.
    fn mirror_new_ones(&mut self) -> R<()> {
        if !self.cfg.new_ones || !sends(self.cfg.playlists.dir) || !self.joined_now(Kind::Playlists) {
            return Ok(());
        }
        let from = self.r.new_ones_from.unwrap_or(self.h.now());
        self.r.new_ones_from = Some(from);
        let playlists = self.lib(|l| l.mirror_playlists())?;
        let fresh: Vec<i64> = playlists.iter().filter(|p| self.mapped_to(p.id).is_none() && p.created_at >= from).map(|p| p.id).collect();
        if fresh.is_empty() {
            return Ok(());
        }
        self.write_config(&Change { add: fresh, ..Change::default() }, false)
    }

    /// The lists of a phone's that this computer's copies were taken from, by the mirror id this computer gave each (sync-v1
    /// §5.2 `from`), and those that another device's playlists turned out to be here ([`Record::copies`]), while the settings say
    /// nothing of them. Not one that became another device's playlist as the same songs: that is theirs to say.
    fn taken_from(&self, playlists: &[LocalPlaylist]) -> BTreeMap<String, String> {
        let ours = |mid: &String| self.r.mine.contains(mid) || (self.r.copies.contains(mid) && !self.cfg.from.contains_key(mid));
        let given: BTreeMap<i64, &String> = self.r.map.iter().filter(|(mid, _)| ours(mid)).map(|(mid, pid)| (*pid, mid)).collect();
        playlists.iter().filter_map(|p| Some((given.get(&p.id)?.to_string(), p.from.clone()?))).collect()
    }

    /// Settings that don't say where this computer's copies are from ([`Self::taken_from`]) get it said: they were written
    /// before this computer said it, or since by an app that leaves it out. Only settings read in this run.
    fn name_copies(&mut self) -> R<()> {
        if !self.cfg_read || !sends(self.cfg.playlists.dir) {
            return Ok(());
        }
        let playlists = self.lib(|l| l.mirror_playlists())?;
        let mut next = self.cfg.clone();
        next.from.extend(self.taken_from(&playlists));
        next.tidy_from();
        if next.from == self.cfg.from {
            return Ok(());
        }
        // Of more than fit, those that do may be said already.
        next.fit_from(&self.cfg.from);
        if next.from.iter().all(|(mid, list)| self.cfg.from.get(mid) == Some(list)) {
            return Ok(());
        }
        self.write_config(&Change::default(), false)
    }

    /// Mirror ids let go here: no mapping, no base.
    fn let_go(&mut self, mids: &[String]) {
        for mid in mids {
            self.r.let_go.insert(mid.clone());
            self.r.map.remove(mid);
            self.r.base_playlists.remove(mid);
            self.r.past_playlists.remove(mid);
            self.r.covers.base.remove(mid);
            self.r.everywhere.remove(mid);
        }
    }

    /// The shared choice written without the playlists let go here, before anything is applied, so none comes back. A mapped
    /// playlist gone with no recorded choice is let go; a delete intent whose playlist is still here long after is stale.
    fn settle_let_go(&mut self) -> R<()> {
        let w = self.wall();
        let mut stale = Vec::new();
        for (mid, at) in self.r.everywhere.clone() {
            if let Some(pid) = self.r.map.get(&mid).copied()
                && w - at.wall() >= STALE_INTENT_MS
                && self.lib(|l| l.mirror_playlist(pid))?.is_some()
            {
                stale.push(mid);
            }
        }
        for mid in stale {
            self.r.everywhere.remove(&mid);
        }
        let mut gone = Vec::new();
        for (mid, pid) in self.r.map.clone() {
            if self.cfg.ids.contains(&mid) && !self.r.everywhere.contains_key(&mid) && self.lib(|l| l.mirror_playlist(pid))?.is_none() {
                gone.push(mid);
            }
        }
        if !gone.is_empty() {
            self.let_go(&gone);
        }
        let pending: Vec<String> = self.r.let_go.iter().filter(|m| self.cfg.ids.contains(m)).cloned().collect();
        if pending.is_empty() {
            self.r.let_go.clear();
            return Ok(());
        }
        self.write_config(&Change { remove: pending, ..Change::default() }, false)?;
        let ids = self.cfg.ids.clone();
        self.r.let_go.retain(|m| ids.contains(m));
        Ok(())
    }

    // -------------------------------------------------------------------------------------------- pull

    fn pending_likes(&mut self) -> R<Option<SongIndex<()>>> {
        if !self.joined_now(Kind::Likes) || !sends(self.cfg.likes.dir) {
            return Ok(None);
        }
        let liked = self.liked()?;
        let diff = diff_likes(&self.r.base_likes, &liked, &Hlc(0, 0, self.me().to_string()), None);
        Ok(Some(index(&diff.into_iter().map(|d| d.s).collect::<Vec<_>>())))
    }

    fn pull(&mut self) -> R<()> {
        let snap = self.info["snapshot"].clone();
        if snap["parts"].as_i64().unwrap_or(0) > 0 {
            let upto = snap["uptoSeq"].as_i64().unwrap_or(0);
            let epoch = snap["epoch"].as_i64().unwrap_or(-1);
            // A snapshot now covers what this computer couldn't read, written by a device that could: the view starts from it.
            let closes = self.r.gaps.iter().max().is_some_and(|g| *g <= upto) && self.data_key(epoch).is_some();
            if self.r.seen < upto || closes {
                self.read_snapshot(&snap)?;
                self.save()?;
            }
        }
        // A record saved before covers read the log past `plCover` ops without keeping them: once, for them alone (sync-v1 §12.4).
        if self.r.covers.upto < self.r.seen {
            self.catch_up_covers()?;
            self.save()?;
        }
        // A record saved before like origins were kept read the log's likes without them: once, their origins alone (sync-v1
        // §7.1 rule 10), before the rest of the pull.
        if self.r.likes_upto < self.r.seen {
            self.catch_up_likes()?;
            self.save()?;
        }
        // Saved after each page applied whole (its writes to the library are done), and up to an entry that stops a page before
        // anything of it is applied (a key to settle, a newer format): a run that stops later keeps them, so a change the
        // listener makes here before the next run is read against them, and never undone by an entry read again over it
        // (sync-v1 §5.4 "Saving a run").
        for _ in 0..LOG_PAGES {
            let path = format!("/spaces/{}/log/after/{}", self.sid(), self.r.seen);
            let page = match self.call("GET", &path, None, None) {
                Ok((_, page)) => page,
                Err(Stop::Api(r)) if r.code == "snapshot" => {
                    self.info = self.space()?;
                    let again = self.info["snapshot"].clone();
                    if again["parts"].as_i64().unwrap_or(0) < 1 {
                        return Err(Stop::Api(r));
                    }
                    self.read_snapshot(&again)?;
                    self.save()?;
                    continue;
                }
                Err(e) => return Err(e),
            };
            let entries = page["entries"].as_array().cloned().unwrap_or_default();
            let from = self.r.seen;
            for e in &entries {
                let (Some(seq), Some(device), Ok(env)) =
                    (e["seq"].as_i64(), e["device"].as_str(), serde_json::from_value::<Envelope>(e["env"].clone()))
                else {
                    return Err(Stop::Bad("bad log entry".into()));
                };
                if seq <= self.r.seen {
                    continue;
                }
                let entry = Entry { seq, device: device.to_string(), server_at: e["serverAt"].as_i64().unwrap_or(0), env };
                match self.apply_entry(&entry, false) {
                    Ok(()) => {}
                    // An entry that stops before anything of it is applied (a key to settle, a newer format): the entries before
                    // it on the page are, and are kept so.
                    Err(stop @ (Stop::Settle | Stop::Newer)) => {
                        if self.r.seen > from {
                            self.save()?;
                        }
                        return Err(stop);
                    }
                    Err(stop) => return Err(stop),
                }
            }
            self.save()?;
            if page["more"].as_bool() != Some(true) || entries.is_empty() {
                break;
            }
        }
        Ok(())
    }

    /// One log entry. `sent_here`: the batch this run just posted (its ops are the library's already).
    fn apply_entry(&mut self, e: &Entry, sent_here: bool) -> R<()> {
        let key = self.key_or_settle(e.env.e)?;
        // A batch of this computer's own that landed and moved the base (another device's came first): the library has it.
        let sent_here = sent_here || (e.device == self.m.device && self.r.own_seqs.remove(&e.seq));
        if key.is_none() && !self.r.gaps.contains(&e.seq) {
            self.r.gaps.push(e.seq); // sealed under a key this computer never had: a gap
        }
        let mut batch = None;
        if let Some(key) = key
            && let Ok(doc) = open(&key, self.sid(), place::LOG, &e.env)
        {
            match read_ops(&doc, self.wall()) {
                Ok(b) => batch = Some(b),
                Err(WireError::Newer(_)) => return Err(Stop::Newer), // nothing applied, nothing lost: the log keeps it
                Err(WireError::Bad(_)) => {}
            }
        }
        self.r.log_bytes += e.env.c.len() as i64;
        if let Some((device, ops)) = batch
            && device == e.device
        {
            let ops: Vec<MirrorOp> = ops
                .into_iter()
                .filter(|op| match op {
                    MirrorOp::Play { played_at, .. } => *played_at <= e.server_at + MAX_FUTURE_MS,
                    other => other.stamp().is_none_or(|s| !from_the_future(s, e.server_at)),
                })
                .collect();
            let w = self.wall();
            for op in &ops {
                if let Some(s) = op.stamp() {
                    self.r.last = Some(hlc_recv(self.r.last.as_ref(), s, w, &self.m.device));
                }
            }
            let from_phone = self.is_phone(&device);
            let was_deleted: Vec<String> = ops
                .iter()
                .filter_map(|o| match o {
                    MirrorOp::Pl(p) if self.r.view.playlists.get(&p.id).is_some_and(|v| v.items.is_none()) => Some(p.id.clone()),
                    _ => None,
                })
                .collect();
            self.r.view = super::view::apply_batch(&self.r.view, &device, e.seq, &ops, from_phone);
            self.come_back(&was_deleted);
            self.cover_ops(e.seq, &ops);
            if device != self.me() {
                self.apply_to_library(&device, &ops, from_phone, false)?;
            } else if !sent_here {
                // A batch of this computer's own that its record never saw: a library copy put back, or a run cut short after
                // the batch landed. Taken as anyone's, so the library catches up with what it had sent, and nothing goes twice.
                self.apply_to_library(&device, &ops, from_phone, true)?;
            }
        }
        // Covers kept up to here only when they were up to the entry before: a catch-up cut short reads on from where it got to.
        if self.r.covers.upto >= self.r.seen {
            self.r.covers.upto = self.r.covers.upto.max(e.seq);
        }
        // Like origins the same way (sync-v1 §7.1 rule 10: `likesUpto` moves with the pull only while it is at `seen`).
        if self.r.likes_upto >= self.r.seen {
            self.r.likes_upto = self.r.likes_upto.max(e.seq);
        }
        self.r.seen = e.seq;
        Ok(())
    }

    /// A snapshot (this computer is behind it): the view starts from it, and what this computer receives is applied.
    /// The space's snapshot, read and opened; None when it is under a key this computer never held.
    pub(super) fn fetch_snapshot(&mut self, meta: &Value) -> R<Option<MirrorState>> {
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

    fn read_snapshot(&mut self, meta: &Value) -> R<()> {
        let upto = meta["uptoSeq"].as_i64().unwrap_or(0);
        let epoch = meta["epoch"].as_i64().unwrap_or(-1);
        let Some(st) = self.fetch_snapshot(meta)? else {
            // Under a key from before this computer had it: it goes on from after it, with a gap there.
            if !self.r.gaps.contains(&upto) {
                self.r.gaps.push(upto);
            }
            self.r.seen = self.r.seen.max(upto);
            self.r.snap_upto = upto;
            self.r.own_seqs.retain(|s| *s > upto);
            return Ok(());
        };
        let was_deleted: Vec<String> = self.r.view.playlists.iter().filter(|(_, v)| v.items.is_none()).map(|(id, _)| id.to_string()).collect();
        // The view the snapshot gives, filled with the origins the view it replaces held for the same records (rule 9).
        self.r.view = view_from_state(&st, Some(&self.r.view));
        self.come_back(&was_deleted);
        self.snapshot_covers(&st);
        self.r.covers.upto = st.upto_seq;
        // The snapshot's likes are read with their origins here: the base and the library fill from them below (rule 4).
        self.r.likes_upto = st.upto_seq;
        let me = self.me().to_string();
        if self.joined_now(Kind::Likes) && applies(self.cfg.likes.dir) && st.upto_seq > self.cfg.likes.since {
            let ops: Vec<LikeRec<MSong>> = st.likes.iter().map(|l| LikeRec::new(l.s.clone(), l.on, l.at.clone(), l.liked_on)).collect();
            self.apply_like_ops(&ops)?;
        }
        if self.joined_now(Kind::Plays) && applies(self.cfg.plays.dir) && st.upto_seq > self.cfg.plays.since {
            if st.plays_cleared_before > self.r.clear_mark {
                // A clear for every device this computer didn't see happen: other devices' plays before it go; its own stay.
                // The library first, then the marks that say it happened.
                let before = st.plays_cleared_before;
                self.lib(|l| l.mirror_drop_others_before(before))?;
                self.r.clear_mark = before;
                self.r.base_plays.cleared_before = self.r.base_plays.cleared_before.max(before);
            }
            let mark = self.r.clear_mark;
            let adds: Vec<PlayRec<MSong>> = st
                .plays
                .iter()
                .filter(|p| p.device != me && p.played_at >= mark)
                .map(|p| PlayRec { s: p.s.clone(), played_at: p.played_at, origin: Some(p.device.clone()) })
                .collect();
            self.add_plays(&adds)?;
            // This computer's own plays the snapshot holds are in the space: never sent again.
            let floor = self.r.base_plays.floor;
            for p in st.plays.iter().filter(|p| p.device == me && p.played_at >= floor) {
                self.r.base_plays.ids.insert(play_id(&p.s, p.played_at));
            }
        }
        if self.joined_now(Kind::Playlists) && st.upto_seq > self.cfg.playlists.since && applies(self.cfg.playlists.dir) {
            let mut arriving: Vec<(PlOp, String)> = Vec::new();
            for p in &st.playlists {
                if !self.cfg.ids.contains(&p.id) || p.ro {
                    continue;
                }
                let op = PlOp {
                    id: p.id.clone(),
                    at: p.at.clone(),
                    parent: Some(p.hash.clone()),
                    name: p.name.clone(),
                    items: p.items.clone(),
                    follow: p.follow.clone(),
                    ro: p.ro,
                };
                arriving.push((op, p.hash.clone()));
            }
            let mut adopted = self.adopt_arriving(&arriving)?;
            for (op, hash) in &arriving {
                if !adopted.remove(&op.id) {
                    self.apply_pl(op, hash, false)?;
                }
            }
        }
        self.r.seen = st.upto_seq;
        self.r.snap_upto = st.upto_seq;
        self.r.snap_epoch = self.r.snap_epoch.max(epoch);
        self.r.log_bytes = 0;
        self.r.gaps.retain(|g| *g > st.upto_seq);
        self.r.own_seqs.retain(|s| *s > st.upto_seq);
        Ok(())
    }

    fn add_plays(&mut self, plays: &[PlayRec<MSong>]) -> R<()> {
        if plays.is_empty() {
            return Ok(());
        }
        if self.lib(|l| l.mirror_add_plays(plays))? > 0 {
            self.h.wrote();
        }
        Ok(())
    }

    /// What another device wrote, applied here on this computer's directions. `own`: a batch of this computer's own read back
    /// (its plays are in the space already: they join the base, and go nowhere here).
    fn apply_to_library(&mut self, device: &str, ops: &[MirrorOp], from_phone: bool, own: bool) -> R<()> {
        if self.joined_now(Kind::Likes) && applies(self.cfg.likes.dir) {
            let likes: Vec<LikeRec<MSong>> = ops
                .iter()
                .filter_map(|o| match o {
                    MirrorOp::Like { s, on, at, liked_on } => Some(LikeRec::new(s.clone(), *on, at.clone(), *liked_on)),
                    _ => None,
                })
                .collect();
            if !likes.is_empty() {
                self.apply_like_ops(&likes)?;
            }
        }
        if self.joined_now(Kind::Plays) && applies(self.cfg.plays.dir) {
            if own {
                let floor = self.r.base_plays.floor;
                for o in ops {
                    if let MirrorOp::Play { s, played_at } = o
                        && *played_at >= floor
                    {
                        self.r.base_plays.ids.insert(play_id(s, *played_at));
                    }
                }
            } else {
                let mut adds: Vec<PlayRec<MSong>> = Vec::new();
                for o in ops {
                    match o {
                        MirrorOp::Play { s, played_at } => {
                            if *played_at >= self.r.clear_mark {
                                adds.push(PlayRec { s: s.clone(), played_at: *played_at, origin: Some(device.to_string()) });
                            }
                        }
                        MirrorOp::ClearPlays { before, all, .. } => {
                            self.add_plays(&std::mem::take(&mut adds))?;
                            let before = *before;
                            if *all {
                                // "Also on this computer": the listener chose to clear its History too, up to that moment.
                                if before > self.r.clear_mark {
                                    let floor = self.r.base_plays.covered_from;
                                    self.lib(|l| l.mirror_drop_plays_before(before, floor))?;
                                    self.h.wrote();
                                    self.r.clear_mark = before;
                                }
                                self.r.base_plays.cleared_before = self.r.base_plays.cleared_before.max(before.min(self.r.clear_mark));
                            } else {
                                let origin = device.to_string();
                                self.lib(|l| l.mirror_drop_plays_from(&origin, before))?;
                            }
                        }
                        _ => {}
                    }
                }
                self.add_plays(&adds)?;
            }
        }
        if self.cfg.playlists.dir != Dir::Off && self.joined_now(Kind::Playlists) && applies(self.cfg.playlists.dir) {
            let mut arriving: Vec<(PlOp, String)> = Vec::new();
            for o in ops {
                let MirrorOp::Pl(p) = o else { continue };
                // Read-only (a service's, synced on the phone) waits for phase A5 on this computer.
                if !self.cfg.ids.contains(&p.id) || p.ro {
                    continue;
                }
                arriving.push((p.clone(), playlist_hash(&p.name, p.items.as_deref(), p.follow.as_ref())));
            }
            // "Same songs = one" first; the version a playlist here became is not applied again (later ones of its id are).
            let mut adopted = self.adopt_arriving(&arriving)?;
            for (p, hash) in &arriving {
                if !adopted.remove(&p.id) {
                    self.apply_pl(p, hash, from_phone)?;
                }
            }
        }
        Ok(())
    }

    /// Remote like ops (sync-v1 §7.1 rule 4): the base takes the newer stamp, on and origins together; the library follows
    /// (each record's own song, with the record's origins in place of its own: rule 8). A record of the same stamp read
    /// again fills the base's unknown origins, and the library's where it holds that song's like unknown. Songs changed here
    /// and not sent yet are left as they are here.
    fn apply_like_ops(&mut self, ops: &[LikeRec<MSong>]) -> R<()> {
        let mut recs = self.r.base_likes.clone();
        let mut idx: SongIndex<usize> = SongIndex::new();
        for (i, x) in recs.iter().enumerate() {
            idx.add(&x.s, i);
        }
        let mut touched: Vec<usize> = Vec::new();
        let mut filled: Vec<usize> = Vec::new();
        let mut seen = HashSet::new();
        for op in ops {
            let liked_on = if op.on { op.liked_on } else { None };
            let i = match idx.find(&op.s).copied() {
                None => {
                    let i = recs.len();
                    idx.add(&op.s, i);
                    recs.push(LikeRec::new(op.s.clone(), op.on, op.at.clone(), liked_on));
                    i
                }
                Some(i) => match like_over((&recs[i].at, recs[i].on, recs[i].liked_on), (&op.at, op.on, liked_on)) {
                    LikeOver::Replace => {
                        recs[i] = LikeRec::new(recs[i].s.clone(), op.on, op.at.clone(), liked_on);
                        i
                    }
                    LikeOver::Fill => {
                        recs[i].liked_on = liked_on;
                        if !self.pending.as_ref().is_some_and(|p| p.has(&op.s)) {
                            filled.push(i);
                        }
                        continue;
                    }
                    LikeOver::Nothing => continue,
                },
            };
            if !self.pending.as_ref().is_some_and(|p| p.has(&op.s)) && seen.insert(i) {
                touched.push(i);
            }
        }
        let on: Vec<(MSong, Option<Origins>)> =
            touched.iter().filter(|i| recs[**i].on).map(|i| (recs[*i].s.clone(), recs[*i].liked_on)).collect();
        let off: Vec<MSong> = touched.iter().filter(|i| !recs[**i].on).map(|i| recs[*i].s.clone()).collect();
        // The library first: the base says these are applied only once they are (else the next diff sends the opposite).
        self.set_likes(&on, &off)?;
        // A record replaced later in the same ops is the library's as replaced: a fill of it no longer stands.
        let fills: Vec<(MSong, Origins)> = filled
            .iter()
            .filter(|i| !seen.contains(*i))
            .filter_map(|i| Some((recs[*i].s.clone(), recs[*i].liked_on?)))
            .collect();
        self.fill_likes_here(&fills)?;
        self.r.base_likes = recs;
        Ok(())
    }

    /// Origins filled in (rules 4 and 10): the library's likes of these songs whose origins are unknown take them.
    fn fill_likes_here(&mut self, fills: &[(MSong, Origins)]) -> R<()> {
        if fills.is_empty() {
            return Ok(());
        }
        if self.lib(|l| l.mirror_fill_likes(fills))? > 0 {
            self.h.wrote();
        }
        Ok(())
    }

    /// This computer's version of mirrored playlist `mid` and its hash, or None when it has none.
    fn local_version(&mut self, mid: &str) -> R<Option<(PlVersion<MSong>, String)>> {
        let Some(pid) = self.r.map.get(mid).copied() else { return Ok(None) };
        let Some(v) = self.lib(|l| l.mirror_playlist(pid))? else { return Ok(None) };
        Ok(Some(self.version_of(mid, &v)))
    }

    fn version_of(&self, mid: &str, v: &LocalVersion) -> (PlVersion<MSong>, String) {
        let me = self.me().to_string();
        let mut pv = PlVersion { name: v.name.clone(), items: Some(v.items.clone()), follow: v.follow.clone(), ro: false, at: Hlc(0, 0, me.clone()) };
        let base = self.r.base_playlists.get(mid);
        pv.at = match base {
            Some(b) if same_version(&pv, &b.version()) => b.at.clone(),
            _ => {
                let edited = (v.updated_at > 0).then(|| Hlc(v.updated_at + self.client.offset(), 0, me.clone()));
                local_version_at(base.map(|b| &b.at), edited.as_ref(), self.r.last.as_ref(), self.wall(), &me)
            }
        };
        let hash = version_hash(&pv);
        (pv, hash)
    }

    fn apply_pl(&mut self, op: &PlOp, hash: &str, from_phone: bool) -> R<()> {
        if self.r.let_go.contains(&op.id) {
            return Ok(()); // let go here: the shared choice drops it this run; nothing brings it back
        }
        if let Some(chosen) = self.r.everywhere.get(&op.id) {
            // Deleted here for every device, not sent yet: an older remote edit loses (the delete goes); a newer one wins.
            if op.at <= *chosen {
                return Ok(());
            }
            self.r.everywhere.remove(&op.id);
        }
        let local = self.local_version(&op.id)?;
        let base_rec = self.r.base_playlists.get(&op.id).cloned();
        let base = base_rec.as_ref().map(BasePl::version);
        // An op that didn't start from this base ran concurrently with it: merged against the version it did start from.
        let ancestor = op
            .parent
            .as_ref()
            .filter(|p| base_rec.as_ref().is_some_and(|b| b.hash != **p))
            .and_then(|p| self.r.past_playlists.get(&op.id).and_then(|past| past.iter().rev().find(|b| b.hash == *p)).map(BasePl::version));
        let remote = PlVersion { name: op.name.clone(), items: op.items.clone(), follow: op.follow.clone(), ro: op.ro, at: op.at.clone() };
        let res = merge_playlist(&PlMergeInput {
            phone: false,
            base: base.as_ref(),
            base_hash: base_rec.as_ref().map(|b| b.hash.as_str()),
            ancestor: ancestor.as_ref(),
            local: local.as_ref().map(|(v, h)| (v, h.as_str())),
            remote: PlRemote { v: &remote, parent: op.parent.as_deref(), from_phone },
        });
        let mut delete_here = None;
        if matches!(res.action, PlAction::Take | PlAction::Merge) {
            let mapped = self.r.map.get(&op.id).copied();
            match res.local.as_ref().and_then(|v| v.items.as_ref().map(|items| (v, items))) {
                None => {
                    if let Some(pid) = mapped {
                        // Deleted everywhere by another device: unmapped, its base moved and the playlist deleted in one
                        // transaction (below). Apart, a stop between them left the playlist here unmapped, and the next run
                        // sent it to every device as a new one.
                        self.r.map.remove(&op.id);
                        delete_here = Some(pid);
                    }
                }
                Some((v, items)) => {
                    let version = LocalVersion { name: v.name.clone(), items: items.clone(), follow: v.follow.clone(), ..LocalVersion::default() };
                    let id = op.id.clone();
                    let pid = self.lib(|l| l.mirror_put_playlist(mapped, &id, &version))?;
                    self.r.map.retain(|m, p| *p != pid || *m == op.id);
                    self.r.map.insert(op.id.clone(), pid);
                    self.h.wrote();
                }
            }
        }
        // An ignored op keeps the old base.
        let moved = res.base != base;
        if moved {
            match res.base {
                None => {
                    self.r.base_playlists.remove(&op.id);
                    self.r.past_playlists.remove(&op.id);
                    self.r.covers.base.remove(&op.id);
                }
                Some(nb) => {
                    let next = BasePl { name: nb.name, items: nb.items, follow: nb.follow, ro: nb.ro, at: nb.at, hash: hash.to_string() };
                    self.move_base(&op.id, next);
                }
            }
        }
        if let Some(pid) = delete_here {
            self.save_deleting(pid)?;
            self.h.wrote();
        }
        // Both sides switched on a playlist of one name at once: this computer's copy becomes "Night drive (computer)".
        if moved && res.action == PlAction::Take && op.parent.is_none() && op.items.is_some() {
            self.rename_clash(&op.id, &op.name)?;
        }
        Ok(())
    }

    /// "Same songs = one" (sync-v1 §7.4): which of `here` (this computer's playlists with no mirror id, in the library's order)
    /// become one of the space's chosen playlists `there` (in `playlists.ids` order), by [`adopt_playlists`]. Offered are only
    /// versions this computer never agreed on: no playlist here mirrors it, no base, no delete of its own waiting, not let go
    /// (so a playlist it held and lost is never filled again from a copy here). Only a playlist with the name and follow of an
    /// offered one is read whole (the rule needs its songs; the others can't match). `(playlist id, mirror id, its version)`.
    fn adoption(&mut self, here: &[LocalPlaylist], there: &[(String, ViewPl)]) -> R<Vec<(i64, String, ViewPl)>> {
        let offered: Vec<&(String, ViewPl)> = there
            .iter()
            .filter(|(id, v)| {
                v.items.is_some()
                    && !v.ro
                    && !self.r.map.contains_key(id)
                    && !self.r.base_playlists.contains_key(id)
                    && !self.r.everywhere.contains_key(id)
                    && !self.r.let_go.contains(id)
            })
            .collect();
        if here.is_empty() || offered.is_empty() {
            return Ok(Vec::new());
        }
        let wanted: HashSet<(String, Option<String>)> =
            offered.iter().map(|(_, v)| (fold(&v.name), v.follow.as_ref().map(|f| f.id.clone()))).collect();
        let mut cands: Vec<(i64, LocalVersion)> = Vec::new();
        for p in here {
            if self.mapped_to(p.id).is_some() || !wanted.contains(&(fold(&p.name), p.follow.as_ref().map(|f| f.id.clone()))) {
                continue;
            }
            let id = p.id;
            // One holding songs the mirror doesn't carry (a file with no tags) is never the same songs: it stays its own.
            if let Some(v) = self.lib(|l| l.mirror_playlist(id))?
                && v.held == 0
            {
                cands.push((id, v));
            }
        }
        let locals: Vec<AdoptHere<MSong>> = cands
            .iter()
            .map(|(_, v)| AdoptHere { name: &v.name, items: &v.items, follow: v.follow.as_ref().map(|f| f.id.as_str()), mirror_id: None, ro: false })
            .collect();
        let accounts: Vec<AdoptThere<MSong>> = offered
            .iter()
            .map(|(id, v)| AdoptThere { id, name: &v.name, items: v.items.as_deref(), follow: v.follow.as_ref().map(|f| f.id.as_str()), ro: v.ro })
            .collect();
        let to = adopt_playlists(&locals, &accounts);
        let mut out = Vec::new();
        for (mid, (pid, _)) in to.into_iter().zip(&cands) {
            let Some(mid) = mid else { continue };
            if let Some((_, v)) = offered.iter().find(|(id, _)| *id == mid) {
                out.push((*pid, mid, v.clone()));
            }
        }
        Ok(out)
    }

    /// Playlist `pid` becomes the space's playlist `mid` at version `v`: the space's name and songs (in its order) and the mirror
    /// id in one library write first, and only then the mapping and `v` as the base. So the next diff finds it equal to its base
    /// and sends nothing; a base moved while the old songs were still here would read the space's extra songs as removed here.
    fn adopt_one(&mut self, pid: i64, mid: &str, v: &ViewPl) -> R<()> {
        let Some(items) = v.items.clone() else { return Ok(()) };
        let version = LocalVersion { name: v.name.clone(), items, follow: v.follow.clone(), ..LocalVersion::default() };
        let put = self.lib(|l| l.mirror_put_playlist(Some(pid), mid, &version))?;
        self.r.map.retain(|m, p| *p != put || m == mid);
        self.r.map.insert(mid.to_string(), put);
        let base = BasePl { name: v.name.clone(), items: v.items.clone(), follow: v.follow.clone(), ro: false, at: v.at.clone(), hash: v.hash.clone() };
        self.move_base(mid, base);
        self.h.wrote();
        // Kept at once: the playlist here already carries the mirror id, and its base must not wait for a save point a
        // failure later in the run would skip.
        self.save()
    }

    /// "Same songs = one" as the space's playlists arrive (joined, pulled, read from a snapshot): each arriving one, the first
    /// version of its id, is offered in `playlists.ids` order to this computer's playlists with no mirror id. The ids one became:
    /// the space's version is here with it as the base, so that version is not applied again.
    fn adopt_arriving(&mut self, arriving: &[(PlOp, String)]) -> R<HashSet<String>> {
        let mut done = HashSet::new();
        if arriving.is_empty() || !applies(self.cfg.playlists.dir) {
            return Ok(done);
        }
        let mut first: BTreeMap<&str, &(PlOp, String)> = BTreeMap::new();
        for a in arriving {
            first.entry(a.0.id.as_str()).or_insert(a);
        }
        let offered: Vec<(String, ViewPl)> = self
            .cfg
            .ids
            .iter()
            .filter_map(|id| {
                first.get(id.as_str()).map(|(op, hash)| {
                    let v = ViewPl {
                        name: op.name.clone(),
                        items: op.items.clone(),
                        follow: op.follow.clone(),
                        ro: op.ro,
                        at: op.at.clone(),
                        hash: hash.clone(),
                        seq: 0,
                    };
                    (id.clone(), v)
                })
            })
            .collect();
        let here: Vec<LocalPlaylist> = self.lib(|l| l.mirror_playlists())?.into_iter().filter(|p| self.mapped_to(p.id).is_none()).collect();
        for (pid, mid, v) in self.adoption(&here, &offered)? {
            self.adopt_one(pid, &mid, &v)?;
            done.insert(mid);
        }
        Ok(done)
    }

    fn rename_clash(&mut self, theirs: &str, name: &str) -> R<()> {
        let ids = self.cfg.ids.clone();
        let playlists: Vec<LocalPlaylist> = self.lib(|l| l.mirror_playlists())?;
        let mid_of = |p: &LocalPlaylist| self.r.map.iter().find(|(_, id)| **id == p.id).map(|(m, _)| m.clone());
        let Some(mine) = playlists.iter().find(|p| {
            mid_of(p).is_some_and(|m| m != theirs && self.r.mine.contains(&m) && ids.contains(&m)) && fold(&p.name) == fold(name)
        }) else {
            return Ok(());
        };
        let taken: Vec<String> =
            playlists.iter().filter(|x| x.id != mine.id && mid_of(x).is_some_and(|m| ids.contains(&m))).map(|x| x.name.clone()).collect();
        let renamed = combined_name(&mine.name, &taken, WORD);
        let (id, now) = (mine.id, self.h.now());
        self.lib(|l| l.mirror_rename_playlist(id, &renamed, now))?;
        self.h.wrote();
        Ok(())
    }

    /// `mid`'s base becomes `next`; the one it replaces joins the last [`PAST_BASES`] kept.
    fn move_base(&mut self, mid: &str, next: BasePl) {
        if let Some(old) = self.r.base_playlists.get(mid).cloned()
            && old.hash != next.hash
        {
            let past = self.r.past_playlists.entry(mid.to_string()).or_default();
            past.retain(|b| b.hash != old.hash);
            past.push(old);
            let cut = past.len().saturating_sub(PAST_BASES);
            past.drain(..cut);
        }
        self.r.base_playlists.insert(mid.to_string(), next);
    }

    // -------------------------------------------------------------------------------------------- first merge

    fn join(&mut self) -> R<()> {
        for k in Kind::ALL {
            let kc = self.cfg.of(k).clone();
            if kc.dir == Dir::Off {
                self.r.joined.remove(&k);
                if k == Kind::Likes {
                    self.r.question = None;
                    self.r.answer = None;
                    self.r.waiting = false;
                }
                continue;
            }
            if self.r.joined.get(&k) == Some(&kc.since) {
                continue;
            }
            match k {
                Kind::Likes => self.join_likes(&kc)?,
                Kind::Plays => self.join_plays(&kc)?,
                Kind::Playlists => self.join_playlists(&kc)?,
            }
        }
        Ok(())
    }

    fn join_likes(&mut self, kc: &KindConfig) -> R<()> {
        if !applies(kc.dir) {
            // Sent only: everything here goes; the others decide how to combine it.
            self.r.base_likes.clear();
            self.joined_kind(Kind::Likes);
            return Ok(());
        }
        let view = since_filter(&self.r.view, &self.cfg);
        // An account's space (§11.6): wait for the mark of whoever turned likes on, unless that is this computer, or is unknown
        // or no longer one of the devices.
        let mut members: Vec<String> = self.info["devices"].as_array().map(|d| d.iter().filter_map(|x| x["id"].as_str().map(str::to_string)).collect()).unwrap_or_default();
        members.extend(self.m.roster.keys().cloned());
        members.extend(self.m.members.clone().unwrap_or_default());
        let wait = account_likes_wait(self.me(), kc.by.as_deref(), &members);
        self.r.waiting = wait.is_some_and(|w| !view.joined.contains(&join_mark(Kind::Likes, kc.since, &w)));
        if self.r.waiting {
            self.r.question = None;
            return Ok(());
        }
        let there_on: Vec<(MSong, Option<Origins>)> = view.likes.iter().filter(|l| l.on).map(|l| (l.s.clone(), l.liked_on)).collect();
        let there: Vec<MSong> = there_on.iter().map(|(s, _)| s.clone()).collect();
        let here_on = self.liked()?;
        let here: Vec<MSong> = here_on.iter().map(|l| l.s.clone()).collect();
        let n = first_merge_counts(&here, &there);
        // An answer applies only while the counts the listener saw still hold; else ask again with the new ones.
        let answer = self.r.answer.clone().filter(|a| a.since == kc.since && a.here == n.a && a.there == n.b && a.both == n.both);
        let reasked = self.r.answer.as_ref().is_some_and(|a| a.since == kc.since) && answer.is_none();
        if answer.is_none() {
            self.r.answer = None;
        }
        // Not asked when combining is the only outcome (sync-v1 §7.4): the account has none, or already holds every like here
        // (then Combine only takes the account's extras, which "Use the account's" would do too).
        let choice = if there.is_empty() || n.only_a == 0 {
            Some(Choice::Combine)
        } else if here.is_empty() {
            Some(Choice::Theirs)
        } else {
            answer.map(|a| a.choice)
        };
        let choice = match choice {
            Some(Choice::Mine) if !sends(kc.dir) => None,
            c => c,
        };
        let Some(choice) = choice else {
            let changed = reasked || self.r.question.as_ref().is_some_and(|q| q.since == kc.since && q.changed_since_answer);
            self.r.question = Some(LikesQuestion {
                one_way: !sends(kc.dir),
                here: n.a,
                there: n.b,
                both: n.both,
                combined: n.combined,
                since: kc.since,
                changed_since_answer: changed,
            });
            return Ok(());
        };
        let mut here_idx: SongIndex<usize> = SongIndex::new();
        for (i, s) in here.iter().enumerate() {
            here_idx.add(s, i);
        }
        let there_idx = index(&there);
        let taken: Vec<(MSong, Option<Origins>)> = there_on.iter().filter(|(s, _)| !here_idx.has(s)).cloned().collect();
        // A song both sides hold (sync-v1 §7.1 rule 8): Combine gives it both sides' origins when both are known (else it keeps
        // its own); Use theirs gives it the space's.
        let both = |theirs: bool| -> Vec<(MSong, Option<Origins>)> {
            let mut done = HashSet::new();
            let mut out = Vec::new();
            for (s, there_o) in &there_on {
                let Some(i) = here_idx.find(s).copied() else { continue };
                if !done.insert(i) {
                    continue;
                }
                let here_o = here_on[i].liked_on;
                let now = if theirs {
                    *there_o
                } else {
                    match (here_o, there_o) {
                        (Some(h), Some(t)) => Some(h.with(*t)),
                        _ => here_o,
                    }
                };
                if now != here_o {
                    out.push((here_on[i].s.clone(), now));
                }
            }
            out
        };
        match choice {
            Choice::Combine => {
                let mut on = taken;
                on.extend(both(false));
                self.set_likes(&on, &[])?
            }
            Choice::Theirs => {
                let mut on = taken;
                on.extend(both(true));
                let gone: Vec<MSong> = here.iter().filter(|s| !there_idx.has(*s)).cloned().collect();
                self.set_likes(&on, &gone)?
            }
            // The library stays; the diff sends this computer's likes and an unlike for each extra there. Confirmed by the
            // listener, so the mass-removal hold doesn't catch it.
            Choice::Mine => self.allow_removals = true,
        }
        self.r.base_likes = view.likes.iter().map(|l| LikeRec::new(l.s.clone(), l.on, l.at.clone(), l.liked_on)).collect();
        self.joined_kind(Kind::Likes);
        self.r.question = None;
        self.r.answer = None;
        self.pending = None;
        Ok(())
    }

    fn join_plays(&mut self, kc: &KindConfig) -> R<()> {
        let view = since_filter(&self.r.view, &self.cfg);
        let me = self.me().to_string();
        // Plays are a grow-only set: the first merge always combines.
        if applies(kc.dir) {
            if view.cleared_before > self.r.clear_mark {
                // Older plays from other devices don't come in, and the ones already here go; this computer's own stay. The
                // library first, then the mark.
                let before = view.cleared_before;
                self.lib(|l| l.mirror_drop_others_before(before))?;
                self.r.clear_mark = before;
            }
            let mark = self.r.clear_mark;
            let adds: Vec<PlayRec<MSong>> = view
                .plays
                .iter()
                .filter(|p| p.device != me && p.played_at >= mark)
                .map(|p| PlayRec { s: p.s.clone(), played_at: p.played_at, origin: Some(p.device.clone()) })
                .collect();
            self.add_plays(&adds)?;
        }
        // Only the newest 5,000 of this computer's own plays go on a first merge; older ones count as in the base.
        let floor = self.lib(|l| l.mirror_own_play_at(FIRST_PLAYS))?;
        let own: HashSet<String> = self.lib(|l| l.mirror_own_plays(floor, OWN_PLAYS_MAX))?.iter().map(|p| play_id(&p.s, p.played_at)).collect();
        let ids = view
            .plays
            .iter()
            .filter(|p| p.device == me && p.played_at >= floor)
            .map(|p| play_id(&p.s, p.played_at))
            .filter(|id| own.contains(id))
            .collect();
        self.r.base_plays = BasePlays { floor, ids, cleared_before: self.r.clear_mark, covered_from: floor };
        self.joined_kind(Kind::Plays);
        Ok(())
    }

    fn join_playlists(&mut self, kc: &KindConfig) -> R<()> {
        let view = since_filter(&self.r.view, &self.cfg);
        // Joined again (turned off and on): the old base describes another time, so it goes.
        self.r.base_playlists.clear();
        self.r.past_playlists.clear();
        self.r.covers.base.clear(); // and covers: the first sync's rule again (sync-v1 §12.5)
        let ids = self.cfg.ids.clone();
        let mut arriving: Vec<(PlOp, String)> = Vec::new();
        for (id, vp) in view.playlists.iter() {
            // Read-only ones (a service's) wait for phase A5 here.
            if !ids.iter().any(|x| x == id) || self.r.let_go.contains(id) || vp.ro {
                continue;
            }
            let op = PlOp {
                id: id.to_string(),
                at: vp.at.clone(),
                parent: Some(vp.hash.clone()),
                name: vp.name.clone(),
                items: vp.items.clone(),
                follow: vp.follow.clone(),
                ro: false,
            };
            if applies(kc.dir) {
                arriving.push((op, vp.hash.clone()));
            }
        }
        // "Same songs = one" first: a playlist here that one of these holds song for song becomes it, not a second copy.
        let mut adopted = self.adopt_arriving(&arriving)?;
        for (op, hash) in &arriving {
            if !adopted.remove(&op.id) {
                self.apply_pl(op, hash, false)?;
            }
        }
        self.joined_kind(Kind::Playlists);
        Ok(())
    }

    /// This computer joined `k`: the next batch says so, so a side waiting for it can compare.
    fn joined_kind(&mut self, k: Kind) {
        let since = self.cfg.of(k).since;
        self.r.joined.insert(k, since);
        self.r.marks.retain(|(m, _)| *m != k);
        self.r.marks.push((k, since));
    }

    // -------------------------------------------------------------------------------------------- push

    fn push(&mut self) -> R<()> {
        let at = hlc_tick(self.r.last.as_ref(), self.wall(), self.me());
        let mut ops: Vec<MirrorOp> = Vec::new();
        let mut pl_bases: BTreeMap<String, BasePl> = BTreeMap::new();
        if self.joined_now(Kind::Likes) && sends(self.cfg.likes.dir) {
            // This computer decides no origin (no `owns`): it sends the origins it holds (sync-v1 §7.1 rules 6 and 8).
            let liked = self.liked()?;
            let mut like_ops = diff_likes(&self.r.base_likes, &liked, &at, None);
            // One run that would remove a big part of the likes is held for the listener to confirm.
            let offs = like_ops.iter().filter(|o| !o.on).count();
            let on_count = self.r.base_likes.iter().filter(|b| b.on).count();
            if !self.allow_removals && (offs >= MASS_REMOVALS || (offs >= MASS_REMOVALS_MIN && offs * 4 > on_count)) {
                like_ops.retain(|o| o.on);
                self.r.held_removals = offs;
            } else {
                self.r.held_removals = 0;
            }
            ops.extend(like_ops.into_iter().map(|o| MirrorOp::Like { s: o.s, on: o.on, at: o.at, liked_on: o.liked_on }));
        }
        let mut own_here: Option<HashSet<String>> = None;
        if self.joined_now(Kind::Plays) && sends(self.cfg.plays.dir) {
            let floor = self.r.base_plays.floor;
            let own = self.lib(|l| l.mirror_own_plays(floor, OWN_PLAYS_MAX))?;
            let local = PlaysState { plays: own, cleared_before: self.r.clear_mark };
            let base = PlaysBase { ids: self.r.base_plays.ids.iter().cloned().collect(), cleared_before: self.r.base_plays.cleared_before };
            for o in diff_plays(&base, &local, &at, false) {
                ops.push(match o {
                    PlayOp::Play { s, played_at } => MirrorOp::Play { s, played_at },
                    PlayOp::Clear { before, at, all } => MirrorOp::ClearPlays { before, at, all },
                });
            }
            own_here = Some(local.plays.iter().map(|p| play_id(&p.s, p.played_at)).collect());
        }
        let mut gone = Vec::new();
        if self.joined_now(Kind::Playlists) && self.cfg.playlists.dir != Dir::Off {
            for (mid, pid) in self.r.map.clone() {
                if !self.cfg.ids.contains(&mid) || self.r.let_go.contains(&mid) {
                    continue;
                }
                let base = self.r.base_playlists.get(&mid).cloned();
                let Some(v) = self.lib(|l| l.mirror_playlist(pid))? else {
                    if !self.r.everywhere.contains_key(&mid) {
                        gone.push(mid); // gone here with no choice made: let go (it stays on the other devices)
                    }
                    continue;
                };
                if !sends(self.cfg.playlists.dir) {
                    continue;
                }
                // Longer than the mirror carries, once sent: a song moved past the cap would go as removed. Held until it fits
                // (other devices' edits still come in).
                if v.over_cap && base.as_ref().is_some_and(|b| b.items.is_some()) {
                    continue;
                }
                let (pv, hash) = self.version_of(&mid, &v);
                if base.as_ref().is_some_and(|b| b.items.is_some() && same_version(&pv, &b.version()) && !b.ro) {
                    continue;
                }
                ops.push(MirrorOp::Pl(PlOp {
                    id: mid.clone(),
                    at: at.clone(),
                    parent: base.as_ref().map(|b| b.hash.clone()),
                    name: pv.name.clone(),
                    items: pv.items.clone(),
                    follow: pv.follow.clone(),
                    ro: false,
                }));
                pl_bases.insert(mid, BasePl { name: pv.name, items: pv.items, follow: pv.follow, ro: false, at: at.clone(), hash });
            }
            // Deleted everywhere: only what the listener chose so, never inferred from a playlist being gone.
            if sends(self.cfg.playlists.dir) {
                for (mid, chosen) in self.r.everywhere.clone() {
                    let live = match self.r.map.get(&mid).copied() {
                        Some(pid) => self.lib(|l| l.mirror_playlist(pid))?.is_some(),
                        None => false,
                    };
                    let base = self.r.base_playlists.get(&mid).cloned();
                    if live || !self.cfg.ids.contains(&mid) || base.as_ref().is_some_and(|b| b.items.is_none() || b.ro) {
                        continue;
                    }
                    let name = base.as_ref().map(|b| b.name.clone()).unwrap_or_default();
                    ops.push(MirrorOp::Pl(PlOp {
                        id: mid.clone(),
                        at: chosen.clone(),
                        parent: base.as_ref().map(|b| b.hash.clone()),
                        name: name.clone(),
                        items: None,
                        follow: None,
                        ro: false,
                    }));
                    let hash = playlist_hash::<MSong>(&name, None, None);
                    pl_bases.insert(mid, BasePl { name, items: None, follow: None, ro: false, at: chosen, hash });
                }
            }
        }
        // Covers (sync-v1 §12.5) and the echo (§12.4): fenced, so a cover problem never stalls the rest of the push.
        let (cover_ops, cover_bases, echoed) = self.push_covers(&at)?;
        ops.extend(cover_ops);
        self.cover_sent = cover_bases;
        let marks: Vec<(Kind, i64)> =
            self.r.marks.iter().filter(|(k, s)| self.cfg.of(*k).dir != Dir::Off && self.cfg.of(*k).since == *s).cloned().collect();
        ops.extend(marks.iter().map(|(kind, since)| MirrorOp::Joined { kind: *kind, since: *since }));
        if !gone.is_empty() {
            self.let_go(&gone);
        }
        if ops.is_empty() {
            self.r.marks.clear();
        } else {
            for o in &ops {
                if let Some(s) = o.stamp()
                    && self.r.last.as_ref().is_none_or(|l| s > l)
                {
                    self.r.last = Some(s.clone());
                }
            }
            self.send(&ops, &pl_bases)?;
            self.r.last_push_at = self.h.now();
            if echoed > 0 {
                self.r.covers.snap = self.r.covers.snap.max(echoed);
            }
        }
        self.cover_sent.clear();
        // An allowance covers this push only.
        self.allow_removals = false;
        // The plays base keeps only own plays still here, then its floor moves up (the oldest fall off it).
        if let Some(here) = own_here {
            self.r.base_plays.ids.retain(|id| here.contains(id));
            let floor = self.r.base_plays.floor.max(self.wall() - FLOOR_LAG_MS);
            self.r.base_plays.floor = floor;
            // Keyed `textKey|playedAt`: an id's time is after its last `|`.
            self.r.base_plays.ids.retain(|id| id.rsplit('|').next().and_then(|t| t.parse::<i64>().ok()).is_none_or(|t| t >= floor));
        }
        // Intents for ids no longer chosen, or already deleted, are done.
        let ids = self.cfg.ids.clone();
        let bases = self.r.base_playlists.clone();
        self.r.everywhere.retain(|mid, _| ids.contains(mid) && bases.get(mid).is_none_or(|b| b.items.is_some()));
        if !gone.is_empty() {
            self.settle_let_go()?;
        }
        Ok(())
    }

    /// Seals and posts `ops`, in as many batches as one part each needs; after each lands, the base moves by that batch and the
    /// state is saved.
    fn send(&mut self, ops: &[MirrorOp], pl_bases: &BTreeMap<String, BasePl>) -> R<()> {
        let key = self.data_key(self.m.epoch).ok_or(Stop::Settle)?;
        let mut batches: Vec<(Vec<MirrorOp>, Envelope)> = Vec::new();
        self.cut(&key, ops, &mut batches)?;
        for (batch, env) in batches {
            let body = json!({ "env": env });
            let path = format!("/spaces/{}/log", self.sid());
            let posted = match self.call("POST", &path, Some(&body), None) {
                Err(Stop::Api(r)) if r.code == "compact" => {
                    self.compact(true)?;
                    self.call("POST", &path, Some(&body), None)?.1
                }
                other => other?.1,
            };
            // The batch is next in the log: the view takes it now. Another device's came first: the next pull reads this one
            // back after it, and takes it into the view only (the base moves by it now, and changes made here since stay).
            match posted["seq"].as_i64() {
                Some(seq) if seq == self.r.seen + 1 => {
                    let server_at = posted["serverAt"].as_i64().filter(|t| *t > 0).unwrap_or_else(|| self.wall());
                    let entry = Entry { seq, device: self.me().to_string(), server_at, env };
                    self.apply_entry(&entry, true)?;
                }
                Some(seq) if seq > self.r.seen => {
                    self.r.own_seqs.insert(seq);
                }
                _ => {}
            }
            self.landed(&batch, pl_bases);
            self.save()?;
        }
        Ok(())
    }

    fn cut(&self, key: &[u8], part: &[MirrorOp], out: &mut Vec<(Vec<MirrorOp>, Envelope)>) -> R<()> {
        let env = seal(key, self.sid(), self.m.epoch, place::LOG, &ops_doc(self.me(), part)).map_err(|e| Stop::Bad(e.to_string()))?;
        if env.c.len() * 3 / 4 <= self.part_bytes + 16 || part.len() < 2 {
            out.push((part.to_vec(), env));
            return Ok(());
        }
        let half = part.len() / 2;
        self.cut(key, &part[..half], out)?;
        self.cut(key, &part[half..], out)
    }

    /// The base moves by a batch that is in.
    fn landed(&mut self, batch: &[MirrorOp], pl_bases: &BTreeMap<String, BasePl>) {
        let likes: Vec<LikeRec<MSong>> = batch
            .iter()
            .filter_map(|o| match o {
                MirrorOp::Like { s, on, at, liked_on } => Some(LikeRec::new(s.clone(), *on, at.clone(), *liked_on)),
                _ => None,
            })
            .collect();
        if !likes.is_empty() {
            self.r.base_likes = apply_likes(&self.r.base_likes, &likes);
        }
        for o in batch {
            match o {
                MirrorOp::Play { s, played_at } => {
                    self.r.base_plays.ids.insert(play_id(s, *played_at));
                }
                MirrorOp::ClearPlays { .. } => {
                    self.r.base_plays.cleared_before = self.r.base_plays.cleared_before.max(self.r.clear_mark);
                }
                MirrorOp::Pl(p) => {
                    if let Some(b) = pl_bases.get(&p.id) {
                        self.move_base(&p.id, b.clone());
                    }
                    if p.items.is_none() {
                        // Deleted everywhere and sent: nothing here maps to it any more, and its id stays chosen, so every
                        // device that reads the delete applies it.
                        self.r.everywhere.remove(&p.id);
                        self.r.map.remove(&p.id);
                    }
                }
                MirrorOp::Joined { kind, since } => self.r.marks.retain(|(k, s)| !(k == kind && s == since)),
                MirrorOp::Cover(c) => self.cover_landed(c),
                MirrorOp::Like { .. } => {}
            }
        }
    }

    // -------------------------------------------------------------------------------------------- compaction

    fn compact_if_due(&mut self) -> R<()> {
        if !self.r.gaps.is_empty() {
            return Ok(()); // it can't read all of the log: another device compacts
        }
        let snap_upto = self.r.snap_upto.max(self.info["snapshot"]["uptoSeq"].as_i64().unwrap_or(0));
        let due = self.info["compactDue"].as_bool() == Some(true);
        if due || self.r.seen - snap_upto >= COMPACT_BATCHES || self.r.log_bytes >= COMPACT_BYTES {
            self.compact(due)?;
        }
        Ok(())
    }

    /// Writes the view as the snapshot after everything this computer has read (`uptoSeq` = the head after a key change), in
    /// parts. Never over log entries it couldn't read: that would erase them for everyone.
    fn compact(&mut self, whole_log: bool) -> R<()> {
        for attempt in 0..2 {
            if whole_log || attempt > 0 {
                self.info = self.space()?;
                let epoch = self.info["epoch"].as_i64().unwrap_or(self.m.epoch);
                if self.info["rotationDue"].as_bool() == Some(true) || epoch > self.m.epoch {
                    return Err(Stop::Settle);
                }
                self.pull()?;
                self.save()?; // what the pull applied stays applied, whatever the snapshot does
            }
            let upto = self.r.seen;
            if upto == 0 {
                return Ok(());
            }
            if !self.r.gaps.is_empty() {
                return Err(Stop::CantCompact);
            }
            let key = self.data_key(self.m.epoch).ok_or(Stop::Settle)?;
            let mut st = state_of(&since_filter(&self.r.view, &self.cfg), upto);
            // Always the list, even empty: a snapshot without one says "written before covers" (sync-v1 §12.3).
            st.covers = Some(self.snapshot_cover_list());
            let envs = seal_parts(&key, self.sid(), self.m.epoch, |i, n| place::snapshot(upto, i, n), &state_doc(&st), PART_BYTES)
                .map_err(|_| Stop::Api(Refused { status: 413, code: "space_full".into(), message: String::new(), body: Value::Null, retry_after: None }))?;
            let count = envs.len();
            let (mut stale, mut complete) = (false, false);
            for (i, env) in envs.into_iter().enumerate() {
                let path = format!("/spaces/{}/snapshot/{upto}/{i}/{count}", self.sid());
                match self.call("PUT", &path, Some(&json!({ "env": env })), None) {
                    Ok((_, answer)) => complete = answer["complete"].as_bool() == Some(true),
                    Err(Stop::Api(r)) if r.code == "stale" && attempt == 0 => {
                        stale = true;
                        break;
                    }
                    Err(e) => return Err(e),
                }
            }
            if stale {
                continue;
            }
            if !complete {
                // The last part went in and the snapshot still isn't whole: another device took the staging over (its upload
                // replaced these parts), or a rotation cleared them. It never landed, so nothing of it is recorded: the log it
                // would have replaced is still there, and so are the keys it is sealed under. After a key change that is a run
                // to try again soon (nothing is sent before a snapshot under the new key); else the next compaction does it.
                return if whole_log { Err(Stop::Bad("the snapshot didn't land".into())) } else { Ok(()) };
            }
            self.r.snap_upto = upto;
            self.r.snap_epoch = self.r.snap_epoch.max(self.m.epoch);
            self.r.covers.snap = self.r.covers.snap.max(upto);
            self.r.log_bytes = 0;
            self.info["compactDue"] = json!(false);
            self.info["snapshot"] = json!({ "uptoSeq": upto, "parts": count, "epoch": self.m.epoch });
            return Ok(());
        }
        Ok(())
    }
}

fn index(songs: &[MSong]) -> SongIndex<()> {
    let mut idx = SongIndex::new();
    for s in songs {
        idx.add(s, ());
    }
    idx
}
