//! Playing a song from an extension: a download as a job asked about by its token, the file read through an open
//! handle (no HTTP address in between), and a cache of the songs most recently downloaded.
//!
//! This is the logic stashd's `Mornye::prepare` has (crates/stashd/src/mornye.rs), made a part of the crate so the
//! phone shares it. stashd keeps its own copy for now and nothing in it uses this module, so the PC's behaviour is
//! unchanged; moving stashd onto it is for later.
//!
//! What it keeps that `prepare` does not:
//! - A file being played is never deleted under its reader. A finished file is opened once and read with
//!   `read_at` through that handle ([`WholeFile`]), shared by every job that plays it. A cached song is evicted only
//!   when no job holds it and nobody read it lately. A song a job still holds can also be dropped from the cache (its
//!   extension's settings changed, [`Player::forget_ready`]): its folder is then removed at once, and the job goes on
//!   reading through the handle it already has (the path is unlinked while the open file stays readable; on Windows
//!   std opens files with delete sharing, so the removal does not fail).
//! - Two downloads of one song do not delete each other's file: the second finds the first's entry and uses it.
//! - The cache and the files kept for callers are limited in bytes as well as in songs; the cache lives in a folder of
//!   its own (on Android, the cache directory: Android may clear it).
//! - At most [`PlayConfig::max_downloads`] songs download at once; the others are `queued`.
//! - A song that takes [`PlayConfig::prepare_most`] to become playable is cancelled; a panic in a download is a failed
//!   job, not a dead thread; settings changes and sign-outs drop what an extension's songs cached
//!   ([`Player::forget_ready`]).

use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::io::Read;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::host::Transfer;
use crate::live::{self, Growing, Playable};
use crate::packages::{DownloadRequest, Downloaded, Packages, Progress};
use crate::{Trouble, hex, random_bytes};

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// How a [`Player`] behaves; the defaults suit a phone.
#[derive(Debug, Clone)]
pub struct PlayConfig {
    /// Where cached songs are kept, one folder each.
    pub ready_dir: PathBuf,
    /// The songs kept to play again (the oldest go first).
    pub ready_songs: usize,
    /// The most bytes the cache and the files kept for callers may hold together. Downloads still coming in (at most
    /// [`PlayConfig::max_downloads`], in the store's `work/` folder) are not counted: they are added when they finish.
    pub ready_bytes: u64,
    /// How many songs download at once; the rest wait (`queued`).
    pub max_downloads: usize,
    /// How many jobs there are at once.
    pub jobs_most: usize,
    /// How long a song may take to become playable before it is cancelled.
    pub prepare_most: Duration,
    /// How long a song counts as in use after the last read of it (it is not evicted before).
    pub idle: Duration,
}

impl PlayConfig {
    /// The defaults, with the cache in `ready_dir`.
    pub fn new(ready_dir: PathBuf) -> PlayConfig {
        PlayConfig {
            ready_dir,
            ready_songs: 24,
            ready_bytes: 512 * 1024 * 1024,
            max_downloads: 3,
            jobs_most: 32,
            prepare_most: Duration::from_secs(15 * 60),
            idle: Duration::from_secs(60),
        }
    }
}

/// Downloads a song: `(extension key, song id, request)`. [`Packages::download`] is the real one; tests stand others in.
pub type Downloader =
    Arc<dyn Fn(&str, &str, DownloadRequest) -> Result<Downloaded, Trouble> + Send + Sync>;

/// What a download is for.
#[derive(Debug, Clone, Default)]
pub struct StartOptions {
    /// A quality option's id; else the one set, else the best.
    pub quality: Option<String>,
    /// To be played (its file joins the cache); else to be kept (the caller owns it until [`Player::release`]).
    pub for_playback: bool,
}

/// How a job stands, for the app.
#[derive(Debug, Clone)]
pub struct PlayStatus {
    pub token: String,
    pub key: String,
    pub id: String,
    /// `queued`, then the download's own stages (`initializing` .. `ready`).
    pub stage: Option<String>,
    pub percent: Option<f64>,
    pub message: Option<String>,
    /// Bytes can be read now (the file is coming in and can be played so, or it is whole).
    pub playable: bool,
    /// The job ended (well or not).
    pub finished: bool,
    /// The file is whole.
    pub done: bool,
    pub written: u64,
    pub total: Option<u64>,
    /// Stash's name for the codec (`flac`, `aac`, `mp3`, `opus`, ...).
    pub codec: Option<String>,
    pub content_type: Option<String>,
    pub container: Option<String>,
    pub sample_rate: Option<u32>,
    pub bit_depth: Option<u32>,
    pub duration_ms: Option<u64>,
    pub bitrate: Option<u64>,
    /// Where the finished file is.
    pub file: Option<String>,
    /// The quality option the song was downloaded at.
    pub quality: Option<String>,
    pub failure: Option<Trouble>,
}

// ---- files ---------------------------------------------------------------------------------------------------

#[cfg(unix)]
fn file_read_at(file: &File, offset: u64, buf: &mut [u8]) -> std::io::Result<usize> {
    std::os::unix::fs::FileExt::read_at(file, buf, offset)
}

#[cfg(windows)]
fn file_read_at(file: &File, offset: u64, buf: &mut [u8]) -> std::io::Result<usize> {
    std::os::windows::fs::FileExt::seek_read(file, buf, offset)
}

/// A finished file, opened once. Reads go through the handle, so a path that is removed meanwhile (an eviction, a
/// clean-up) never breaks a reader.
pub struct WholeFile {
    file: File,
    path: PathBuf,
    size: u64,
    last_read: Mutex<Instant>,
}

impl WholeFile {
    fn open(path: PathBuf) -> std::io::Result<Arc<WholeFile>> {
        let file = File::open(&path)?;
        let size = file.metadata()?.len();
        Ok(Arc::new(WholeFile {
            file,
            path,
            size,
            last_read: Mutex::new(Instant::now()),
        }))
    }

    fn read(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<usize> {
        *lock(&self.last_read) = Instant::now();
        if offset >= self.size || buf.is_empty() {
            return Ok(0);
        }
        file_read_at(&self.file, offset, buf)
    }

    fn idle(&self) -> Duration {
        lock(&self.last_read).elapsed()
    }
}

/// Moves a file, across folders and file systems.
fn move_file(from: &Path, to: &Path) -> std::io::Result<()> {
    if std::fs::rename(from, to).is_ok() {
        return Ok(());
    }
    std::fs::copy(from, to)?;
    let _ = std::fs::remove_file(from);
    Ok(())
}

fn unique() -> String {
    hex(&random_bytes(10))
}

/// The codec Stash calls a probed one.
fn codec_of(probed: &str) -> &'static str {
    match probed {
        "flac" | "wavpack" => "flac",
        "alac" => "alac",
        "aac" => "aac",
        "mp3" => "mp3",
        "opus" => "opus",
        "vorbis" => "vorbis",
        p if p.starts_with("pcm") => "pcm",
        _ => "other",
    }
}

fn content_type_of(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "flac" => "audio/flac",
        "m4a" | "mp4" => "audio/mp4",
        "mp3" => "audio/mpeg",
        "ogg" | "opus" => "audio/ogg",
        "webm" => "audio/webm",
        "wav" => "audio/wav",
        "aac" => "audio/aac",
        _ => "application/octet-stream",
    }
}

// ---- the cache -----------------------------------------------------------------------------------------------

/// A song downloaded whole, kept to be played again.
struct Ready {
    /// `<key>\n<id>`.
    song: String,
    whole: Arc<WholeFile>,
    /// The folder to remove when it goes.
    folder: PathBuf,
    info: Value,
    /// The quality option the file was downloaded at, as the extension reported it.
    quality: Option<String>,
    /// The quality option that was asked for (`None`: the extension's own choice).
    requested: Option<String>,
}

impl Ready {
    /// Whether this cached file is what a request for `asked` wants: any file when no quality is named, else a file
    /// that was asked for at it, or came out at it. The cache is keyed by song AND quality, so a Hi-Res request is never
    /// answered with a CD file that was cached by an earlier play of the same song.
    fn serves(&self, asked: &Option<String>) -> bool {
        match asked {
            None => true,
            Some(q) => self.requested.as_ref() == Some(q) || self.quality.as_ref() == Some(q),
        }
    }

    fn discard(self) {
        let folder = self.folder.clone();
        drop(self);
        let _ = std::fs::remove_dir_all(folder);
    }
}

// ---- the slots -----------------------------------------------------------------------------------------------

/// How many downloads run at once, and who gets a slot first: a song being played goes before a song being kept, and
/// songs being kept never hold the last slot, so a play never waits behind a queue of kept songs.
struct Gate {
    slots: Mutex<Slots>,
    freed: Condvar,
    /// Songs being kept that may download at once: one less than the slots (at least one).
    keeps_most: usize,
}

struct Slots {
    free: usize,
    /// Plays waiting for a slot: while there is one, no keep takes a free slot.
    plays_waiting: usize,
    keeps_running: usize,
}

struct Permit<'a> {
    gate: &'a Gate,
    keep: bool,
}

impl Drop for Permit<'_> {
    fn drop(&mut self) {
        let mut slots = lock(&self.gate.slots);
        slots.free += 1;
        if self.keep {
            slots.keeps_running = slots.keeps_running.saturating_sub(1);
        }
        drop(slots);
        self.gate.freed.notify_all();
    }
}

impl Gate {
    fn new(max_downloads: usize) -> Gate {
        let max = max_downloads.max(1);
        Gate {
            slots: Mutex::new(Slots { free: max, plays_waiting: 0, keeps_running: 0 }),
            freed: Condvar::new(),
            keeps_most: max.saturating_sub(1).max(1),
        }
    }

    /// Waits for a slot; `None` when `cancel` is set first. A play (`for_playback`) takes any free slot; a keep waits
    /// while a play waits and while [`Gate::keeps_most`] keeps are running.
    fn acquire(&self, cancel: &AtomicBool, for_playback: bool) -> Option<Permit<'_>> {
        let mut slots = lock(&self.slots);
        if for_playback {
            slots.plays_waiting += 1;
        }
        let permit = loop {
            if cancel.load(Ordering::SeqCst) {
                break None;
            }
            if slots.free > 0 {
                if for_playback {
                    slots.free -= 1;
                    break Some(Permit { gate: self, keep: false });
                }
                if slots.plays_waiting == 0 && slots.keeps_running < self.keeps_most {
                    slots.free -= 1;
                    slots.keeps_running += 1;
                    break Some(Permit { gate: self, keep: true });
                }
            }
            slots = self
                .freed
                .wait_timeout(slots, Duration::from_millis(100))
                .map(|(guard, _)| guard)
                .unwrap_or_else(|poisoned| poisoned.into_inner().0);
        };
        if for_playback {
            slots.plays_waiting = slots.plays_waiting.saturating_sub(1);
        }
        drop(slots);
        // A keep that was held back by this play may go now.
        self.freed.notify_all();
        permit
    }
}

// ---- jobs ----------------------------------------------------------------------------------------------------

/// A finished file of a job.
struct WholeState {
    file: Arc<WholeFile>,
    info: Value,
    quality: Option<String>,
    /// A file kept for the caller: the work folder it is in, removed on release.
    kept: Option<Downloaded>,
}

/// What settling a finished download came to.
struct Settled {
    file: Arc<WholeFile>,
    kept: Option<Downloaded>,
    info: Value,
    quality: Option<String>,
}

#[derive(Default)]
struct JobState {
    stage: Option<String>,
    percent: Option<f64>,
    message: Option<String>,
    growing: Option<(Arc<Growing>, Playable)>,
    whole: Option<WholeState>,
    failure: Option<Trouble>,
    finished: bool,
    finished_at: Option<Instant>,
    written: u64,
    total: u64,
}

struct Job {
    key: String,
    id: String,
    for_playback: bool,
    /// The quality option asked for (`None`: the extension's own choice).
    requested: Option<String>,
    known_ms: Option<u64>,
    cancel: Arc<AtomicBool>,
    released: AtomicBool,
    made: Instant,
    state: Mutex<JobState>,
    changed: Condvar,
    /// What the download handed over and is not in a job's state yet: cleaned up if the thread panics.
    orphan: Mutex<Option<Downloaded>>,
    /// The extension's generation when the job started: a [`Player::forget_ready`] since then means what it brings
    /// is not to be cached.
    generation: u64,
}

impl Job {
    fn update(&self, change: impl FnOnce(&mut JobState)) {
        change(&mut lock(&self.state));
        self.changed.notify_all();
    }

    /// Ends the job in failure (unless it already ended).
    fn fail(&self, trouble: Trouble) {
        self.update(|s| {
            if s.failure.is_none() && s.whole.is_none() {
                s.failure = Some(trouble);
            }
            s.finished = true;
            s.finished_at.get_or_insert_with(Instant::now);
        });
    }

    /// How long since the job was last used: a read of its file, or its end.
    fn idle(&self) -> Option<Duration> {
        let state = lock(&self.state);
        if !state.finished {
            return None;
        }
        let ended = state.finished_at.map(|t| t.elapsed());
        let read = state.whole.as_ref().map(|w| w.file.idle());
        match (ended, read) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// A job that ended and was not used for `idle`, and holds nothing a caller asked to keep: a song played from the
    /// cache, or a job that failed (it has no file).
    fn evictable(&self, idle: Duration) -> bool {
        let Some(unused) = self.idle() else {
            return false;
        };
        let has_kept_file = lock(&self.state).whole.as_ref().is_some_and(|w| w.kept.is_some());
        unused >= idle && (self.for_playback || !has_kept_file)
    }

    /// Releases what the job owns (the work folder of a kept file).
    fn drop_files(&self) {
        let whole = lock(&self.state).whole.take();
        if let Some(WholeState { file, kept, .. }) = whole {
            // The handle first, so the folder can go on every platform.
            drop(file);
            if let Some(kept) = kept {
                kept.cleanup();
            }
        }
    }

    fn status(&self, token: &str) -> PlayStatus {
        let state = lock(&self.state);
        let number = |info: &Value, name: &str| info.get(name).and_then(Value::as_u64);
        let mut out = PlayStatus {
            token: token.to_string(),
            key: self.key.clone(),
            id: self.id.clone(),
            stage: state.stage.clone(),
            percent: state.percent,
            message: state.message.clone(),
            playable: state.growing.is_some() || state.whole.is_some(),
            finished: state.finished,
            done: state.finished && state.whole.is_some(),
            written: state.written,
            total: None,
            codec: None,
            content_type: None,
            container: None,
            sample_rate: None,
            bit_depth: None,
            duration_ms: None,
            bitrate: None,
            file: None,
            quality: None,
            failure: state.failure.clone(),
        };
        if let Some(whole) = &state.whole {
            let info = &whole.info;
            let total = whole.file.size;
            let duration = number(info, "duration_ms").filter(|d| *d > 0);
            out.total = Some(total);
            out.codec = Some(
                codec_of(info.get("codec").and_then(Value::as_str).unwrap_or("other")).to_string(),
            );
            out.content_type = Some(content_type_of(&whole.file.path).to_string());
            out.container = (content_type_of(&whole.file.path) == "audio/webm").then(|| "webm".to_string());
            out.sample_rate = number(info, "sample_rate").filter(|r| *r > 0).map(|r| r as u32);
            out.bit_depth = number(info, "bit_depth").filter(|b| *b > 0).map(|b| b as u32);
            out.duration_ms = duration;
            out.bitrate = number(info, "bitrate")
                .filter(|b| *b > 0)
                .or_else(|| duration.map(|ms| total.saturating_mul(8_000) / ms.max(1)));
            out.file = Some(whole.file.path.to_string_lossy().into_owned());
            out.quality = whole.quality.clone();
        } else if let Some((growing, playable)) = &state.growing {
            let (rate, depth) = playable.sound();
            // None while the server has not told it and more may come.
            out.total = growing.total();
            out.codec = Some(playable.codec().to_string());
            out.content_type = Some(playable.content_type().to_string());
            out.sample_rate = rate;
            out.bit_depth = depth;
            out.duration_ms = self.known_ms;
        } else if state.total > 0 {
            // Coming in as a file that is not played as it arrives: its length, once the server said it.
            out.total = Some(state.total);
        }
        out
    }
}

// ---- the player ----------------------------------------------------------------------------------------------

/// The downloads of one add-on store, and the cache of what they brought.
pub struct Player {
    packages: Arc<Packages>,
    downloader: Downloader,
    config: PlayConfig,
    jobs: Mutex<HashMap<String, Arc<Job>>>,
    ready: Mutex<VecDeque<Ready>>,
    gate: Gate,
    made: AtomicU64,
    closed: AtomicBool,
    /// Per extension, how many times its songs were forgotten ([`Player::forget_ready`]).
    generations: Mutex<HashMap<String, u64>>,
}

impl Player {
    /// A player downloading with [`Packages::download`].
    pub fn new(packages: Arc<Packages>, config: PlayConfig) -> Arc<Player> {
        let downloader: Downloader = {
            let packages = Arc::clone(&packages);
            Arc::new(move |key, id, request| packages.download(key, id, request))
        };
        Player::with_downloader(packages, downloader, config)
    }

    /// A player downloading with `downloader` (for tests).
    pub fn with_downloader(
        packages: Arc<Packages>,
        downloader: Downloader,
        config: PlayConfig,
    ) -> Arc<Player> {
        // What an earlier run left in the cache folder is no use: nothing remembers it.
        let _ = std::fs::remove_dir_all(&config.ready_dir);
        let _ = std::fs::create_dir_all(&config.ready_dir);
        Arc::new(Player {
            gate: Gate::new(config.max_downloads),
            packages,
            downloader,
            config,
            jobs: Mutex::default(),
            ready: Mutex::default(),
            made: AtomicU64::new(0),
            closed: AtomicBool::new(false),
            generations: Mutex::default(),
        })
    }

    fn generation(&self, key: &str) -> u64 {
        lock(&self.generations).get(key).copied().unwrap_or(0)
    }

    fn token(&self) -> String {
        let n = self.made.fetch_add(1, Ordering::Relaxed);
        format!("{}{n:x}", hex(&random_bytes(12)))
    }

    fn job(&self, token: &str) -> Result<Arc<Job>, Trouble> {
        lock(&self.jobs)
            .get(token)
            .cloned()
            .ok_or_else(|| Trouble::Failed("Unknown download".into()))
    }

    /// The bytes the files kept for callers hold.
    fn kept_bytes(&self) -> u64 {
        lock(&self.jobs)
            .values()
            .map(|job| {
                lock(&job.state)
                    .whole
                    .as_ref()
                    .filter(|w| w.kept.is_some())
                    .map(|w| w.file.size)
                    .unwrap_or(0)
            })
            .sum()
    }

    /// Evicts cached songs while there are too many or they hold too many bytes: the oldest first, skipping any a job
    /// still holds and any read lately.
    fn trim(&self) {
        let kept = self.kept_bytes();
        let mut ready = lock(&self.ready);
        loop {
            let bytes = ready.iter().map(|r| r.whole.size).sum::<u64>() + kept;
            if ready.len() <= self.config.ready_songs && bytes <= self.config.ready_bytes {
                break;
            }
            let victim = ready
                .iter()
                .position(|r| Arc::strong_count(&r.whole) == 1 && r.whole.idle() >= self.config.idle);
            match victim.and_then(|at| ready.remove(at)) {
                Some(old) => old.discard(),
                None => break,
            }
        }
    }

    /// Lets go of the songs kept from `key` (its settings or its sign-in changed, or it was switched off or removed).
    pub fn forget_ready(&self, key: &str) {
        let prefix = format!("{key}\n");
        let mut ready = lock(&self.ready);
        // Under the cache's lock: a download of this extension that settles after this is told it is stale.
        *lock(&self.generations).entry(key.to_string()).or_insert(0) += 1;
        let mut go = Vec::new();
        let mut at = 0;
        while at < ready.len() {
            if ready[at].song.starts_with(&prefix) {
                go.extend(ready.remove(at));
            } else {
                at += 1;
            }
        }
        drop(ready);
        for old in go {
            old.discard();
        }
    }

    /// Starts downloading the song `id` of the extension `key`; the first status says how it stands.
    pub fn start(
        self: &Arc<Self>,
        key: &str,
        id: &str,
        options: StartOptions,
    ) -> Result<PlayStatus, Trouble> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(Trouble::Failed("Mornye is closed".into()));
        }
        let remembered = self.packages.track(key, id);
        let job = Arc::new(Job {
            key: key.to_string(),
            id: id.to_string(),
            for_playback: options.for_playback,
            requested: options.quality.clone(),
            known_ms: remembered.as_ref().and_then(|t| t.duration_ms),
            cancel: Arc::new(AtomicBool::new(false)),
            released: AtomicBool::new(false),
            made: Instant::now(),
            state: Mutex::default(),
            changed: Condvar::new(),
            orphan: Mutex::new(None),
            generation: self.generation(key),
        });
        let token = self.token();

        // Make room: finished playback jobs nobody has used for a while go first; a job still being played, a
        // download in progress and a file kept for a caller never do.
        let mut dropped = Vec::new();
        {
            let mut jobs = lock(&self.jobs);
            while jobs.len() >= self.config.jobs_most {
                let victim = jobs
                    .iter()
                    .filter(|(_, j)| j.evictable(self.config.idle))
                    .min_by_key(|(_, j)| j.made)
                    .map(|(t, _)| t.clone());
                match victim.and_then(|t| jobs.remove(&t)) {
                    Some(old) => dropped.push(old),
                    None => return Err(Trouble::Failed("Too many downloads at once".into())),
                }
            }
            jobs.insert(token.clone(), Arc::clone(&job));
        }
        for old in dropped {
            old.released.store(true, Ordering::SeqCst);
            old.drop_files();
        }

        // A song downloaded before, still there.
        let song = format!("{key}\n{id}");
        if options.for_playback {
            let hit = lock(&self.ready)
                .iter()
                .find(|r| r.song == song && r.serves(&options.quality) && r.whole.path.is_file())
                .map(|r| (Arc::clone(&r.whole), r.info.clone(), r.quality.clone()));
            if let Some((file, info, quality)) = hit {
                job.update(|s| {
                    s.stage = Some("ready".into());
                    s.percent = Some(100.0);
                    s.finished = true;
                    s.finished_at = Some(Instant::now());
                    s.whole = Some(WholeState {
                        file,
                        info,
                        quality,
                        kept: None,
                    });
                });
                return Ok(job.status(&token));
            }
        }

        // Queued until a slot is free; the download's own stages replace it.
        job.update(|s| s.stage = Some("queued".into()));
        let request = self.request(&job, remembered, options.quality);
        let player = Arc::clone(self);
        let runner = Arc::clone(&job);
        std::thread::Builder::new()
            .name("mornye-download".into())
            .spawn(move || player.run(&runner, request))
            .map_err(|e| Trouble::Failed(format!("the download could not start ({e})")))?;
        self.watch(&job);
        Ok(job.status(&token))
    }

    /// The request the extension is asked with: its progress and, for a song to play, the file as it comes in.
    fn request(
        &self,
        job: &Arc<Job>,
        remembered: Option<crate::track::MTrack>,
        quality: Option<String>,
    ) -> DownloadRequest {
        let hint = remembered.map(|t| {
            json!({ "id": t.id, "name": t.name, "artists": t.artists, "duration_ms": t.duration_ms })
        });
        let progress: Arc<dyn Fn(&Progress) + Send + Sync> = {
            let job = Arc::clone(job);
            Arc::new(move |p: &Progress| {
                job.update(|s| {
                    if p.stage.is_some() {
                        s.stage = p.stage.clone();
                    }
                    if p.percent.is_some() {
                        s.percent = p.percent;
                    }
                    if p.message.is_some() {
                        s.message = p.message.clone();
                    }
                })
            })
        };
        // Each step of a single-file download: once 64 KiB are in and they begin a FLAC or fast-start MP4, it can be
        // played as it comes in, whether or not the server told its length.
        let transfer: Arc<dyn Fn(&Transfer) + Send + Sync> = {
            let job = Arc::clone(job);
            Arc::new(move |t: &Transfer| {
                let mut state = lock(&job.state);
                state.written = t.written;
                if t.total > 0 {
                    state.total = t.total;
                }
                if !live::playable_name(&t.file) {
                    return;
                }
                if let Some((growing, _)) = &state.growing {
                    growing.wrote(t.written);
                    return;
                }
                if !job.for_playback || t.written < live::ENOUGH {
                    return;
                }
                let mut head = vec![0u8; live::ENOUGH as usize];
                let read = File::open(if t.done { &t.file } else { &t.part })
                    .and_then(|mut f| f.read_exact(&mut head));
                if read.is_err() {
                    return;
                }
                if let Some(playable) = live::playable(&head) {
                    let growing = Growing::new(t.part.clone(), t.file.clone(), t.total);
                    growing.wrote(t.written);
                    state.growing = Some((growing, playable));
                    drop(state);
                    job.changed.notify_all();
                }
            })
        };
        DownloadRequest {
            quality,
            for_playback: job.for_playback,
            hint,
            progress: Some(progress),
            transfer: Some(transfer),
            cancel: Arc::clone(&job.cancel),
        }
    }

    /// Cancels a song that takes too long to become playable. A song kept for the caller is not watched: the caller
    /// judges it (its own time limit and stall rule), and a big file may honestly take longer than a song to play.
    fn watch(&self, job: &Arc<Job>) {
        if !job.for_playback {
            return;
        }
        let job = Arc::clone(job);
        let limit = self.config.prepare_most;
        let spawned = std::thread::Builder::new()
            .name("mornye-watch".into())
            .spawn(move || {
                let deadline = job.made + limit;
                let mut state = lock(&job.state);
                loop {
                    if state.growing.is_some()
                        || state.whole.is_some()
                        || state.finished
                        || job.released.load(Ordering::SeqCst)
                    {
                        return;
                    }
                    let now = Instant::now();
                    if now >= deadline {
                        job.cancel.store(true, Ordering::SeqCst);
                        state.failure =
                            Some(Trouble::Failed("the song took too long to download".into()));
                        state.finished = true;
                        state.finished_at.get_or_insert_with(Instant::now);
                        drop(state);
                        job.changed.notify_all();
                        return;
                    }
                    state = job
                        .changed
                        .wait_timeout(state, deadline - now)
                        .map(|(guard, _)| guard)
                        .unwrap_or_else(|poisoned| poisoned.into_inner().0);
                }
            });
        // No watchdog is no harm: the song then just has no time limit.
        let _ = spawned;
    }

    /// The download thread's body: wait for a slot, download, settle the file. A panic anywhere in it is the job's
    /// failure.
    fn run(&self, job: &Arc<Job>, request: DownloadRequest) {
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            let Some(_slot) = self.gate.acquire(&job.cancel, job.for_playback) else {
                job.fail(Trouble::Failed("The download was cancelled".into()));
                return;
            };
            // The slot may have been waited for until the job was dropped.
            if job.released.load(Ordering::SeqCst) {
                job.fail(Trouble::Failed("The download was cancelled".into()));
                return;
            }
            job.update(|s| {
                if s.stage.as_deref() == Some("queued") {
                    s.stage = Some("initializing".into());
                }
            });
            let came = (self.downloader)(&job.key, &job.id, request);
            self.finish(job, came);
        }));
        if outcome.is_err() {
            if let Some(orphan) = lock(&job.orphan).take() {
                orphan.cleanup();
            }
            if let Some((growing, _)) = lock(&job.state).growing.clone() {
                growing.finished(false);
            }
            job.fail(Trouble::Failed("The download hit an unexpected error".into()));
        }
    }

    fn finish(&self, job: &Arc<Job>, came: Result<Downloaded, Trouble>) {
        let growing = lock(&job.state).growing.clone().map(|(g, _)| g);
        let end = |ok: bool| {
            if let Some(growing) = &growing {
                growing.finished(ok);
            }
        };
        let downloaded = match came {
            Ok(downloaded) => downloaded,
            Err(trouble) => {
                end(false);
                job.fail(trouble);
                return;
            }
        };
        *lock(&job.orphan) = Some(downloaded.clone());
        // Dropped or timed out while it downloaded: nobody wants the file.
        let abandoned = job.released.load(Ordering::SeqCst) || lock(&job.state).failure.is_some();
        if abandoned {
            end(false);
            downloaded.cleanup();
            lock(&job.orphan).take();
            job.fail(Trouble::Failed("The download was cancelled".into()));
            return;
        }
        if downloaded.decryption_key.is_some() {
            // The player cannot open it without FFmpeg.
            end(false);
            downloaded.cleanup();
            lock(&job.orphan).take();
            job.fail(Trouble::Failed(
                "this song comes encrypted, and Stash needs FFmpeg to open it".into(),
            ));
            return;
        }
        let mut info = downloaded.info.clone();
        let mut quality = Some(downloaded.quality.clone());
        let song = format!("{}\n{}", job.key, job.id);

        // A song to play goes to the cache (unless its extension was forgotten meanwhile); a song to keep stays in its
        // work folder, owned by the job.
        let settled = if job.for_playback {
            self.settle_in_cache(&song, job.generation, &downloaded, &info, &quality, &job.requested)
        } else {
            WholeFile::open(downloaded.file.clone()).map(|file| Settled {
                file,
                kept: Some(downloaded.clone()),
                info: info.clone(),
                quality: quality.clone(),
            })
        };
        let settled = match settled {
            Ok(settled) => settled,
            Err(e) => {
                end(false);
                downloaded.cleanup();
                lock(&job.orphan).take();
                job.fail(Trouble::Failed(format!("the song could not be kept ({e})")));
                return;
            }
        };
        // A second download of the same song reports the first one's file, not its own.
        info = settled.info;
        quality = settled.quality;
        let (file, kept) = (settled.file, settled.kept);
        let kept_to_clean = kept.clone();
        let mut let_go = false;
        job.update(|s| {
            // Released between the check above and now: the caller wants nothing; this must clean up, since
            // `release` found no file to take.
            if job.released.load(Ordering::SeqCst) {
                let_go = true;
                return;
            }
            s.stage = Some("ready".into());
            s.percent = Some(100.0);
            s.finished = true;
            s.finished_at = Some(Instant::now());
            s.whole = Some(WholeState {
                file: Arc::clone(&file),
                info,
                quality,
                kept,
            });
        });
        lock(&job.orphan).take();
        if let_go {
            end(false);
            drop(file);
            if let Some(kept) = kept_to_clean {
                kept.cleanup();
            }
            job.fail(Trouble::Failed("The download was cancelled".into()));
            return;
        }
        // Readers of the growing file now read the whole one; the ones waiting inside it are let go.
        end(true);
        self.trim();
    }

    /// Moves a song downloaded for playing into the cache folder, or finds the one a download of the same song put
    /// there first and drops this one (the job then reports that one's file). The file is opened once; the work folder
    /// goes. When the extension was forgotten since the job started (`generation` differs), nothing is cached: the job
    /// keeps the file in its folder.
    fn settle_in_cache(
        &self,
        song: &str,
        generation: u64,
        downloaded: &Downloaded,
        info: &Value,
        quality: &Option<String>,
        requested: &Option<String>,
    ) -> std::io::Result<Settled> {
        let folder = self.config.ready_dir.join(unique());
        std::fs::create_dir_all(&folder)?;
        let name = downloaded
            .file
            .file_name()
            .map(|n| n.to_owned())
            .unwrap_or_else(|| "song".into());
        let target = folder.join(name);
        let (path, folder, in_place) = match move_file(&downloaded.file, &target) {
            Ok(()) => (target, folder, false),
            // Cannot move (a different disk that is full, say): the work folder is the cache's own, then.
            Err(_) => {
                let _ = std::fs::remove_dir_all(&folder);
                (downloaded.file.clone(), downloaded.work.clone(), true)
            }
        };
        let file = WholeFile::open(path.clone())?;
        let key = song.split('\n').next().unwrap_or_default();
        let mut ready = lock(&self.ready);
        if self.generation(key) != generation {
            // Forgotten while it downloaded: not for the cache. The job owns the folder now.
            drop(ready);
            let kept = Downloaded {
                file: path,
                work: folder,
                metadata: downloaded.metadata.clone(),
                info: downloaded.info.clone(),
                decryption_key: None,
                quality: downloaded.quality.clone(),
            };
            if !in_place {
                downloaded.cleanup();
            }
            return Ok(Settled {
                file,
                kept: Some(kept),
                info: info.clone(),
                quality: quality.clone(),
            });
        }
        // A second download of the same song asked for at the same quality. Another quality is another file: both are kept.
        if let Some(existing) = ready
            .iter()
            .find(|r| r.song == song && r.requested == *requested && r.whole.path.is_file())
        {
            // A second download of the same song: the first one's file stays, and is what this job reports.
            let settled = Settled {
                file: Arc::clone(&existing.whole),
                kept: None,
                info: existing.info.clone(),
                quality: existing.quality.clone(),
            };
            drop(ready);
            drop(file);
            let _ = std::fs::remove_dir_all(&folder);
            if !in_place {
                downloaded.cleanup();
            }
            return Ok(settled);
        }
        ready.push_back(Ready {
            song: song.to_string(),
            whole: Arc::clone(&file),
            folder,
            info: info.clone(),
            quality: quality.clone(),
            requested: requested.clone(),
        });
        drop(ready);
        if !in_place {
            downloaded.cleanup();
        }
        Ok(Settled {
            file,
            kept: None,
            info: info.clone(),
            quality: quality.clone(),
        })
    }

    /// How a job stands.
    pub fn status(&self, token: &str) -> Result<PlayStatus, Trouble> {
        Ok(self.job(token)?.status(token))
    }

    /// Waits at most `wait` until the song can be read or the job has ended, then says how it stands.
    pub fn await_ready(&self, token: &str, wait: Duration) -> Result<PlayStatus, Trouble> {
        let job = self.job(token)?;
        let until = Instant::now() + wait;
        let mut state = lock(&job.state);
        loop {
            if state.growing.is_some() || state.whole.is_some() || state.finished {
                break;
            }
            let now = Instant::now();
            if now >= until {
                break;
            }
            state = job
                .changed
                .wait_timeout(state, until - now)
                .map(|(guard, _)| guard)
                .unwrap_or_else(|poisoned| poisoned.into_inner().0);
        }
        drop(state);
        Ok(job.status(token))
    }

    /// Tells the download to stop.
    pub fn cancel(&self, token: &str) {
        if let Ok(job) = self.job(token) {
            job.cancel.store(true, Ordering::SeqCst);
        }
    }

    /// Lets go of a job: a download still running is stopped, and a file kept for the caller is removed.
    pub fn release(&self, token: &str) {
        let job = lock(&self.jobs).remove(token);
        if let Some(job) = job {
            job.released.store(true, Ordering::SeqCst);
            job.cancel.store(true, Ordering::SeqCst);
            job.drop_files();
            job.changed.notify_all();
            self.trim();
        }
    }

    /// Reads up to `buf.len()` bytes of the song from `offset`, waiting at most `wait` for bytes still coming in.
    /// `Ok(Some(n))`: `n` bytes (0 is the end); `Ok(None)`: not in yet, ask again; `Err`: it cannot be read (the
    /// download failed, or it is not a job any more).
    pub fn read_at(
        &self,
        token: &str,
        offset: u64,
        buf: &mut [u8],
        wait: Duration,
    ) -> Result<Option<usize>, String> {
        let job = self.job(token).map_err(|t| t.message().to_string())?;
        let until = Instant::now() + wait;
        loop {
            let (whole, growing, failure) = {
                let state = lock(&job.state);
                (
                    state.whole.as_ref().map(|w| Arc::clone(&w.file)),
                    state.growing.as_ref().map(|(g, _)| Arc::clone(g)),
                    state.failure.clone(),
                )
            };
            // Whole beats growing: the file is final and read through its own handle.
            if let Some(whole) = whole {
                return whole.read(offset, buf).map(Some).map_err(|e| e.to_string());
            }
            if let Some(growing) = growing {
                let left = until.saturating_duration_since(Instant::now());
                return match growing.read_at_for(offset, buf, left) {
                    Ok(read) => Ok(read),
                    Err(error) => {
                        // It may have just become whole (the growing file was moved into the cache).
                        let whole = lock(&job.state).whole.as_ref().map(|w| Arc::clone(&w.file));
                        match whole {
                            Some(whole) => whole.read(offset, buf).map(Some).map_err(|e| e.to_string()),
                            None => Err(error.to_string()),
                        }
                    }
                };
            }
            if let Some(failure) = failure {
                return Err(failure.message().to_string());
            }
            let state = lock(&job.state);
            if state.whole.is_some() || state.growing.is_some() || state.failure.is_some() {
                continue;
            }
            let now = Instant::now();
            if now >= until {
                return Ok(None);
            }
            let _ = job.changed.wait_timeout(state, until - now);
        }
    }

    /// Stops everything: every download is cancelled, every job and the cache are removed.
    pub fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        let jobs: Vec<Arc<Job>> = lock(&self.jobs).drain().map(|(_, j)| j).collect();
        for job in jobs {
            job.released.store(true, Ordering::SeqCst);
            job.cancel.store(true, Ordering::SeqCst);
            job.drop_files();
            job.changed.notify_all();
        }
        let all: Vec<Ready> = lock(&self.ready).drain(..).collect();
        for old in all {
            old.discard();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::sync::mpsc;
    use std::thread;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Scratch {
            let dir = std::env::temp_dir().join(format!("stash-play-{name}-{}-{}", std::process::id(), unique()));
            std::fs::create_dir_all(&dir).unwrap();
            Scratch(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn packages(scratch: &Scratch) -> Arc<Packages> {
        Packages::open(scratch.0.join("store"), [1u8; 32], "0.0.1").unwrap()
    }

    fn config(scratch: &Scratch) -> PlayConfig {
        PlayConfig {
            idle: Duration::ZERO,
            ..PlayConfig::new(scratch.0.join("ready"))
        }
    }

    /// A downloaded song in a work folder, as the crate hands one over.
    fn song_file(packages: &Packages, name: &str, bytes: &[u8]) -> Downloaded {
        let work = packages.work_folder().unwrap();
        let file = work.join(name);
        std::fs::write(&file, bytes).unwrap();
        Downloaded {
            file,
            work,
            metadata: json!({}),
            info: json!({ "codec": "aac", "sample_rate": 44100 }),
            decryption_key: None,
            quality: "HIGH".into(),
        }
    }

    fn quick(packages: Arc<Packages>) -> Downloader {
        Arc::new(move |_key, id, _request| Ok(song_file(&packages, "audio.m4a", format!("song {id}").as_bytes())))
    }

    fn wait_finished(player: &Player, token: &str) -> PlayStatus {
        for _ in 0..400 {
            let status = player.status(token).unwrap();
            if status.finished {
                return status;
            }
            thread::sleep(Duration::from_millis(10));
        }
        panic!("the job did not end");
    }

    fn opts() -> StartOptions {
        StartOptions {
            quality: None,
            for_playback: true,
        }
    }

    fn flac_head() -> Vec<u8> {
        let mut head = b"fLaC".to_vec();
        head.extend([0x80, 0, 0, 34]);
        let mut info = vec![0u8; 34];
        info[0..2].copy_from_slice(&4096u16.to_be_bytes());
        info[2..4].copy_from_slice(&4096u16.to_be_bytes());
        let rate = 44_100u32;
        info[10] = (rate >> 12) as u8;
        info[11] = (rate >> 4) as u8;
        info[12] = (((rate & 0xf) << 4) as u8) | (1 << 1);
        info[13] = 15 << 4;
        head.extend(info);
        head.resize(64 * 1024, 0);
        head
    }

    #[test]
    fn a_song_is_downloaded_cached_and_played_again_with_its_quality() {
        let scratch = Scratch::new("basic");
        let packages = packages(&scratch);
        let player = Player::with_downloader(Arc::clone(&packages), quick(Arc::clone(&packages)), config(&scratch));
        let first = player.start("k", "1", opts()).unwrap();
        let done = wait_finished(&player, &first.token);
        assert!(done.done, "{done:?}");
        assert_eq!(done.quality.as_deref(), Some("HIGH"));
        assert_eq!(done.codec.as_deref(), Some("aac"));
        let mut buf = [0u8; 16];
        assert_eq!(player.read_at(&first.token, 0, &mut buf, Duration::from_secs(1)).unwrap(), Some(6));
        assert_eq!(&buf[..6], b"song 1");
        // The cache holds it in its own folder, not the work folder.
        assert!(done.file.unwrap().starts_with(scratch.0.join("ready").to_str().unwrap()));
        // The same song again: ready at once, the quality kept.
        let again = player.start("k", "1", opts()).unwrap();
        assert!(again.done);
        assert_eq!(again.quality.as_deref(), Some("HIGH"));
    }

    #[test]
    fn a_growing_file_is_read_while_it_comes_in_and_a_slow_read_says_try_again() {
        let scratch = Scratch::new("live");
        let packages = packages(&scratch);
        let (go_tx, go_rx) = mpsc::channel::<()>();
        let go_rx = Mutex::new(go_rx);
        let pk = Arc::clone(&packages);
        let downloader: Downloader = Arc::new(move |_k, _i, request| {
            let work = pk.work_folder().unwrap();
            let (part, file) = (work.join("audio.flac.part"), work.join("audio.flac"));
            let head = flac_head();
            let total = head.len() as u64 * 3;
            let mut out = File::create(&part).unwrap();
            out.write_all(&head).unwrap();
            out.write_all(&head).unwrap();
            out.flush().unwrap();
            let transfer = request.transfer.clone().unwrap();
            let step = |written: u64, done: bool| {
                transfer(&Transfer { part: part.clone(), file: file.clone(), total, written, done })
            };
            step(head.len() as u64 * 2, false);
            // The rest comes when the test says so.
            go_rx.lock().unwrap().recv().unwrap();
            out.write_all(&head).unwrap();
            out.flush().unwrap();
            drop(out);
            std::fs::rename(&part, &file).unwrap();
            step(total, true);
            Ok(Downloaded {
                file, work, metadata: json!({}), info: json!({ "codec": "flac" }),
                decryption_key: None, quality: "LOSSLESS".into(),
            })
        });
        let player = Player::with_downloader(packages, downloader, config(&scratch));
        let started = player.start("k", "1", opts()).unwrap();
        let ready = player.await_ready(&started.token, Duration::from_secs(10)).unwrap();
        assert!(ready.playable && !ready.finished, "{ready:?}");
        assert_eq!(ready.codec.as_deref(), Some("flac"));
        assert_eq!(ready.sample_rate, Some(44_100));

        let mut buf = vec![0u8; 8];
        assert_eq!(player.read_at(&started.token, 0, &mut buf, Duration::from_secs(1)).unwrap(), Some(8));
        assert_eq!(&buf[..4], b"fLaC");
        // Bytes that are not in yet: a short wait says to try again, and does not wait out the stall.
        let at = flac_head().len() as u64 * 2 + 10;
        let began = Instant::now();
        assert_eq!(player.read_at(&started.token, at, &mut buf, Duration::from_millis(150)).unwrap(), None);
        assert!(began.elapsed() < Duration::from_secs(5));

        go_tx.send(()).unwrap();
        let done = wait_finished(&player, &started.token);
        assert!(done.done, "{done:?}");
        assert_eq!(player.read_at(&started.token, at, &mut buf, Duration::from_secs(1)).unwrap(), Some(8));
        let end = flac_head().len() as u64 * 3;
        assert_eq!(player.read_at(&started.token, end, &mut buf, Duration::from_secs(1)).unwrap(), Some(0));
    }

    /// The head of a fast-start MP4 with ALAC in it, 96 kHz and 24 bit by its cookie, filled up to 64 KiB.
    fn alac_head() -> Vec<u8> {
        fn mp4_box(name: &[u8; 4], body: &[u8]) -> Vec<u8> {
            let mut data = ((body.len() + 8) as u32).to_be_bytes().to_vec();
            data.extend_from_slice(name);
            data.extend_from_slice(body);
            data
        }
        let mut cookie = vec![0u8; 4];
        cookie.extend(4096u32.to_be_bytes());
        cookie.extend([0, 24, 40, 10, 14, 2, 0, 255]);
        cookie.extend([0u8; 8]);
        cookie.extend(96_000u32.to_be_bytes());
        let mut entry = vec![0u8; 28];
        entry.extend(mp4_box(b"alac", &cookie));
        let mut stsd = vec![0, 0, 0, 0, 0, 0, 0, 1];
        stsd.extend(mp4_box(b"alac", &entry));
        let mut handler = vec![0u8; 8];
        handler.extend(b"soun");
        handler.extend([0u8; 12]);
        let mut mdia = mp4_box(b"hdlr", &handler);
        mdia.extend(mp4_box(b"minf", &mp4_box(b"stbl", &mp4_box(b"stsd", &stsd))));
        let mut head = mp4_box(b"ftyp", b"M4A \0\0\0\0M4A mp42isom");
        head.extend(mp4_box(b"moov", &mp4_box(b"trak", &mp4_box(b"mdia", &mdia))));
        head.resize(64 * 1024, 0);
        head
    }

    #[test]
    fn a_song_whose_length_the_server_does_not_tell_is_played_while_it_comes_in() {
        let scratch = Scratch::new("no-length");
        let packages = packages(&scratch);
        let (go_tx, go_rx) = mpsc::channel::<()>();
        let go_rx = Mutex::new(go_rx);
        let pk = Arc::clone(&packages);
        let downloader: Downloader = Arc::new(move |_k, _i, request| {
            let work = pk.work_folder().unwrap();
            let (part, file) = (work.join("audio.m4a.part"), work.join("audio.m4a"));
            let head = alac_head();
            let mut out = File::create(&part).unwrap();
            let transfer = request.transfer.clone().unwrap();
            let step = |written: u64, done: bool| {
                transfer(&Transfer { part: part.clone(), file: file.clone(), total: 0, written, done })
            };
            step(0, false);
            out.write_all(&head).unwrap();
            out.flush().unwrap();
            step(head.len() as u64, false);
            // The rest comes when the test says so.
            go_rx.lock().unwrap().recv().unwrap();
            out.write_all(&[9u8; 1000]).unwrap();
            out.flush().unwrap();
            drop(out);
            std::fs::rename(&part, &file).unwrap();
            step(head.len() as u64 + 1000, true);
            Ok(Downloaded {
                file, work, metadata: json!({}), info: json!({ "codec": "alac", "sample_rate": 96_000, "bit_depth": 24 }),
                decryption_key: None, quality: "ALAC".into(),
            })
        });
        let player = Player::with_downloader(packages, downloader, config(&scratch));
        let started = player.start("k", "1", opts()).unwrap();
        let ready = player.await_ready(&started.token, Duration::from_secs(5)).unwrap();
        assert!(ready.playable && !ready.finished, "{ready:?}");
        assert_eq!(ready.codec.as_deref(), Some("alac"), "lossless from its first bytes, not taken for AAC");
        assert_eq!((ready.sample_rate, ready.bit_depth), (Some(96_000), Some(24)));
        assert_eq!(ready.content_type.as_deref(), Some("audio/mp4"));
        assert_eq!((ready.total, ready.bitrate), (None, None), "no length is made up");

        // Where the bytes in so far end is not the end of the song.
        let front = alac_head().len() as u64;
        let mut buf = vec![0u8; 2000];
        assert_eq!(player.read_at(&started.token, front, &mut buf, Duration::from_millis(150)).unwrap(), None);
        go_tx.send(()).unwrap();
        let done = wait_finished(&player, &started.token);
        assert!(done.done, "{done:?}");
        assert_eq!(done.total, Some(front + 1000));
        assert_eq!(player.read_at(&started.token, front, &mut buf, Duration::from_secs(1)).unwrap(), Some(1000));
        assert_eq!(player.read_at(&started.token, front + 1000, &mut buf, Duration::from_secs(1)).unwrap(), Some(0));
    }

    #[test]
    fn the_cache_is_held_to_its_bytes_and_a_song_in_use_is_never_evicted() {
        let scratch = Scratch::new("cap");
        let packages = packages(&scratch);
        let mut cfg = config(&scratch);
        cfg.ready_bytes = 25; // each song is 6 bytes: four fit
        let player = Player::with_downloader(Arc::clone(&packages), quick(Arc::clone(&packages)), cfg);
        let mut tokens = Vec::new();
        for id in 1..=6 {
            let started = player.start("k", &id.to_string(), opts()).unwrap();
            wait_finished(&player, &started.token);
            tokens.push(started.token);
        }
        // Song 1's job is still held (never released): it stays, however old.
        let mut buf = [0u8; 8];
        assert_eq!(player.read_at(&tokens[0], 0, &mut buf, Duration::from_secs(1)).unwrap(), Some(6));
        for token in &tokens[1..] {
            player.release(token);
        }
        let cached: Vec<String> = lock(&player.ready).iter().map(|r| r.song.clone()).collect();
        assert!(cached.contains(&"k\n1".to_string()), "{cached:?}");
        let bytes: u64 = lock(&player.ready).iter().map(|r| r.whole.size).sum();
        assert!(bytes <= 25, "{bytes}");
        // Only the folders of what is cached are on disk.
        let on_disk = std::fs::read_dir(scratch.0.join("ready")).unwrap().count();
        assert_eq!(on_disk, cached.len());
    }

    #[test]
    fn a_playing_song_survives_its_eviction() {
        let scratch = Scratch::new("evict");
        let packages = packages(&scratch);
        let mut cfg = config(&scratch);
        cfg.ready_songs = 1;
        let player = Player::with_downloader(Arc::clone(&packages), quick(Arc::clone(&packages)), cfg);
        let a = player.start("k", "a", opts()).unwrap();
        wait_finished(&player, &a.token);
        let b = player.start("k", "b", opts()).unwrap();
        wait_finished(&player, &b.token);
        // Both are held by their jobs, so neither was evicted yet; release a and it goes, but b still plays.
        player.release(&a.token);
        player.forget_ready("k");
        let mut buf = [0u8; 8];
        assert_eq!(player.read_at(&b.token, 0, &mut buf, Duration::from_secs(1)).unwrap(), Some(6));
        assert_eq!(&buf[..6], b"song b");
    }

    #[test]
    fn too_many_jobs_are_refused_until_one_is_idle() {
        let scratch = Scratch::new("jobs");
        let packages = packages(&scratch);
        let mut cfg = config(&scratch);
        cfg.jobs_most = 2;
        cfg.idle = Duration::from_secs(3600);
        let player = Player::with_downloader(Arc::clone(&packages), quick(Arc::clone(&packages)), cfg);
        for id in ["1", "2"] {
            let started = player.start("k", id, opts()).unwrap();
            wait_finished(&player, &started.token);
        }
        let refused = player.start("k", "3", opts()).unwrap_err();
        assert!(refused.message().contains("Too many"), "{refused:?}");

        let scratch = Scratch::new("jobs2");
        let packages = self::packages(&scratch);
        let mut cfg = config(&scratch);
        cfg.jobs_most = 2;
        let player = Player::with_downloader(Arc::clone(&packages), quick(Arc::clone(&packages)), cfg);
        let mut first = None;
        for id in ["1", "2", "3"] {
            let started = player.start("k", id, opts()).unwrap();
            wait_finished(&player, &started.token);
            first.get_or_insert(started.token);
        }
        // The oldest idle one made room.
        assert!(player.status(&first.unwrap()).is_err());
    }

    /// A downloader that waits for the cancel flag, as an extension stuck on the network does.
    fn stuck(packages: Arc<Packages>) -> Downloader {
        Arc::new(move |_k, _i, request| {
            let work = packages.work_folder().unwrap();
            while !request.cancel.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(5));
            }
            let _ = std::fs::remove_dir_all(&work);
            Err(Trouble::Failed("Addon download was cancelled".into()))
        })
    }

    #[test]
    fn cancelling_ends_a_read_that_waits_for_bytes() {
        let scratch = Scratch::new("cancel-read");
        let packages = packages(&scratch);
        let player = Player::with_downloader(Arc::clone(&packages), stuck(Arc::clone(&packages)), config(&scratch));
        let started = player.start("k", "1", opts()).unwrap();
        let reader = {
            let (player, token) = (Arc::clone(&player), started.token.clone());
            thread::spawn(move || {
                let mut buf = [0u8; 8];
                player.read_at(&token, 0, &mut buf, Duration::from_secs(30))
            })
        };
        thread::sleep(Duration::from_millis(100));
        let began = Instant::now();
        player.cancel(&started.token);
        let outcome = reader.join().unwrap();
        assert!(outcome.is_err(), "{outcome:?}");
        assert!(began.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn releasing_during_a_download_stops_it_and_removes_what_it_made() {
        let scratch = Scratch::new("release");
        let packages = packages(&scratch);
        let pk = Arc::clone(&packages);
        let finished = Arc::new(AtomicBool::new(false));
        let work_seen: Arc<Mutex<Option<PathBuf>>> = Arc::default();
        let downloader: Downloader = {
            let (finished, work_seen) = (Arc::clone(&finished), Arc::clone(&work_seen));
            Arc::new(move |_k, _i, request| {
                let done = song_file(&pk, "audio.m4a", b"late");
                *lock(&work_seen) = Some(done.work.clone());
                while !request.cancel.load(Ordering::SeqCst) {
                    thread::sleep(Duration::from_millis(5));
                }
                finished.store(true, Ordering::SeqCst);
                // The extension had finished just as it was told to stop.
                Ok(done)
            })
        };
        let player = Player::with_downloader(packages, downloader, config(&scratch));
        let started = player.start("k", "1", opts()).unwrap();
        // Release only once the extension is under way (it has made its work folder).
        for _ in 0..500 {
            if lock(&work_seen).is_some() {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert!(lock(&work_seen).is_some(), "the download never started");
        player.release(&started.token);
        for _ in 0..200 {
            if finished.load(Ordering::SeqCst) {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        thread::sleep(Duration::from_millis(200));
        let work = lock(&work_seen).clone().unwrap();
        assert!(!work.exists(), "the work folder of a released download goes");
        assert!(lock(&player.ready).is_empty(), "a released download is not cached");
        assert!(player.status(&started.token).is_err());
    }

    #[test]
    fn two_downloads_of_one_song_keep_one_file_and_both_play() {
        let scratch = Scratch::new("dup");
        let packages = packages(&scratch);
        let pk = Arc::clone(&packages);
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let downloader: Downloader = {
            let gate = Arc::clone(&gate);
            Arc::new(move |_k, _i, _request| {
                let (open, cv) = &*gate;
                let mut open = lock(open);
                while !*open {
                    open = cv.wait(open).unwrap();
                }
                drop(open);
                Ok(song_file(&pk, "audio.m4a", b"same song"))
            })
        };
        let player = Player::with_downloader(packages, downloader, config(&scratch));
        let one = player.start("k", "1", opts()).unwrap();
        let two = player.start("k", "1", opts()).unwrap();
        {
            let (open, cv) = &*gate;
            *lock(open) = true;
            cv.notify_all();
        }
        wait_finished(&player, &one.token);
        wait_finished(&player, &two.token);
        assert_eq!(lock(&player.ready).len(), 1);
        let mut buf = [0u8; 16];
        for token in [&one.token, &two.token] {
            assert_eq!(player.read_at(token, 0, &mut buf, Duration::from_secs(1)).unwrap(), Some(9));
            assert_eq!(&buf[..9], b"same song");
        }
        // Dropping one leaves the other playing.
        player.release(&one.token);
        assert_eq!(player.read_at(&two.token, 0, &mut buf, Duration::from_secs(1)).unwrap(), Some(9));
        assert_eq!(std::fs::read_dir(scratch.0.join("ready")).unwrap().count(), 1);
    }

    #[test]
    fn a_panicking_download_is_a_failed_job_and_the_next_one_still_runs() {
        let scratch = Scratch::new("panic");
        let packages = packages(&scratch);
        let pk = Arc::clone(&packages);
        let downloader: Downloader = Arc::new(move |_k, id, _request| {
            if id == "boom" {
                panic!("an extension broke the host");
            }
            Ok(song_file(&pk, "audio.m4a", b"fine"))
        });
        let mut cfg = config(&scratch);
        cfg.max_downloads = 1;
        let player = Player::with_downloader(packages, downloader, cfg);
        let boom = player.start("k", "boom", opts()).unwrap();
        let ended = wait_finished(&player, &boom.token);
        assert!(!ended.done);
        assert!(ended.failure.unwrap().message().contains("unexpected"));
        // The one slot was given back.
        let fine = player.start("k", "fine", opts()).unwrap();
        assert!(wait_finished(&player, &fine.token).done);
    }

    #[test]
    fn only_so_many_songs_download_at_once_and_the_others_are_queued() {
        let scratch = Scratch::new("queue");
        let packages = packages(&scratch);
        let pk = Arc::clone(&packages);
        let open = Arc::new(AtomicBool::new(false));
        let downloader: Downloader = {
            let open = Arc::clone(&open);
            Arc::new(move |_k, id, _request| {
                while !open.load(Ordering::SeqCst) {
                    thread::sleep(Duration::from_millis(5));
                }
                Ok(song_file(&pk, "audio.m4a", id.as_bytes()))
            })
        };
        let mut cfg = config(&scratch);
        cfg.max_downloads = 1;
        let player = Player::with_downloader(packages, downloader, cfg);
        let first = player.start("k", "a", opts()).unwrap();
        let second = player.start("k", "b", opts()).unwrap();
        thread::sleep(Duration::from_millis(200));
        // One slot: exactly one of the two is waiting for it (which one got it first is up to the threads).
        let stages: Vec<Option<String>> = [&first.token, &second.token]
            .iter()
            .map(|t| player.status(t).unwrap().stage)
            .collect();
        let queued = stages.iter().filter(|s| s.as_deref() == Some("queued")).count();
        assert_eq!(queued, 1, "{stages:?}");
        open.store(true, Ordering::SeqCst);
        assert!(wait_finished(&player, &first.token).done);
        assert!(wait_finished(&player, &second.token).done);
    }

    #[test]
    fn a_song_that_never_becomes_playable_is_cancelled() {
        let scratch = Scratch::new("slow");
        let packages = packages(&scratch);
        let mut cfg = config(&scratch);
        cfg.prepare_most = Duration::from_millis(150);
        let player = Player::with_downloader(Arc::clone(&packages), stuck(Arc::clone(&packages)), cfg);
        let started = player.start("k", "1", opts()).unwrap();
        let ended = wait_finished(&player, &started.token);
        assert!(ended.failure.unwrap().message().contains("too long"));
    }

    #[test]
    fn a_song_kept_for_the_caller_is_not_cut_by_the_prepare_limit() {
        let scratch = Scratch::new("keptslow");
        let packages = packages(&scratch);
        let mut cfg = config(&scratch);
        cfg.prepare_most = Duration::from_millis(100);
        let player = Player::with_downloader(Arc::clone(&packages), stuck(Arc::clone(&packages)), cfg);
        let started = player
            .start("k", "1", StartOptions { quality: None, for_playback: false })
            .unwrap();
        std::thread::sleep(Duration::from_millis(500));
        let now = player.status(&started.token).unwrap();
        assert!(!now.finished && now.failure.is_none(), "{now:?}");
        player.release(&started.token);
    }

    #[test]
    fn forgetting_an_extension_drops_its_songs_only() {
        let scratch = Scratch::new("forget");
        let packages = packages(&scratch);
        let player = Player::with_downloader(Arc::clone(&packages), quick(Arc::clone(&packages)), config(&scratch));
        for (key, id) in [("a", "1"), ("b", "1")] {
            let started = player.start(key, id, opts()).unwrap();
            wait_finished(&player, &started.token);
            player.release(&started.token);
        }
        player.forget_ready("a");
        let songs: Vec<String> = lock(&player.ready).iter().map(|r| r.song.clone()).collect();
        assert_eq!(songs, vec!["b\n1".to_string()]);
    }

    #[test]
    fn a_song_kept_for_the_caller_is_not_cached_and_goes_on_release() {
        let scratch = Scratch::new("kept");
        let packages = packages(&scratch);
        let player = Player::with_downloader(Arc::clone(&packages), quick(Arc::clone(&packages)), config(&scratch));
        let started = player
            .start("k", "1", StartOptions { quality: None, for_playback: false })
            .unwrap();
        let done = wait_finished(&player, &started.token);
        let file = PathBuf::from(done.file.unwrap());
        assert!(file.is_file());
        assert!(lock(&player.ready).is_empty());
        player.release(&started.token);
        assert!(!file.exists());
    }

    #[test]
    fn a_readers_bytes_survive_the_cache_being_cleared() {
        let scratch = Scratch::new("clear");
        let packages = packages(&scratch);
        let player = Player::with_downloader(Arc::clone(&packages), quick(Arc::clone(&packages)), config(&scratch));
        let started = player.start("k", "1", opts()).unwrap();
        wait_finished(&player, &started.token);
        player.forget_ready("k"); // the folder is gone, the job still holds the open file
        let mut buf = [0u8; 8];
        assert_eq!(player.read_at(&started.token, 0, &mut buf, Duration::from_secs(1)).unwrap(), Some(6));
    }

    #[test]
    fn a_song_read_lately_survives_the_cache_trim_while_nobody_holds_it() {
        let scratch = Scratch::new("recent");
        let packages = packages(&scratch);
        let mut cfg = config(&scratch);
        cfg.ready_songs = 1;
        cfg.idle = Duration::from_secs(3600);
        let player = Player::with_downloader(Arc::clone(&packages), quick(Arc::clone(&packages)), cfg);
        let a = player.start("k", "a", opts()).unwrap();
        wait_finished(&player, &a.token);
        let mut buf = [0u8; 8];
        assert_eq!(player.read_at(&a.token, 0, &mut buf, Duration::from_secs(1)).unwrap(), Some(6));
        // Nobody holds it any more, but it was just read: it stays when the next song makes the cache too big.
        player.release(&a.token);
        let b = player.start("k", "b", opts()).unwrap();
        wait_finished(&player, &b.token);
        let songs: Vec<String> = lock(&player.ready).iter().map(|r| r.song.clone()).collect();
        assert_eq!(songs, vec!["k\na".to_string(), "k\nb".to_string()]);
    }

    #[test]
    fn a_failed_job_that_kept_nothing_makes_room_like_any_idle_one() {
        let scratch = Scratch::new("failed-room");
        let packages = packages(&scratch);
        let downloader: Downloader = Arc::new(|_k, _i, _r| Err(Trouble::Failed("no".into())));
        let mut cfg = config(&scratch);
        cfg.jobs_most = 2;
        let player = Player::with_downloader(packages, downloader, cfg);
        for id in ["1", "2", "3", "4"] {
            // Not for playback: it still has no file, so it is not held for a caller.
            let started = player
                .start("k", id, StartOptions { quality: None, for_playback: false })
                .unwrap();
            wait_finished(&player, &started.token);
        }
        assert!(lock(&player.jobs).len() <= 2);
    }

    #[test]
    fn cancelling_a_queued_job_never_runs_its_download() {
        let scratch = Scratch::new("cancel-queued");
        let packages = packages(&scratch);
        let pk = Arc::clone(&packages);
        let open = Arc::new(AtomicBool::new(false));
        let ran: Arc<Mutex<Vec<String>>> = Arc::default();
        let downloader: Downloader = {
            let (open, ran) = (Arc::clone(&open), Arc::clone(&ran));
            Arc::new(move |_k, id, _request| {
                lock(&ran).push(id.to_string());
                while !open.load(Ordering::SeqCst) {
                    thread::sleep(Duration::from_millis(5));
                }
                Ok(song_file(&pk, "audio.m4a", id.as_bytes()))
            })
        };
        let mut cfg = config(&scratch);
        cfg.max_downloads = 1;
        let player = Player::with_downloader(packages, downloader, cfg);
        let first = player.start("k", "a", opts()).unwrap();
        // The first holds the slot before the second is asked for.
        for _ in 0..500 {
            if !lock(&ran).is_empty() {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        let second = player.start("k", "b", opts()).unwrap();
        thread::sleep(Duration::from_millis(100));
        assert_eq!(player.status(&second.token).unwrap().stage.as_deref(), Some("queued"));
        player.cancel(&second.token);
        let ended = wait_finished(&player, &second.token);
        assert!(!ended.done);
        assert!(ended.failure.unwrap().message().contains("cancelled"));
        open.store(true, Ordering::SeqCst);
        assert!(wait_finished(&player, &first.token).done);
        assert_eq!(*lock(&ran), vec!["a".to_string()], "the cancelled song's download never started");
    }

    #[test]
    fn releasing_at_any_moment_leaves_no_work_folder_behind() {
        // A release lands before, during or after the download settles: whichever, what the job owned is gone.
        let scratch = Scratch::new("release-race");
        let packages = packages(&scratch);
        let pk = Arc::clone(&packages);
        let downloader: Downloader = Arc::new(move |_k, id, _request| {
            thread::sleep(Duration::from_millis(3));
            Ok(song_file(&pk, "audio.m4a", id.as_bytes()))
        });
        let player = Player::with_downloader(Arc::clone(&packages), downloader, config(&scratch));
        for round in 0..40u64 {
            let started = player
                .start("k", &format!("kept{round}"), StartOptions { quality: None, for_playback: false })
                .unwrap();
            thread::sleep(Duration::from_micros(round * 150));
            player.release(&started.token);
        }
        // Let every download thread end, then look at the store's work folder.
        thread::sleep(Duration::from_millis(500));
        let work = scratch.0.join("store").join("work");
        let left = std::fs::read_dir(&work).map(|d| d.count()).unwrap_or(0);
        assert_eq!(left, 0, "work folders left behind");
    }

    #[test]
    fn a_song_forgotten_while_it_downloads_is_not_cached_but_still_plays() {
        let scratch = Scratch::new("stale");
        let packages = packages(&scratch);
        let pk = Arc::clone(&packages);
        let open = Arc::new(AtomicBool::new(false));
        let downloader: Downloader = {
            let open = Arc::clone(&open);
            Arc::new(move |_k, _i, _request| {
                while !open.load(Ordering::SeqCst) {
                    thread::sleep(Duration::from_millis(5));
                }
                Ok(song_file(&pk, "audio.m4a", b"stale?"))
            })
        };
        let player = Player::with_downloader(packages, downloader, config(&scratch));
        let started = player.start("k", "1", opts()).unwrap();
        // Its settings change meanwhile: what it brings was made under the old ones.
        player.forget_ready("k");
        open.store(true, Ordering::SeqCst);
        let done = wait_finished(&player, &started.token);
        assert!(done.done, "{done:?}");
        assert!(lock(&player.ready).is_empty(), "not cached");
        let mut buf = [0u8; 8];
        assert_eq!(player.read_at(&started.token, 0, &mut buf, Duration::from_secs(1)).unwrap(), Some(6));
        let file = PathBuf::from(done.file.unwrap());
        assert!(file.is_file());
        player.release(&started.token);
        assert!(!file.exists(), "the job's own folder goes with it");
    }

    #[test]
    fn a_second_download_of_a_song_reports_the_first_ones_file_and_quality() {
        let scratch = Scratch::new("dup-report");
        let packages = packages(&scratch);
        let pk = Arc::clone(&packages);
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let calls = Arc::new(AtomicU64::new(0));
        let downloader: Downloader = {
            let (gate, calls) = (Arc::clone(&gate), Arc::clone(&calls));
            Arc::new(move |_k, _i, _request| {
                let n = calls.fetch_add(1, Ordering::SeqCst);
                // Both downloads are under way before either settles.
                let (open, cv) = &*gate;
                let mut open = lock(open);
                while !*open {
                    open = cv.wait(open).unwrap();
                }
                drop(open);
                let mut done = song_file(&pk, "audio.m4a", b"same");
                // Each brings its own quality; the song kept is the first one's.
                done.quality = format!("QUALITY{n}");
                Ok(done)
            })
        };
        let player = Player::with_downloader(packages, downloader, config(&scratch));
        let one = player.start("k", "1", opts()).unwrap();
        let two = player.start("k", "1", opts()).unwrap();
        {
            let (open, cv) = &*gate;
            *lock(open) = true;
            cv.notify_all();
        }
        let first = wait_finished(&player, &one.token);
        let second = wait_finished(&player, &two.token);
        assert!(first.done && second.done);
        assert_eq!(first.file, second.file, "one file for the song");
        assert_eq!(first.quality, second.quality, "the quality of the file that is kept");
        assert_eq!(lock(&player.ready).len(), 1);
    }

    #[test]
    fn a_download_that_is_not_played_as_it_comes_in_still_says_its_length() {
        let scratch = Scratch::new("length");
        let packages = packages(&scratch);
        let pk = Arc::clone(&packages);
        let open = Arc::new(AtomicBool::new(false));
        let downloader: Downloader = {
            let open = Arc::clone(&open);
            Arc::new(move |_k, _i, request| {
                let work = pk.work_folder().unwrap();
                let transfer = request.transfer.clone().unwrap();
                transfer(&Transfer {
                    part: work.join("audio.ogg.part"),
                    file: work.join("audio.ogg"),
                    total: 1000,
                    written: 100,
                    done: false,
                });
                while !open.load(Ordering::SeqCst) {
                    thread::sleep(Duration::from_millis(5));
                }
                let file = work.join("audio.ogg");
                std::fs::write(&file, b"ogg").unwrap();
                Ok(Downloaded {
                    file,
                    work,
                    metadata: json!({}),
                    info: json!({ "codec": "opus" }),
                    decryption_key: None,
                    quality: "HIGH".into(),
                })
            })
        };
        let player = Player::with_downloader(packages, downloader, config(&scratch));
        let started = player.start("k", "1", opts()).unwrap();
        let mut seen = None;
        for _ in 0..200 {
            let status = player.status(&started.token).unwrap();
            if status.total.is_some() {
                seen = Some(status);
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        let seen = seen.expect("the length is said while it comes in");
        assert_eq!(seen.total, Some(1000));
        assert_eq!(seen.written, 100);
        assert!(!seen.playable, "an ogg file is not played as it arrives");
        open.store(true, Ordering::SeqCst);
        wait_finished(&player, &started.token);
    }

    /// A downloader that answers at the quality it is asked for, counting its downloads.
    fn by_quality(packages: Arc<Packages>, calls: Arc<AtomicU64>) -> Downloader {
        Arc::new(move |_k, _i, request| {
            calls.fetch_add(1, Ordering::SeqCst);
            let quality = request.quality.clone().unwrap_or_else(|| "BEST".into());
            let mut done = song_file(&packages, "audio.m4a", quality.as_bytes());
            done.quality = quality;
            Ok(done)
        })
    }

    fn asking(quality: Option<&str>) -> StartOptions {
        StartOptions { quality: quality.map(str::to_string), for_playback: true }
    }

    #[test]
    fn the_cache_is_keyed_by_song_and_quality() {
        let scratch = Scratch::new("quality");
        let packages = packages(&scratch);
        let calls = Arc::new(AtomicU64::new(0));
        let player = Player::with_downloader(Arc::clone(&packages), by_quality(Arc::clone(&packages), Arc::clone(&calls)), config(&scratch));
        let cd = player.start("k", "1", asking(Some("CD"))).unwrap();
        assert_eq!(wait_finished(&player, &cd.token).quality.as_deref(), Some("CD"));
        // The same quality again is a hit, with no download.
        let again = player.start("k", "1", asking(Some("CD"))).unwrap();
        assert!(again.done);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        // Hi-Res is NOT answered with the CD file: it is downloaded, and both are kept.
        let hires = player.start("k", "1", asking(Some("HIRES"))).unwrap();
        let done = wait_finished(&player, &hires.token);
        assert_eq!(done.quality.as_deref(), Some("HIRES"));
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert_eq!(lock(&player.ready).len(), 2);
        // Asking for no quality in particular takes what is there.
        let any = player.start("k", "1", asking(None)).unwrap();
        assert!(any.done);
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        // Each quality is a hit of its own afterwards.
        assert!(player.start("k", "1", asking(Some("HIRES"))).unwrap().done);
        assert!(player.start("k", "1", asking(Some("CD"))).unwrap().done);
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    /// A downloader that blocks until the test opens its gate, noting the songs it began.
    fn blocking(packages: Arc<Packages>, begun: Arc<Mutex<Vec<String>>>, open: Arc<(Mutex<bool>, Condvar)>) -> Downloader {
        Arc::new(move |_k, id, _request| {
            lock(&begun).push(id.to_string());
            let (flag, cv) = &*open;
            let mut flag = lock(flag);
            while !*flag {
                flag = cv.wait(flag).unwrap();
            }
            drop(flag);
            Ok(song_file(&packages, "audio.m4a", id.as_bytes()))
        })
    }

    fn keeping() -> StartOptions {
        StartOptions { quality: None, for_playback: false }
    }

    fn wait_for(what: &str, mut check: impl FnMut() -> bool) {
        for _ in 0..300 {
            if check() {
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
        panic!("never: {what}");
    }

    #[test]
    fn songs_being_kept_never_hold_the_last_slot_so_a_play_starts_at_once() {
        let scratch = Scratch::new("keeps-cap");
        let packages = packages(&scratch);
        let begun = Arc::new(Mutex::new(Vec::new()));
        let open = Arc::new((Mutex::new(false), Condvar::new()));
        let mut cfg = config(&scratch);
        cfg.max_downloads = 3;
        let player = Player::with_downloader(Arc::clone(&packages), blocking(Arc::clone(&packages), Arc::clone(&begun), Arc::clone(&open)), cfg);
        // Four songs to keep: only two (slots - 1) run; the others queue though a slot is free.
        let kept: Vec<_> = (1..=4).map(|n| player.start("k", &format!("keep{n}"), keeping()).unwrap()).collect();
        wait_for("two keeps began", || lock(&begun).len() == 2);
        thread::sleep(Duration::from_millis(250));
        assert_eq!(lock(&begun).len(), 2, "a third keep took the last slot");
        // A play begins at once.
        let play = player.start("k", "play", opts()).unwrap();
        wait_for("the play began", || lock(&begun).iter().any(|id| id == "play"));
        let _ = (&kept, &play);
        // Let everything go.
        {
            let (flag, cv) = &*open;
            *lock(flag) = true;
            cv.notify_all();
        }
        for t in kept.iter().chain([&play]) {
            wait_finished(&player, &t.token);
        }
    }

    #[test]
    fn a_waiting_play_goes_before_a_waiting_keep() {
        let scratch = Scratch::new("play-first");
        let packages = packages(&scratch);
        let begun = Arc::new(Mutex::new(Vec::new()));
        let open = Arc::new((Mutex::new(false), Condvar::new()));
        let mut cfg = config(&scratch);
        cfg.max_downloads = 1;
        let player = Player::with_downloader(Arc::clone(&packages), blocking(Arc::clone(&packages), Arc::clone(&begun), Arc::clone(&open)), cfg);
        // One slot, taken by a play. A keep queues first, then another play.
        let first = player.start("k", "first", opts()).unwrap();
        wait_for("the first began", || lock(&begun).len() == 1);
        let keep = player.start("k", "keep", keeping()).unwrap();
        thread::sleep(Duration::from_millis(50));
        let second = player.start("k", "second", opts()).unwrap();
        // The second play is waiting at the gate before the slot is freed (not a guess by time: a busy machine is slow).
        wait_for("the second play waits", || lock(&player.gate.slots).plays_waiting == 1);
        // Free the slot: the play that came later goes ahead of the keep that came earlier.
        {
            let (flag, cv) = &*open;
            *lock(flag) = true;
            cv.notify_all();
        }
        for t in [&first, &second, &keep] {
            wait_finished(&player, &t.token);
        }
        assert_eq!(*lock(&begun), vec!["first".to_string(), "second".to_string(), "keep".to_string()]);
    }

    #[test]
    fn a_keep_waiting_for_a_slot_can_be_cancelled() {
        let scratch = Scratch::new("keep-cancel");
        let packages = packages(&scratch);
        let begun = Arc::new(Mutex::new(Vec::new()));
        let open = Arc::new((Mutex::new(false), Condvar::new()));
        let mut cfg = config(&scratch);
        cfg.max_downloads = 1;
        let player = Player::with_downloader(Arc::clone(&packages), blocking(Arc::clone(&packages), Arc::clone(&begun), Arc::clone(&open)), cfg);
        let held = player.start("k", "held", opts()).unwrap();
        wait_for("the first began", || lock(&begun).len() == 1);
        let queued = player.start("k", "queued", keeping()).unwrap();
        player.release(&queued.token);
        thread::sleep(Duration::from_millis(250));
        assert_eq!(lock(&begun).len(), 1, "a released keep never began");
        {
            let (flag, cv) = &*open;
            *lock(flag) = true;
            cv.notify_all();
        }
        wait_finished(&player, &held.token);
    }
}
