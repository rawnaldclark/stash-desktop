//! Stash accounts' mirror on this computer (plan §2): likes, plays and playlists kept alike with every device of the account.
//! The rules and the run are stash-core's (`link/mirror/engine.rs`); this is where they meet the core: the link (its keys, its
//! lock, settling a rotation), the library (behind its lock, waiting out another writer), the schedule and the window's routes.
//!
//! When it runs (§2.1): 5 s after a change to the likes or the playlists (the mirror's own writes don't count), when the window
//! comes to the front (at most every 30 s), right after a sign-in or a new Stash, when the core goes back online, and every 5
//! minutes. One run at a time. Only in a space that has an account, never offline (local mode is offline for good), and not at
//! all with accounts off.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use stash_core::Library;
use stash_core::link::crypto::unb64;
use stash_core::link::mirror::engine::{Ask, Engine, Host, Member, OFFLINE, Outcome, Removal, UNFINISHED};
use stash_core::link::mirror::library::MirroredPlay;
use stash_core::link::mirror::record::{Choice, LikesAnswer, Record};
use stash_core::link::mirror::wire::{Dir, Kind};
use stash_core::link::transport::{SyncError, SyncRequest};

use crate::link::Link;
use crate::serve::{Reply, State, refuse, reply_json};

/// What History calls a device it doesn't know (any more).
const ANOTHER_DEVICE: &str = "another device";
/// A playlist that has been mirrored, while this computer hasn't joined playlists yet: removing it now would be undone.
pub(crate) const CATCHING_UP: &str =
    "This playlist is still catching up with your other devices. Try again in a moment.";
/// After a change to the likes or the playlists.
const AFTER_CHANGE: Duration = Duration::from_secs(5);
/// The window coming to the front runs the mirror at most this often.
const FRONT_EVERY: Duration = Duration::from_secs(30);
/// Every so often anyway.
const EVERY: Duration = Duration::from_secs(5 * 60);
/// A run that didn't finish is tried again after this long, then twice as long, up to [`EVERY`].
const RETRY_FIRST: Duration = Duration::from_secs(30);
/// A held library is waited for this many times, this long each (as a phone transfer waits).
const HELD_AGAIN_AFTER: [Duration; 3] = [Duration::from_millis(250); 3];
/// A key change is settled at most this many times in one run.
const SETTLES: usize = 3;

#[derive(Default)]
struct Wake {
    /// When the next run is due (a change, the front, a sign-in); None: only the periodic one.
    due: Option<Instant>,
    front_at: Option<Instant>,
}

/// How the mirror is doing, for the window.
#[derive(Default, Clone)]
struct Seen {
    busy: bool,
    problem: Option<String>,
    synced_at: i64,
}

/// The mirror's place in the core ([`State::mirror`]).
#[derive(Default)]
pub(crate) struct Mirror {
    engine: Mutex<Engine>,
    wake: Mutex<Wake>,
    rung: Condvar,
    seen: Mutex<Seen>,
    /// The space the last run found to have an account.
    account_space: Mutex<Option<String>>,
    /// What [`view`] last read of the mirror's state.
    last_detail: Mutex<Value>,
    /// A test seam: how long a delete waits between "here alone" and the delete itself (a run may come in between).
    delete_pause: Mutex<Duration>,
}

impl Mirror {
    pub(crate) fn set_part_bytes(&self, bytes: usize) {
        self.engine.lock().unwrap().part_bytes = bytes;
    }

    pub(crate) fn set_delete_pause(&self, pause: Duration) {
        *self.delete_pause.lock().unwrap() = pause;
    }

    /// The likes or the playlists changed here: a run in a few seconds (one for several changes).
    pub(crate) fn changed(&self) {
        let at = Instant::now() + AFTER_CHANGE;
        let mut w = self.wake.lock().unwrap();
        if w.due.is_none_or(|d| d > at) {
            w.due = Some(at);
        }
        self.rung.notify_all();
    }

    /// A run now (a sign-in, a new Stash, back online).
    pub(crate) fn soon(&self) {
        self.wake.lock().unwrap().due = Some(Instant::now());
        self.rung.notify_all();
    }

    /// The window came to the front: a run, at most every 30 seconds.
    pub(crate) fn front(&self) {
        let now = Instant::now();
        let mut w = self.wake.lock().unwrap();
        if w.front_at.is_none_or(|f| now.duration_since(f) >= FRONT_EVERY) {
            w.front_at = Some(now);
            w.due = Some(now);
            self.rung.notify_all();
        }
    }
}

/// The library as the mirror reaches it: locked for each step only, a writer elsewhere waited for.
struct Core<'s> {
    state: &'s State,
}

impl Host for Core<'_> {
    fn lib<T>(&mut self, f: &mut dyn FnMut(&mut Library) -> stash_core::Result<T>) -> stash_core::Result<T> {
        let mut waits = HELD_AGAIN_AFTER.iter();
        loop {
            let done = f(&mut self.state.library.lock().unwrap());
            match done {
                Err(e) if e.busy() => match waits.next() {
                    Some(wait) => std::thread::sleep(*wait),
                    None => return Err(e),
                },
                done => return done,
            }
        }
    }

    fn wrote(&mut self) {
        // The window reads its lists again; a list kept on this computer may have new songs to save. No run for it.
        self.state.edits.fetch_add(1, Ordering::Relaxed);
        self.state.saving.ring();
    }
}

/// This computer in its space, as the mirror's run needs it; None when not linked.
fn member(link: &Link) -> Option<Member> {
    let (device, space) = link.linked()?;
    Some(Member {
        auth: device.auth(),
        keys: space.keys.iter().filter_map(|(e, k)| Some((*e, unb64(k).ok()?))).collect(),
        roster: space.roster.iter().filter(|(id, _)| **id != device.id).map(|(id, r)| (id.clone(), r.kind.clone())).collect(),
        members: space.members.clone(),
        space_id: space.id,
        epoch: space.epoch,
        device: device.id,
    })
}

/// Whether this computer is in an account's space (as last read, signed in here, or as the mirror last found it): only there
/// the mirror runs.
fn in_account(state: &State) -> bool {
    if !state.link.accounts_on() {
        return false;
    }
    let Some((_, space)) = state.link.linked() else { return false };
    state.link.account_info().is_some() || state.link.kept().account.is_some() || *state.mirror.account_space.lock().unwrap() == Some(space.id)
}

/// One run now, settling a key change first when the run asks (at most [`SETTLES`] times). Holds the link's lock throughout.
fn run_once(state: &State, ask: Option<Ask>) -> Outcome {
    // What the link keeps couldn't be read as the core started: no run until the next start knows where it is.
    if !state.link.accounts_on() || state.link.unread() {
        return Outcome::NoAccount;
    }
    if crate::serve::offline(state) {
        return Outcome::Retry(OFFLINE.into());
    }
    let mut engine = state.mirror.engine.lock().unwrap();
    state.mirror.seen.lock().unwrap().busy = true;
    let outcome = {
        let _op = state.link.op();
        let mut outcome = Outcome::Retry(UNFINISHED.into());
        for attempt in 0..SETTLES {
            let Some(m) = member(&state.link) else {
                outcome = Outcome::Revoked;
                break;
            };
            let client = state.link.client();
            outcome = engine.run(&client, &m, &mut Core { state }, ask.clone());
            match &outcome {
                Outcome::Settle if attempt + 1 < SETTLES => {
                    // Rotates, or walks the key envelopes; a link past saving is dropped there.
                    let _ = state.link.refresh_locked();
                }
                Outcome::Settle => outcome = Outcome::Retry(OFFLINE.into()),
                Outcome::Revoked => {
                    // This device was removed, or the space is gone: the link goes (said once when an account was signed in).
                    state.link.forget(true);
                    break;
                }
                _ => break,
            }
        }
        if outcome == Outcome::Done
            && let Some((device, space)) = state.link.linked()
        {
            // The run read the space as its member, in this step of the lock: an own sign-out whose answer was lost never landed,
            // and a deletion's is settled through an account route (a confirmed one ends the link here).
            if let Err(e) = state.link.member_read_locked(&device, &space.id)
                && crate::link::code_of(&e) == Some("revoked")
            {
                state.link.forget(true);
            }
        }
        outcome
    };
    if matches!(outcome, Outcome::Revoked) || state.link.linked().is_none() {
        let _ = engine.forget(&mut Core { state });
    }
    // What the window is told while the next run holds the mirror.
    let here = state.link.linked().map(|(_, s)| s.id);
    let record = engine.load(&mut Core { state }).ok().flatten().filter(|r| Some(&r.space_id) == here.as_ref());
    // A snapshot read or written under a newer key: the older keys have nothing left to open.
    if let Some(r) = record.as_ref().filter(|r| r.snap_epoch > 0) {
        state.link.drop_keys_before(&r.space_id, r.snap_epoch);
    }
    *state.mirror.last_detail.lock().unwrap() = record.as_ref().map(detail_of).unwrap_or(Value::Null);
    *state.mirror.account_space.lock().unwrap() = match &outcome {
        Outcome::NoAccount | Outcome::Revoked => None,
        _ => state.link.linked().map(|(_, s)| s.id),
    };
    let mut seen = state.mirror.seen.lock().unwrap();
    seen.busy = false;
    match &outcome {
        Outcome::Done => {
            seen.problem = None;
            seen.synced_at = crate::link::now_ms();
        }
        Outcome::Retry(why) | Outcome::Failed(why) => seen.problem = Some(why.clone()),
        Outcome::NoAccount | Outcome::Revoked | Outcome::Settle => seen.problem = None,
    }
    outcome
}

/// The mirror's thread: runs when due, every 5 minutes, and forgets the state of a space this computer left.
pub(crate) fn run(state: &State, stop: &AtomicBool) {
    let mut next = Instant::now() + Duration::from_secs(10);
    let mut backoff = RETRY_FIRST;
    let mut generation = None;
    // The space is read once as the core starts (when linked and online): what it says of its account now (a phone may have
    // made one, or added this computer to one, while the core was off) is what the window is told, without waiting for a
    // screen to ask. Until then, what was kept from the last read.
    let mut read_at_start = false;
    while !stop.load(Ordering::Relaxed) {
        if !read_at_start && !crate::serve::offline(state) {
            read_at_start = true;
            if state.link.linked().is_some() {
                let _ = state.link.read_unless_read();
            }
        }
        {
            let w = state.mirror.wake.lock().unwrap();
            let until = w.due.map_or(next, |d| d.min(next));
            let wait = until.saturating_duration_since(Instant::now()).min(Duration::from_millis(500));
            if !wait.is_zero() {
                let _ = state.mirror.rung.wait_timeout(w, wait).unwrap();
            }
        }
        // The link changed (signed out, another space): the mirror's state goes unless it is still this space's.
        let now_generation = state.link.changed.load(Ordering::SeqCst);
        if generation != Some(now_generation) {
            generation = Some(now_generation);
            forget_if_left(state);
        }
        let now = Instant::now();
        let periodic = now >= next;
        let due = state.mirror.wake.lock().unwrap().due.is_some_and(|d| d <= now) || periodic;
        if !due {
            continue;
        }
        state.mirror.wake.lock().unwrap().due = None;
        next = now + EVERY;
        // A space not known to have an account yet (a computer added by a phone's code into an account's space, before the
        // link was read since the start) is looked at by the periodic run only: the run reads the space and stops at once
        // when it has none.
        if state.link.linked().is_none() || crate::serve::offline(state) || (!periodic && !in_account(state)) {
            continue;
        }
        match run_once(state, None) {
            Outcome::Retry(_) => {
                next = Instant::now() + backoff;
                backoff = (backoff * 2).min(EVERY);
            }
            _ => backoff = RETRY_FIRST,
        }
    }
}

/// Signed out, or linked to another space: the mirror's state (and every playlist's mirror id) goes; the library stays. Called
/// by the paths that end the link here (sign out, delete the account, unlink) as soon as it ended, and by the mirror's thread
/// for a link that ended any other way (removed by another device, found at the start). Never while what the link keeps
/// couldn't be read: "not linked" then means "not known yet" (a passing lock as the core started), and the state stays for
/// the next start.
pub(crate) fn forget_if_left(state: &State) {
    if state.link.unread() {
        return;
    }
    let mut engine = state.mirror.engine.lock().unwrap();
    let here = state.link.linked().map(|(_, s)| s.id);
    let kept = state.library.lock().unwrap().mirror_space().ok().flatten();
    if kept.is_some() && kept != here {
        let _ = engine.forget(&mut Core { state });
    }
}

// ------------------------------------------------------------------------------------------------ the delete paths

/// How a playlist delete went in an account's space.
pub(crate) enum Deleted {
    /// Not the mirror's: delete it here as always.
    Here,
    /// Deleted on every device (the intent kept and sent with the next run); true when it was there.
    Everywhere(bool),
    /// Still catching up: nothing removed.
    NotYet,
}

/// How long a delete for every device waits for a run in progress (which holds the mirror) before it says "still catching
/// up" instead.
const DELETE_WAIT: Duration = Duration::from_secs(3);

/// How long the delete's question waits to hear that the sync service is there.
const REACH_WAIT: Duration = Duration::from_secs(3);

/// Whether the sync service answers now. A delete for every device goes out with the next run; without the network it waits
/// here, and the question says so. The last run can't tell: it may be five minutes old. Asked outside the mirror's and the link's
/// locks, so a delete pressed meanwhile never waits for it. No answer within [`REACH_WAIT`] counts as none.
fn reached(state: &State) -> bool {
    if crate::serve::offline(state) {
        return false;
    }
    let Some((device, space)) = state.link.linked() else { return false };
    let client = state.link.client();
    let (said, heard) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let path = format!("/spaces/{}", space.id);
        let there = match client.call(&SyncRequest::new("GET", &path).auth(&device.auth())) {
            Ok(_) => true,
            Err(SyncError::Refused(r)) => r.is_answer(),
            Err(SyncError::Unreached(_)) => false,
        };
        let _ = said.send(there);
    });
    heard.recv_timeout(REACH_WAIT).unwrap_or(false)
}

/// What removing playlist `id` does, read from `library` (the caller's hold of it): never waits for a run in progress. While
/// what the link keeps couldn't be read (a passing lock as the core started), a playlist the mirror maps waits ("still
/// catching up"): deleted from here alone, the next start would let it go and every other device would keep it.
fn removal_in(state: &State, library: &Library, id: i64) -> Result<Removal, stash_core::Error> {
    if !state.link.accounts_on() {
        return Ok(Removal::Here);
    }
    if state.link.unread() {
        return Ok(if library.mirror_ids()?.values().any(|p| *p == id) { Removal::NotYet } else { Removal::Here });
    }
    let Some(m) = member(&state.link) else { return Ok(Removal::Here) };
    Engine::removal_in(library, &m.space_id, id)
}

/// [`removal_in`], the library held for the question only.
fn removal_now(state: &State, id: i64) -> Result<Removal, stash_core::Error> {
    let library = state.library.lock().unwrap();
    removal_in(state, &library, id)
}

/// Every path that removes a playlist (the window's delete, which is also a shared mix's Unfollow, and a Subsonic client's
/// delete) asks this first. The caller holds no lock on the library. Only a delete for every device needs the mirror (its
/// intent goes into the run's record): it waits a moment for a run in progress, then says "still catching up" rather than
/// hold the window for the whole run. [`Deleted::Here`]: the caller deletes it with the library held, once
/// [`still_only_here`] says so in that same hold.
pub(crate) fn delete_playlist(state: &State, id: i64) -> Result<Deleted, stash_core::Error> {
    match removal_now(state, id)? {
        Removal::Here | Removal::AllDevices { send: false } => {
            let pause = *state.mirror.delete_pause.lock().unwrap();
            if !pause.is_zero() {
                std::thread::sleep(pause);
            }
            return Ok(Deleted::Here);
        }
        Removal::NotYet => return Ok(Deleted::NotYet),
        Removal::AllDevices { send: true } => {}
    }
    let Some(m) = member(&state.link) else { return Ok(Deleted::NotYet) };
    let until = Instant::now() + DELETE_WAIT;
    let mut engine = loop {
        match state.mirror.engine.try_lock() {
            Ok(engine) => break engine,
            Err(std::sync::TryLockError::Poisoned(p)) => break p.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) if Instant::now() < until => std::thread::sleep(Duration::from_millis(25)),
            Err(std::sync::TryLockError::WouldBlock) => return Ok(Deleted::NotYet),
        }
    };
    let mut core = Core { state };
    // Asked again under the mirror: the run that just ended may have changed the answer.
    match engine.removal(&mut core, &m.space_id, id)? {
        Removal::Here | Removal::AllDevices { send: false } => Ok(Deleted::Here),
        Removal::NotYet => Ok(Deleted::NotYet),
        Removal::AllDevices { send: true } => {
            let done = engine.delete_everywhere(&mut core, &m, state.link.server_now(), id)?;
            drop(engine);
            state.mirror.changed();
            Ok(if done { Deleted::Everywhere(true) } else { Deleted::Here })
        }
    }
}

/// [`delete_playlist`] said "here" with the library let go after: asked again with the library held for the delete itself
/// (`library`, the caller's hold), as a run may have mirrored the playlist in between, and a delete here alone would then
/// leave it on every other device. False: it isn't this computer's alone any more; nothing is deleted, and the caller says
/// "still catching up" (the listener's next try deletes it from every device).
pub(crate) fn still_only_here(state: &State, library: &Library, id: i64) -> Result<bool, stash_core::Error> {
    Ok(matches!(removal_in(state, library, id)?, Removal::Here | Removal::AllDevices { send: false }))
}

// ------------------------------------------------------------------------------------------------ the window's routes

/// Other devices' plays as History shows them: each with its device's name ("on Pixel 6"), as this computer verified it.
pub(crate) fn named_plays(link: &Link, plays: Vec<MirroredPlay>) -> Vec<Value> {
    let roster = link.linked().map(|(_, space)| space.roster).unwrap_or_default();
    plays
        .into_iter()
        .map(|p| {
            let name = roster.get(&p.device).map(|r| r.name.clone()).unwrap_or_else(|| ANOTHER_DEVICE.to_string());
            let mut v = json!(p);
            v["deviceName"] = json!(name);
            v
        })
        .collect()
}

fn dir_word(d: Dir) -> &'static str {
    d.wire()
}

/// What `GET /api/mirror` says: whether the mirror runs here, how it is doing, and the first-merge question when one waits.
/// While a run holds the mirror, what it last said of its state is said again: the window never waits on a run to ask.
fn view(state: &State) -> Value {
    let on = in_account(state);
    let here = state.link.linked().map(|(_, s)| s.id);
    let detail = if !on {
        Value::Null
    } else {
        match state.mirror.engine.try_lock() {
            Ok(mut engine) => {
                let record = engine.load(&mut Core { state }).ok().flatten().filter(|r| Some(&r.space_id) == here.as_ref());
                let detail = record.as_ref().map(detail_of).unwrap_or(Value::Null);
                *state.mirror.last_detail.lock().unwrap() = detail.clone();
                detail
            }
            Err(_) => state.mirror.last_detail.lock().unwrap().clone(),
        }
    };
    let seen = state.mirror.seen.lock().unwrap().clone();
    let mut out = json!({
        "on": on,
        "busy": seen.busy,
        "problem": seen.problem,
        "syncedAt": seen.synced_at,
        "question": null,
        "waiting": false,
        "joined": [],
        "heldRemovals": 0,
    });
    if let (Value::Object(out), Value::Object(detail)) = (&mut out, detail) {
        out.extend(detail);
    }
    out
}

/// What the window is told of the mirror's state: the settings, the kinds joined, the question, the wait, the held unlikes.
fn detail_of(r: &Record) -> Value {
    let mut out = json!({
        "waiting": r.waiting,
        "heldRemovals": r.held_removals,
        "mirrored": r.map.len(),
    });
    if let Some(cfg) = &r.config {
        out["dirs"] = json!({
            "likes": dir_word(cfg.likes.dir),
            "plays": dir_word(cfg.plays.dir),
            "playlists": dir_word(cfg.playlists.dir),
        });
        let joined: Vec<&str> =
            Kind::ALL.iter().filter(|k| cfg.of(**k).dir != Dir::Off && r.joined.get(k) == Some(&cfg.of(**k).since)).map(|k| k.wire()).collect();
        out["joined"] = json!(joined);
    }
    if let Some(q) = &r.question {
        out["question"] = json!({
            "kind": "likes", "oneWay": q.one_way, "here": q.here, "there": q.there, "both": q.both, "combined": q.combined,
            "since": q.since, "changedSinceAnswer": q.changed_since_answer,
        });
    }
    out
}

fn outcome_json(o: &Outcome) -> Value {
    match o {
        Outcome::Done => json!({ "outcome": "done" }),
        Outcome::NoAccount => json!({ "outcome": "noAccount" }),
        Outcome::Settle => json!({ "outcome": "retry" }),
        Outcome::Revoked => json!({ "outcome": "signedOut" }),
        Outcome::Retry(why) => json!({ "outcome": "retry", "message": why }),
        Outcome::Failed(why) => json!({ "outcome": "failed", "message": why }),
    }
}

/// `/api/mirror/*`: `GET /api/mirror`; `POST /api/mirror/sync` (`{front: true}`: the window came to the front, a run at most
/// every 30 s, answered at once; else a run now, answered when it ends); `POST /api/mirror/answer {choice, since, here, there,
/// both}`; `POST /api/mirror/release {send}`; `GET /api/mirror/removal/{playlist}`; `GET /api/mirror/reach` (whether the other
/// devices can be told now: `{reached}`, within 3 s).
pub(crate) fn route(state: &State, request: &mut tiny_http::Request, path: &str) -> anyhow::Result<Option<Reply>> {
    if path != "/api/mirror" && !path.starts_with("/api/mirror/") {
        return Ok(None);
    }
    let method = request.method().clone();
    let answered = |o: Outcome| {
        let mut v = view(state);
        if let (Value::Object(v), Value::Object(o)) = (&mut v, outcome_json(&o)) {
            v.extend(o);
        }
        reply_json(200, v)
    };
    Ok(Some(match (method, path) {
        (tiny_http::Method::Get, "/api/mirror") => reply_json(200, view(state)),
        (tiny_http::Method::Post, "/api/mirror/sync") => {
            let body = crate::serve::body_json(request)?;
            if body["front"] == true {
                state.mirror.front();
                reply_json(200, view(state))
            } else if !in_account(state) {
                answered(Outcome::NoAccount)
            } else {
                answered(run_once(state, None))
            }
        }
        (tiny_http::Method::Post, "/api/mirror/answer") => {
            let body = crate::serve::body_json(request)?;
            let count = |k: &str| body[k].as_u64().map(|n| n as usize);
            let (Some(choice), Some(since), Some(here), Some(there), Some(both)) =
                (body["choice"].as_str().and_then(Choice::of), body["since"].as_i64(), count("here"), count("there"), count("both"))
            else {
                return Ok(Some(refuse(400, "choice (combine, theirs or mine), since, here, there and both")));
            };
            answered(run_once(state, Some(Ask::Answer(LikesAnswer { since, choice, here, there, both }))))
        }
        (tiny_http::Method::Post, "/api/mirror/release") => {
            let body = crate::serve::body_json(request)?;
            answered(run_once(state, Some(Ask::Release(body["send"] == true))))
        }
        (tiny_http::Method::Get, "/api/mirror/reach") => reply_json(200, json!({ "reached": reached(state) })),
        (tiny_http::Method::Get, p) if p.starts_with("/api/mirror/removal/") => {
            let Ok(id) = p["/api/mirror/removal/".len()..].parse::<i64>() else { return Ok(Some(refuse(400, "a playlist id"))) };
            // From the library alone: a run in progress never holds the question up.
            let how = removal_now(state, id)?;
            reply_json(
                200,
                match how {
                    Removal::Here => json!({ "how": "here" }),
                    Removal::AllDevices { send } => json!({ "how": "allDevices", "send": send }),
                    Removal::NotYet => json!({ "how": "notYet", "message": CATCHING_UP }),
                },
            )
        }
        _ => return Ok(None),
    }))
}
