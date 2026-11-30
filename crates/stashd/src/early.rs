//! The first pieces of a song, fetched early. A lossless song arrives as a DASH playlist: the add-on's answer, then the
//! playlist, then the song's first piece (its `init`), then its first audio pieces, each asked for only after the one
//! before it was read. As soon as the add-on has answered, the relay asks for the playlist, and once it has it for the
//! first pieces it names, all at once; what the engine asks of the relay first is then given from memory, or, when it
//! is still on its way, waited for (never asked twice).
//!
//! Only what the engine would ask of the relay anyway is fetched, through the same agents (so every connection is held
//! to the add-on's reach), and only for as long as the song is about to play: a small, short-lived store. Nothing is
//! written to disk, and nothing of a stream's address or token is ever logged.

use std::collections::HashMap;
use std::io::Read;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use stash_core::downloads::{self, Upstream};
use stash_core::reach::Reach;
use url::Url;

use crate::pieces;

/// How much is kept at most, together.
pub(crate) const MOST_BYTES: usize = 24 * 1024 * 1024;
/// The largest piece kept (a larger one is left to be fetched when the engine asks).
const MOST_PIECE: usize = 8 * 1024 * 1024;
/// The largest playlist read early.
const MOST_PLAYLIST: usize = 4 * 1024 * 1024;
/// How many pieces are kept at most.
const MOST_PIECES: usize = 48;
/// How long a piece is kept: a song fetched ahead for the queue's next place plays within a song's length.
const KEPT_FOR: Duration = Duration::from_secs(5 * 60);
/// How many pieces after the playlist are fetched early: the first piece of the song, and the first audio pieces.
const FIRST_PIECES: usize = 3;
/// How long the engine's request waits for a piece that is on its way (the fetch's own limits are shorter).
const WAIT_FOR: Duration = Duration::from_secs(45);

/// What a fetched answer is kept under: where it came from (as the relay asks for it), the range asked, and the reach
/// it was asked within (an answer is not given to an add-on that may reach less far than the one that asked for it).
type Key = (String, Option<String>, Reach);

/// An answer kept whole.
pub(crate) struct Piece {
    pub url: String,
    pub status: u16,
    pub content_type: Option<String>,
    pub range: Option<String>,
    pub ranges: bool,
    pub body: Arc<Vec<u8>>,
}

impl Piece {
    /// The answer as the relay reads one from a server.
    pub(crate) fn upstream(&self) -> Upstream {
        Upstream {
            url: self.url.clone(),
            status: self.status,
            content_type: self.content_type.clone(),
            length: Some(self.body.len() as u64),
            range: self.range.clone(),
            ranges: self.ranges,
            encoded: false,
            body: Box::new(std::io::Cursor::new(Shared(Arc::clone(&self.body)))),
        }
    }
}

/// Bytes shared with the store, read from the start.
struct Shared(Arc<Vec<u8>>);

impl AsRef<[u8]> for Shared {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

enum State {
    /// On its way.
    Pending,
    /// Arrived (`None`: it could not be fetched whole, and is asked for as usual).
    Done(Option<Arc<Piece>>),
}

struct Slot {
    state: Mutex<State>,
    ready: Condvar,
    at: Instant,
}

/// The store.
pub(crate) struct Early {
    slots: Mutex<HashMap<Key, Arc<Slot>>>,
    /// How long an answer is kept.
    kept_for: Duration,
    /// Counts what was fetched ahead (for the tests, and the notes).
    fetched: std::sync::atomic::AtomicUsize,
}

impl Default for Early {
    fn default() -> Self {
        Self::new()
    }
}

/// The key an address (as the relay asks for it) and a range are kept under: the address as a URL writes it, without
/// its fragment.
fn key_of(url: &str, range: Option<&str>, reach: Reach) -> Option<Key> {
    let mut url = Url::parse(url).ok()?;
    url.set_fragment(None);
    Some((url.to_string(), range.map(|r| r.trim().to_string()), reach))
}

impl Early {
    pub(crate) fn new() -> Self {
        Self::keeping_for(KEPT_FOR)
    }

    /// A store that keeps answers `kept_for`.
    pub(crate) fn keeping_for(kept_for: Duration) -> Self {
        Self {
            slots: Mutex::new(HashMap::new()),
            kept_for,
            fetched: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    /// How many answers were fetched ahead.
    #[cfg(test)]
    pub(crate) fn fetched(&self) -> usize {
        self.fetched.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Answers kept (or on their way).
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.slots.lock().unwrap().len()
    }

    /// The bytes held.
    #[cfg(test)]
    pub(crate) fn bytes(&self) -> usize {
        self.held(&self.slots.lock().unwrap())
    }

    fn held(&self, slots: &HashMap<Key, Arc<Slot>>) -> usize {
        slots
            .values()
            .filter_map(|slot| match &*slot.state.lock().unwrap() {
                State::Done(Some(piece)) => Some(piece.body.len()),
                _ => None,
            })
            .sum()
    }

    /// Lets go of what is old, and of the oldest while there is more than the store may hold.
    fn tidy(&self, slots: &mut HashMap<Key, Arc<Slot>>) {
        slots.retain(|_, slot| slot.at.elapsed() < self.kept_for);
        loop {
            let over = slots.len() > MOST_PIECES || self.held(slots) > MOST_BYTES;
            if !over {
                return;
            }
            let Some(oldest) = slots
                .iter()
                .filter(|(_, slot)| matches!(*slot.state.lock().unwrap(), State::Done(_)))
                .min_by_key(|(_, slot)| slot.at)
                .map(|(key, _)| key.clone())
            else {
                return;
            };
            slots.remove(&oldest);
        }
    }

    /// Makes room for an answer to `key` that is to come: `None` when one is kept or on its way already.
    fn expect(&self, key: &Key) -> Option<Arc<Slot>> {
        let mut slots = self.slots.lock().unwrap();
        self.tidy(&mut slots);
        if slots.contains_key(key) {
            return None;
        }
        let slot = Arc::new(Slot {
            state: Mutex::new(State::Pending),
            ready: Condvar::new(),
            at: Instant::now(),
        });
        slots.insert(key.clone(), Arc::clone(&slot));
        Some(slot)
    }

    /// The answer to `key` has come (or could not be had).
    fn arrived(&self, key: &Key, slot: &Arc<Slot>, piece: Option<Piece>) {
        let piece = piece.map(Arc::new);
        if piece.is_some() {
            self.fetched
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        {
            let mut state = slot.state.lock().unwrap();
            *state = State::Done(piece.clone());
        }
        slot.ready.notify_all();
        let mut slots = self.slots.lock().unwrap();
        if piece.is_none() {
            slots.remove(key);
        } else {
            self.tidy(&mut slots);
        }
    }

    /// The answer kept for `url` (as the relay asks for it) within `reach` and `range`, waiting for it while it is on
    /// its way; `None` when none is kept or it could not be had.
    pub(crate) fn get(&self, url: &str, range: Option<&str>, reach: Reach) -> Option<Arc<Piece>> {
        let key = key_of(url, range, reach)?;
        let slot = self.slots.lock().unwrap().get(&key).cloned()?;
        if slot.at.elapsed() >= self.kept_for {
            return None;
        }
        let mut state = slot.state.lock().unwrap();
        let waited = Instant::now();
        while matches!(*state, State::Pending) {
            let left = WAIT_FOR.checked_sub(waited.elapsed())?;
            let (next, timeout) = slot.ready.wait_timeout(state, left).unwrap();
            state = next;
            if timeout.timed_out() && matches!(*state, State::Pending) {
                return None;
            }
        }
        match &*state {
            State::Done(piece) => piece.clone(),
            State::Pending => None,
        }
    }

    /// Starts fetching the first pieces of the song whose playlist is at `url` (named by an add-on of `reach`), on
    /// threads of their own: the playlist, then, once it is read, the pieces it names first.
    pub(crate) fn warm(self: &Arc<Self>, url: &Url, reach: Reach) {
        let Some(key) = key_of(url.as_str(), None, reach) else {
            return;
        };
        let Some(slot) = self.expect(&key) else {
            return;
        };
        let early = Arc::clone(self);
        let asked = url.to_string();
        let started = std::thread::Builder::new()
            .name("stash-early".into())
            .spawn(move || early.warm_playlist(&asked, reach, &key, &slot));
        if started.is_err() {
            // No thread: nothing is kept, and the engine asks as usual.
            let mut slots = self.slots.lock().unwrap();
            slots.retain(|_, slot| !matches!(*slot.state.lock().unwrap(), State::Pending));
        }
    }

    fn warm_playlist(self: &Arc<Self>, asked: &str, reach: Reach, key: &Key, slot: &Arc<Slot>) {
        let began = Instant::now();
        let Some(piece) = fetch_whole(asked, None, reach, MOST_PLAYLIST) else {
            self.arrived(key, slot, None);
            return;
        };
        stash_core::timing::note("early playlist", began.elapsed());
        let first = match std::str::from_utf8(&piece.body) {
            Ok(text) if pieces::kind_of(text) == Some(pieces::Kind::Dash) => Url::parse(&piece.url)
                .map(|landed| pieces::first_pieces(text, &landed, FIRST_PIECES))
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        // Each piece is expected before the playlist is let out: the engine reads the playlist, then asks for them,
        // and finds each on its way.
        let mut jobs = Vec::new();
        for url in first {
            if let Some(piece_key) = key_of(url.as_str(), None, reach)
                && let Some(piece_slot) = self.expect(&piece_key)
            {
                jobs.push((url, piece_key, piece_slot));
            }
        }
        self.arrived(key, slot, Some(piece));
        for (url, piece_key, piece_slot) in jobs {
            let early = Arc::clone(self);
            let spawned = {
                let (url, piece_key, piece_slot) =
                    (url.to_string(), piece_key.clone(), Arc::clone(&piece_slot));
                std::thread::Builder::new()
                    .name("stash-early".into())
                    .spawn(move || {
                        let began = Instant::now();
                        let piece = fetch_whole(&url, None, reach, MOST_PIECE);
                        stash_core::timing::note("early piece", began.elapsed());
                        early.arrived(&piece_key, &piece_slot, piece);
                    })
            };
            if spawned.is_err() {
                self.arrived(&piece_key, &piece_slot, None);
            }
        }
    }

    /// Keeps `piece` as the answer to `url`, as if it had been fetched early (for the tests).
    #[cfg(test)]
    pub(crate) fn put(&self, url: &str, range: Option<&str>, reach: Reach, piece: Piece) {
        let key = key_of(url, range, reach).unwrap();
        if let Some(slot) = self.expect(&key) {
            self.arrived(&key, &slot, Some(piece));
        }
    }
}

/// `url` (from `range` when asked), read whole through the stream agents: `None` when it does not answer, answers
/// with anything but its content, or is larger than `most`.
fn fetch_whole(url: &str, range: Option<&str>, reach: Reach, most: usize) -> Option<Piece> {
    let mut upstream = downloads::open_stream(url, reach, range).ok()?;
    let ok = match range {
        None => upstream.status == 200,
        Some(_) => upstream.status == 206,
    };
    if !ok || upstream.encoded || upstream.length.is_some_and(|n| n > most as u64) {
        return None;
    }
    let mut bytes = Vec::with_capacity(upstream.length.unwrap_or(0).min(most as u64) as usize);
    (&mut upstream.body)
        .take(most as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > most || upstream.length.is_some_and(|n| n != bytes.len() as u64) {
        return None;
    }
    Some(Piece {
        url: upstream.url,
        status: upstream.status,
        content_type: upstream.content_type,
        range: upstream.range,
        ranges: upstream.ranges,
        body: Arc::new(bytes),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn piece(text: &str) -> Piece {
        Piece {
            url: "https://cdn.example/x".into(),
            status: 200,
            content_type: Some("application/dash+xml".into()),
            range: None,
            ranges: false,
            body: Arc::new(text.as_bytes().to_vec()),
        }
    }

    fn read(mut upstream: Upstream) -> String {
        let mut text = String::new();
        upstream.body.read_to_string(&mut text).unwrap();
        text
    }

    #[test]
    fn a_kept_piece_is_given_whole_and_only_for_what_asked() {
        let early = Early::new();
        early.put(
            "https://cdn.example/a/init.mp4?x=1",
            None,
            Reach::Internet,
            piece("INIT"),
        );
        let hit = early
            .get("https://cdn.example/a/init.mp4?x=1", None, Reach::Internet)
            .unwrap();
        let upstream = hit.upstream();
        assert_eq!(upstream.status, 200);
        assert_eq!(upstream.length, Some(4));
        assert_eq!(read(upstream), "INIT");
        // Read again: it is kept.
        assert_eq!(read(hit.upstream()), "INIT");
        // Another address, another range or another reach is not the same answer.
        assert!(
            early
                .get("https://cdn.example/a/other.mp4", None, Reach::Internet)
                .is_none()
        );
        assert!(
            early
                .get(
                    "https://cdn.example/a/init.mp4?x=1",
                    Some("bytes=0-"),
                    Reach::Internet
                )
                .is_none()
        );
        assert!(
            early
                .get("https://cdn.example/a/init.mp4?x=1", None, Reach::Here)
                .is_none()
        );
    }

    #[test]
    fn what_is_kept_is_bounded_and_the_oldest_goes_first() {
        let early = Early::new();
        let one_mb = "x".repeat(1024 * 1024);
        for n in 0..40 {
            early.put(
                &format!("https://cdn.example/p{n}"),
                None,
                Reach::Internet,
                piece(&one_mb),
            );
        }
        assert!(early.bytes() <= MOST_BYTES, "{}", early.bytes());
        assert!(early.len() <= MOST_PIECES);
        // The newest is there; the first has gone.
        assert!(
            early
                .get("https://cdn.example/p39", None, Reach::Internet)
                .is_some()
        );
        assert!(
            early
                .get("https://cdn.example/p0", None, Reach::Internet)
                .is_none()
        );
    }

    #[test]
    fn a_piece_that_is_not_had_is_not_kept() {
        let early = Early::new();
        let key = key_of("https://cdn.example/gone", None, Reach::Internet).unwrap();
        let slot = early.expect(&key).unwrap();
        // While it is on its way no second fetch is started for it.
        assert!(early.expect(&key).is_none());
        early.arrived(&key, &slot, None);
        assert_eq!(early.len(), 0);
        assert!(
            early
                .get("https://cdn.example/gone", None, Reach::Internet)
                .is_none()
        );
    }

    #[test]
    fn a_request_waits_for_a_piece_on_its_way() {
        let early = Arc::new(Early::new());
        let key = key_of("https://cdn.example/slow", None, Reach::Internet).unwrap();
        let slot = early.expect(&key).unwrap();
        let later = Arc::clone(&early);
        let (key2, slot2) = (key.clone(), Arc::clone(&slot));
        let arriving = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(80));
            later.arrived(&key2, &slot2, Some(piece("LATE")));
        });
        let got = early
            .get("https://cdn.example/slow", None, Reach::Internet)
            .expect("waited for it");
        assert_eq!(read(got.upstream()), "LATE");
        arriving.join().unwrap();
    }
}

#[cfg(test)]
mod warm_tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};

    const MPD: &str = r#"<?xml version="1.0"?>
<MPD><Period><AdaptationSet><Representation id="F" bandwidth="1">
<SegmentTemplate timescale="1" initialization="i/0.mp4" media="i/$Number$.mp4" startNumber="1">
<SegmentTimeline><S d="4" r="9"/></SegmentTimeline></SegmentTemplate>
</Representation></AdaptationSet></Period></MPD>"#;

    /// A server on this computer for a playlist and its pieces; each path's requests are counted.
    fn server() -> (String, Arc<Mutex<HashMap<String, usize>>>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let hits = Arc::new(Mutex::new(HashMap::new()));
        let counted = Arc::clone(&hits);
        std::thread::spawn(move || {
            for connection in listener.incoming().flatten() {
                let counted = Arc::clone(&counted);
                std::thread::spawn(move || {
                    let mut writer = connection.try_clone().unwrap();
                    let mut reader = BufReader::new(connection);
                    loop {
                        let mut first = String::new();
                        if reader.read_line(&mut first).unwrap_or(0) == 0 {
                            return;
                        }
                        loop {
                            let mut line = String::new();
                            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                                return;
                            }
                            if line.trim().is_empty() {
                                break;
                            }
                        }
                        let path = first.split_whitespace().nth(1).unwrap_or("/").to_string();
                        *counted.lock().unwrap().entry(path.clone()).or_insert(0) += 1;
                        let (kind, body) = match path.as_str() {
                            "/m/song.mpd" => ("application/dash+xml", MPD.to_string()),
                            p if p.starts_with("/m/i/") => ("audio/mp4", format!("PIECE{p}")),
                            _ => ("text/plain", String::new()),
                        };
                        let status = if body.is_empty() {
                            "404 Not Found"
                        } else {
                            "200 OK"
                        };
                        let answer = format!(
                            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nContent-Type: {kind}\r\n\r\n{body}",
                            body.len()
                        );
                        if writer.write_all(answer.as_bytes()).is_err() {
                            return;
                        }
                    }
                });
            }
        });
        (base, hits)
    }

    fn text(piece: &Piece) -> String {
        String::from_utf8(piece.body.to_vec()).unwrap()
    }

    #[test]
    fn the_playlist_and_its_first_pieces_are_fetched_once_and_given_from_memory() {
        let (base, hits) = server();
        let early = Arc::new(Early::new());
        let playlist = Url::parse(&format!("{base}/m/song.mpd")).unwrap();
        early.warm(&playlist, Reach::Here);
        // A second warm for the same playlist (the next song queued twice, a click again) fetches nothing more.
        early.warm(&playlist, Reach::Here);
        // The engine's requests wait for what is on its way: the playlist, then the first piece, then the audio.
        let got = early
            .get(playlist.as_str(), None, Reach::Here)
            .expect("the playlist");
        assert!(text(&got).contains("<MPD>"));
        for n in 0..3 {
            let url = format!("{base}/m/i/{n}.mp4");
            let got = early
                .get(&url, None, Reach::Here)
                .unwrap_or_else(|| panic!("piece {n}"));
            assert_eq!(text(&got), format!("PIECE/m/i/{n}.mp4"));
        }
        // Not the fourth: that is for the engine to ask of the server.
        assert!(
            early
                .get(&format!("{base}/m/i/3.mp4"), None, Reach::Here)
                .is_none()
        );
        let hits = hits.lock().unwrap();
        for path in ["/m/song.mpd", "/m/i/0.mp4", "/m/i/1.mp4", "/m/i/2.mp4"] {
            assert_eq!(hits.get(path), Some(&1), "{path} fetched once");
        }
        assert_eq!(early.fetched(), 4);
        // A fetch ahead never goes farther than the add-on may: this playlist is on this computer.
        drop(hits);
        let farther = Early::new();
        let early = Arc::new(farther);
        early.warm(&playlist, Reach::Internet);
        assert!(
            early
                .get(playlist.as_str(), None, Reach::Internet)
                .is_none()
        );
        assert_eq!(early.fetched(), 0);
    }

    #[test]
    fn what_is_kept_goes_when_its_time_is_out() {
        let early = Early::keeping_for(Duration::from_millis(40));
        early.put(
            "https://cdn.example/a",
            None,
            Reach::Internet,
            Piece {
                url: "https://cdn.example/a".into(),
                status: 200,
                content_type: None,
                range: None,
                ranges: false,
                body: Arc::new(b"x".to_vec()),
            },
        );
        assert!(
            early
                .get("https://cdn.example/a", None, Reach::Internet)
                .is_some()
        );
        std::thread::sleep(Duration::from_millis(80));
        assert!(
            early
                .get("https://cdn.example/a", None, Reach::Internet)
                .is_none()
        );
    }
}
