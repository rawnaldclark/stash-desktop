//! The first pieces of a song, fetched early. A lossless song arrives as a DASH playlist: the add-on's answer, then the
//! playlist, then the song's first piece (its `init`), then its first audio pieces, each asked for only after the one
//! before it was read. As soon as the add-on has answered, the relay asks for the playlist, and once it has it for the
//! first pieces it names, all at once; what the engine asks of the relay first is then given from memory, or, when it
//! is still on its way, waited for (never asked twice).
//!
//! Only what the engine would ask of the relay anyway is fetched, through the same agents (so every connection is held
//! to the add-on's reach), and only for as long as the song is about to play: a small, short-lived store. Nothing is
//! written to disk, and nothing of a stream's address or token is ever logged.
//!
//! Fetching ahead is kept small: only a few fetches run at once (when busy, a song is not warmed), a newer song's
//! warm-up stops the reads of songs older than the one before it (the song playing and the one after it are both
//! kept going), and each fetch is given up on after [`FETCH_LIMIT`].

use std::collections::HashMap;
use std::io::Read;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use stash_core::downloads::{self, Upstream};
use stash_core::reach::Reach;
use url::Url;

use crate::pieces;

/// How much is kept at most, together (what is on its way counts by the length its server told).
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
/// How long one early fetch may take, answer and body together: the stream agent itself would let a body be read for
/// four hours (the engine plays as it reads), which is no wait for something fetched ahead.
const FETCH_LIMIT: Duration = Duration::from_secs(20);
/// How long the engine's request waits for a piece that is on its way before it asks the server itself.
const WAIT_FOR: Duration = Duration::from_secs(10);
/// How many early fetches of the songs that still count (see [`Early::superseded`]: the song playing and the next, a
/// playlist and three pieces each) run at once; a song is not warmed while that many are.
const MOST_IN_FLIGHT: usize = 8;
/// How many early fetches run at once, whichever song they are for (a fetch of an abandoned song ends as soon as it
/// next looks, but a slow server can hold it a while): the most threads this takes.
const MOST_THREADS: usize = 12;
/// How much of a body is read before the song's turn is looked at again.
const CHUNK: usize = 64 * 1024;

/// What a fetched answer is kept under: where it came from (as the relay asks for it), the range asked, and the reach
/// it was asked within (an answer is not given to an add-on that may reach less far than the one that asked for it).
/// What is fetched ahead is whole, so it is kept under no range.
type Key = (String, Option<String>, Reach);

/// An answer kept whole.
#[derive(Clone)]
pub(crate) struct Piece {
    pub url: String,
    pub status: u16,
    pub content_type: Option<String>,
    pub range: Option<String>,
    pub ranges: bool,
    pub body: Arc<Vec<u8>>,
}

/// Whether `range` asks for everything from the start ("bytes=0-"): what ffmpeg sends with every request. It is
/// answered from a piece kept whole, as a part.
pub(crate) fn from_start(range: Option<&str>) -> bool {
    range.is_some_and(|r| r.trim().eq_ignore_ascii_case("bytes=0-"))
}

impl Piece {
    /// The answer as the relay reads one from a server: as it came, or, when the engine asked "bytes=0-"
    /// (`from_start`), as the part it is (206, with the range it covers).
    pub(crate) fn upstream(&self, from_start: bool) -> Upstream {
        let n = self.body.len();
        let (status, range, ranges) = if from_start && n > 0 {
            (206, Some(format!("bytes 0-{}/{n}", n - 1)), true)
        } else {
            (self.status, self.range.clone(), self.ranges)
        };
        Upstream {
            url: self.url.clone(),
            status,
            content_type: self.content_type.clone(),
            length: Some(n as u64),
            range,
            ranges,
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
    /// While it is on its way: the length its server told, counted against what the store may hold.
    reserved: AtomicUsize,
}

/// The right to settle a slot: whatever happens to the fetch (a failure, a refused thread, a panic), a slot that was
/// not settled is let go when this is dropped, so nothing waits on it.
struct Ticket {
    early: Arc<Early>,
    key: Key,
    slot: Arc<Slot>,
    settled: bool,
}

impl Ticket {
    fn settle(mut self, piece: Option<Piece>) {
        self.settled = true;
        self.early.arrived(&self.key, &self.slot, piece);
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        if !self.settled {
            self.early.arrived(&self.key, &self.slot, None);
        }
    }
}

/// One early fetch running, for the warm-up `song` (counted until it is dropped, whatever ends it).
struct Flight {
    early: Arc<Early>,
    song: u64,
}

impl Drop for Flight {
    fn drop(&mut self) {
        let mut flights = self.early.flights.lock().unwrap();
        if let Some(n) = flights.get_mut(&self.song) {
            *n -= 1;
            if *n == 0 {
                flights.remove(&self.song);
            }
        }
    }
}

/// The store.
pub(crate) struct Early {
    slots: Mutex<HashMap<Key, Arc<Slot>>>,
    /// How long an answer is kept.
    kept_for: Duration,
    /// Counts what was fetched ahead (for the tests, and the notes).
    fetched: AtomicUsize,
    /// How many early fetches are running.
    flights: Mutex<HashMap<u64, usize>>,
    /// How long one early fetch may take.
    fetch_limit: Duration,
    /// Which song's warm-up is the newest: an older one stops reading when a newer one starts.
    generation: AtomicU64,
}

impl Default for Early {
    fn default() -> Self {
        Self::new()
    }
}

/// The key an address (as the relay asks for it) is kept under: the address as a URL writes it, without its fragment.
fn key_of(url: &str, reach: Reach) -> Option<Key> {
    let mut url = Url::parse(url).ok()?;
    url.set_fragment(None);
    Some((url.to_string(), None, reach))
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
            fetched: AtomicUsize::new(0),
            flights: Mutex::new(HashMap::new()),
            fetch_limit: FETCH_LIMIT,
            generation: AtomicU64::new(0),
        }
    }

    /// How many answers were fetched ahead.
    #[cfg(test)]
    pub(crate) fn fetched(&self) -> usize {
        self.fetched.load(Ordering::Relaxed)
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

    /// Takes a place among the running fetches for the warm-up `song`: `None` when [`MOST_IN_FLIGHT`] fetches of the
    /// songs that still count are running, or [`MOST_THREADS`] of any.
    fn flight(self: &Arc<Self>, song: u64) -> Option<Flight> {
        let mut flights = self.flights.lock().unwrap();
        let total: usize = flights.values().sum();
        let counting: usize = flights
            .iter()
            .filter(|(older, _)| !self.superseded(**older))
            .map(|(_, n)| n)
            .sum();
        if total >= MOST_THREADS || counting >= MOST_IN_FLIGHT {
            return None;
        }
        *flights.entry(song).or_insert(0) += 1;
        Some(Flight {
            early: Arc::clone(self),
            song,
        })
    }

    /// How many fetches are running.
    #[cfg(test)]
    fn running(&self) -> usize {
        self.flights.lock().unwrap().values().sum()
    }

    /// The bytes the store holds: what arrived, and the length of what is on its way.
    fn held(&self, slots: &HashMap<Key, Arc<Slot>>) -> usize {
        slots
            .values()
            .map(|slot| match &*slot.state.lock().unwrap() {
                State::Done(Some(piece)) => piece.body.len(),
                State::Done(None) => 0,
                State::Pending => slot.reserved.load(Ordering::Relaxed),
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
    fn expect(self: &Arc<Self>, key: &Key) -> Option<Ticket> {
        let mut slots = self.slots.lock().unwrap();
        self.tidy(&mut slots);
        if slots.contains_key(key) {
            return None;
        }
        let slot = Arc::new(Slot {
            state: Mutex::new(State::Pending),
            ready: Condvar::new(),
            at: Instant::now(),
            reserved: AtomicUsize::new(0),
        });
        slots.insert(key.clone(), Arc::clone(&slot));
        Some(Ticket {
            early: Arc::clone(self),
            key: key.clone(),
            slot,
            settled: false,
        })
    }

    /// The answer to `key` has come (or could not be had).
    fn arrived(&self, key: &Key, slot: &Arc<Slot>, piece: Option<Piece>) {
        let piece = piece.map(Arc::new);
        if piece.is_some() {
            self.fetched.fetch_add(1, Ordering::Relaxed);
        }
        // A slot that is let go leaves the map before anyone is told, so nobody who wakes finds it still there.
        if piece.is_none() {
            let mut slots = self.slots.lock().unwrap();
            // Only this slot: a newer one under the same key is another fetch's.
            if slots.get(key).is_some_and(|kept| Arc::ptr_eq(kept, slot)) {
                slots.remove(key);
            }
        }
        {
            let mut state = slot.state.lock().unwrap();
            *state = State::Done(piece.clone());
        }
        slot.ready.notify_all();
        if piece.is_some() {
            let mut slots = self.slots.lock().unwrap();
            self.tidy(&mut slots);
        }
    }

    /// The answer kept for `url` (as the relay asks for it) within `reach`, for a request that asks no range or
    /// "bytes=0-" (see [`from_start`]); waits for it while it is on its way. `None` when none is kept, another range
    /// is asked, or it could not be had.
    pub(crate) fn get(&self, url: &str, range: Option<&str>, reach: Reach) -> Option<Arc<Piece>> {
        if range.is_some() && !from_start(range) {
            return None;
        }
        let key = key_of(url, reach)?;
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
    /// threads of their own: the playlist, then, once it is read, the pieces it names first. Not while
    /// [`MOST_IN_FLIGHT`] fetches are running. The warm-up is marked newest first, so even one that is refused for
    /// want of room gives up the fetches of the songs before the last one.
    pub(crate) fn warm(self: &Arc<Self>, url: &Url, reach: Reach) {
        let Some(key) = key_of(url.as_str(), reach) else {
            return;
        };
        let song = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
        let Some(flight) = self.flight(song) else {
            return;
        };
        let Some(ticket) = self.expect(&key) else {
            return;
        };
        let early = Arc::clone(self);
        let asked = url.to_string();
        // A thread that cannot start drops the closure, and with it the ticket: the slot is let go and the engine asks
        // as usual.
        let _ = std::thread::Builder::new()
            .name("stash-early".into())
            .spawn(move || early.warm_playlist(&asked, reach, song, ticket, flight));
    }

    /// Whether `song`'s warm-up is given up on: two newer ones have begun since. The one before the newest is the song
    /// that is playing when the look-ahead warms the next, and it is not abandoned.
    fn superseded(&self, song: u64) -> bool {
        self.generation.load(Ordering::Acquire) > song.saturating_add(1)
    }

    fn warm_playlist(
        self: &Arc<Self>,
        asked: &str,
        reach: Reach,
        song: u64,
        ticket: Ticket,
        _flight: Flight,
    ) {
        let began = Instant::now();
        let Some(playlist) = self.fetch_whole(asked, reach, MOST_PLAYLIST, &ticket.slot, song)
        else {
            return;
        };
        stash_core::timing::note("early playlist", began.elapsed());
        // The pieces are worked out with care for what a strange playlist does to the arithmetic: a panic is no
        // pieces, and the ticket still lets the slot go.
        let first = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            match std::str::from_utf8(&playlist.body) {
                Ok(text) if pieces::kind_of(text) == Some(pieces::Kind::Dash) => {
                    Url::parse(&playlist.url)
                        .map(|landed| pieces::first_pieces(text, &landed, FIRST_PIECES))
                        .unwrap_or_default()
                }
                _ => Vec::new(),
            }
        }))
        .unwrap_or_default();
        if self.superseded(song) {
            return;
        }
        // Each piece is expected before the playlist is let out: the engine reads the playlist, then asks for them,
        // and finds each on its way.
        let mut jobs = Vec::new();
        for url in first {
            let Some(piece_key) = key_of(url.as_str(), reach) else {
                continue;
            };
            let Some(flight) = self.flight(song) else {
                break;
            };
            if let Some(piece_ticket) = self.expect(&piece_key) {
                jobs.push((url, piece_ticket, flight));
            }
        }
        // A playlist that came from elsewhere (a redirect) is kept under that address too: the engine is sent there.
        if playlist.url != asked
            && let Some(landed) = key_of(&playlist.url, reach)
            && let Some(alias) = self.expect(&landed)
        {
            alias.settle(Some(playlist.clone()));
        }
        ticket.settle(Some(playlist));
        for (url, piece_ticket, flight) in jobs {
            let early = Arc::clone(self);
            let _ = std::thread::Builder::new()
                .name("stash-early".into())
                .spawn(move || {
                    let _flight = flight;
                    let began = Instant::now();
                    let piece = early.fetch_whole(
                        url.as_str(),
                        reach,
                        MOST_PIECE,
                        &piece_ticket.slot,
                        song,
                    );
                    stash_core::timing::note("early piece", began.elapsed());
                    piece_ticket.settle(piece);
                });
        }
    }

    /// Counts the `n` bytes that are to come to `slot` against what the store may hold, from now on. Finished pieces
    /// (of songs played already) make room first, the oldest going first; the answer is no only when what is on its
    /// way alone is more than the store may hold.
    fn admit(&self, slot: &Slot, n: usize) -> bool {
        let mut slots = self.slots.lock().unwrap();
        slot.reserved.store(n, Ordering::Relaxed);
        self.tidy(&mut slots);
        self.held(&slots) <= MOST_BYTES
    }

    /// `url` read whole through the stream agents, for `slot` of the warm-up `song`: `None` when it does not answer in
    /// time, answers with anything but its content, is larger than `most` or than the store may hold, or a newer song's
    /// warm-up began meanwhile.
    fn fetch_whole(
        &self,
        url: &str,
        reach: Reach,
        most: usize,
        slot: &Slot,
        song: u64,
    ) -> Option<Piece> {
        if self.superseded(song) {
            return None;
        }
        let mut upstream =
            downloads::open_stream_within(url, reach, None, Some(self.fetch_limit)).ok()?;
        if upstream.status != 200
            || upstream.encoded
            || upstream.length.is_some_and(|n| n == 0 || n > most as u64)
        {
            return None;
        }
        if let Some(n) = upstream.length
            && !self.admit(slot, n as usize)
        {
            return None;
        }
        let mut bytes = Vec::with_capacity(upstream.length.unwrap_or(0).min(most as u64) as usize);
        let mut chunk = vec![0u8; CHUNK];
        loop {
            if self.superseded(song) {
                return None;
            }
            let n = upstream.body.read(&mut chunk).ok()?;
            if n == 0 {
                break;
            }
            bytes.extend_from_slice(&chunk[..n]);
            if bytes.len() > most {
                return None;
            }
            if upstream.length.is_none() {
                slot.reserved.store(bytes.len(), Ordering::Relaxed);
            }
        }
        if bytes.is_empty() || upstream.length.is_some_and(|n| n != bytes.len() as u64) {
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

    /// Keeps `piece` as the answer to `url`, as if it had been fetched early (for the tests).
    #[cfg(test)]
    pub(crate) fn put(self: &Arc<Self>, url: &str, reach: Reach, piece: Piece) {
        let key = key_of(url, reach).unwrap();
        if let Some(ticket) = self.expect(&key) {
            ticket.settle(Some(piece));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn piece(text: &str) -> Piece {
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
        let early = Arc::new(Early::new());
        early.put(
            "https://cdn.example/a/init.mp4?x=1",
            Reach::Internet,
            piece("INIT"),
        );
        let hit = early
            .get("https://cdn.example/a/init.mp4?x=1", None, Reach::Internet)
            .unwrap();
        let upstream = hit.upstream(false);
        assert_eq!(upstream.status, 200);
        assert_eq!(upstream.length, Some(4));
        assert_eq!(read(upstream), "INIT");
        // Read again: it is kept.
        assert_eq!(read(hit.upstream(false)), "INIT");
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
                    Some("bytes=5-"),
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
    fn what_the_player_asks_from_the_start_is_given_as_the_part_it_is() {
        let early = Arc::new(Early::new());
        early.put(
            "https://cdn.example/a/1.mp4",
            Reach::Internet,
            piece("0123456789"),
        );
        // ffmpeg sends "Range: bytes=0-" with every request: the piece kept whole answers it.
        let asked = Some("bytes=0-");
        assert!(
            from_start(asked)
                && from_start(Some(" Bytes=0- "))
                && !from_start(Some("bytes=1-"))
                && !from_start(None)
        );
        let hit = early
            .get("https://cdn.example/a/1.mp4", asked, Reach::Internet)
            .unwrap();
        let part = hit.upstream(true);
        assert_eq!(part.status, 206);
        assert_eq!(part.range.as_deref(), Some("bytes 0-9/10"));
        assert_eq!((part.length, part.ranges), (Some(10), true));
        assert_eq!(read(part), "0123456789");
        // Without a range it is the whole answer as it came.
        assert_eq!(hit.upstream(false).status, 200);
    }

    #[test]
    fn what_is_kept_is_bounded_and_the_oldest_goes_first() {
        let early = Arc::new(Early::new());
        let one_mb = "x".repeat(1024 * 1024);
        for n in 0..40 {
            early.put(
                &format!("https://cdn.example/p{n}"),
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
    fn the_length_of_a_piece_on_its_way_counts_against_what_may_be_held() {
        let early = Arc::new(Early::new());
        let key = key_of("https://cdn.example/big", Reach::Internet).unwrap();
        let ticket = early.expect(&key).unwrap();
        ticket
            .slot
            .reserved
            .store(MOST_BYTES + 1, Ordering::Relaxed);
        assert!(early.bytes() > MOST_BYTES);
    }

    #[test]
    fn a_piece_that_is_not_had_is_not_kept_and_a_lost_ticket_lets_go_of_its_slot() {
        let early = Arc::new(Early::new());
        let key = key_of("https://cdn.example/gone", Reach::Internet).unwrap();
        let ticket = early.expect(&key).unwrap();
        // While it is on its way no second fetch is started for it.
        assert!(early.expect(&key).is_none());
        ticket.settle(None);
        assert_eq!(early.len(), 0);
        assert!(
            early
                .get("https://cdn.example/gone", None, Reach::Internet)
                .is_none()
        );
        // A fetch that ends without settling (a panic, a thread that could not start) lets go of its own slot only.
        let lost = early.expect(&key).unwrap();
        let other = key_of("https://cdn.example/other", Reach::Internet).unwrap();
        let kept = early.expect(&other).unwrap();
        drop(lost);
        assert_eq!(early.len(), 1);
        // A late None for a slot already replaced does not take the newer one away.
        let old_slot = Arc::clone(&kept.slot);
        let newer = early.expect(&key).unwrap();
        early.arrived(&key, &old_slot, None);
        assert_eq!(early.len(), 2);
        drop(newer);
        drop(kept);
    }

    #[test]
    fn a_request_waits_for_a_piece_on_its_way() {
        let early = Arc::new(Early::new());
        let key = key_of("https://cdn.example/slow", Reach::Internet).unwrap();
        let ticket = early.expect(&key).unwrap();
        let arriving = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(80));
            ticket.settle(Some(piece("LATE")));
        });
        let got = early
            .get("https://cdn.example/slow", None, Reach::Internet)
            .expect("waited for it");
        assert_eq!(read(got.upstream(false)), "LATE");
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
                        if path.starts_with("/redir/") {
                            let answer = "HTTP/1.1 302 Found\r\nLocation: /m/song.mpd\r\nContent-Length: 0\r\n\r\n";
                            if writer.write_all(answer.as_bytes()).is_err() {
                                return;
                            }
                            continue;
                        }
                        if path.starts_with("/trickle/") {
                            // The headers at once, then a byte every 100 ms.
                            let head = "HTTP/1.1 200 OK\r\nContent-Length: 100\r\nContent-Type: application/dash+xml\r\n\r\n";
                            if writer.write_all(head.as_bytes()).is_err() {
                                return;
                            }
                            for _ in 0..100 {
                                std::thread::sleep(Duration::from_millis(100));
                                if writer.write_all(b"<").is_err() {
                                    return;
                                }
                            }
                            return;
                        }
                        // A playlist under /slow/ is slow to be answered.
                        if path.starts_with("/slow/") && path.ends_with(".mpd") {
                            std::thread::sleep(Duration::from_millis(300));
                        }
                        let (kind, body) = match path.as_str() {
                            p if p.ends_with("/song.mpd") => {
                                ("application/dash+xml", MPD.to_string())
                            }
                            p if p.contains("/i/") => ("audio/mp4", format!("PIECE{p}")),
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
        let early = Arc::new(Early::keeping_for(Duration::from_millis(40)));
        early.put(
            "https://cdn.example/a",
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

    /// A fetch that is running for the warm-up `song`, as far as the cap can tell.
    fn busy(early: &Arc<Early>, song: u64, n: usize) -> Vec<Flight> {
        (0..n).map(|_| early.flight(song).unwrap()).collect()
    }

    fn wait_for_none_running(early: &Early) {
        for _ in 0..100 {
            if early.running() == 0 {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn a_song_is_not_warmed_while_the_most_fetches_are_running() {
        let (base, hits) = server();
        let early = Arc::new(Early::new());
        let playlist = Url::parse(&format!("{base}/m/song.mpd")).unwrap();
        // The most that count are running (for the song before this one, which still counts).
        let running = busy(&early, 0, MOST_IN_FLIGHT);
        early.warm(&playlist, Reach::Here);
        assert_eq!(early.len(), 0);
        std::thread::sleep(Duration::from_millis(100));
        assert!(
            hits.lock().unwrap().is_empty(),
            "nothing was asked of the server"
        );
        // The refused warm-up was still marked newest: the generation moved on.
        assert_eq!(early.generation.load(Ordering::SeqCst), 1);
        // A place free, and it is warmed; the places taken are given back when the fetches end.
        drop(running);
        early.warm(&playlist, Reach::Here);
        assert!(early.get(playlist.as_str(), None, Reach::Here).is_some());
        for n in 0..3 {
            assert!(
                early
                    .get(&format!("{base}/m/i/{n}.mp4"), None, Reach::Here)
                    .is_some()
            );
        }
        wait_for_none_running(&early);
        assert_eq!(early.running(), 0);
    }

    #[test]
    fn fetches_of_abandoned_songs_do_not_hold_the_cap_but_the_threads_are_limited() {
        let early = Arc::new(Early::new());
        // Two newer warm-ups have begun: song 1's fetches no longer count against the cap...
        early.generation.store(5, Ordering::SeqCst);
        let old = busy(&early, 1, MOST_IN_FLIGHT);
        assert!(early.flight(5).is_some());
        // ...until the threads themselves are as many as may run.
        let more = busy(&early, 1, MOST_THREADS - MOST_IN_FLIGHT);
        assert!(early.flight(5).is_none());
        drop((old, more));
        assert!(early.flight(5).is_some());
    }

    #[test]
    fn a_newer_song_stops_the_reads_of_songs_before_the_one_that_is_playing() {
        let (base, hits) = server();
        let early = Arc::new(Early::new());
        let oldest = Url::parse(&format!("{base}/slow/song.mpd")).unwrap();
        let playing = Url::parse(&format!("{base}/m/song.mpd")).unwrap();
        let next = Url::parse(&format!("{base}/n/song.mpd")).unwrap();
        early.warm(&oldest, Reach::Here);
        early.warm(&playing, Reach::Here);
        // The look-ahead warms the next song: the one playing is not abandoned, the one before it is.
        early.warm(&next, Reach::Here);
        for url in [&playing, &next] {
            assert!(early.get(url.as_str(), None, Reach::Here).is_some());
        }
        for (dir, n) in [("m", 0), ("m", 2), ("n", 0), ("n", 2)] {
            assert!(
                early
                    .get(&format!("{base}/{dir}/i/{n}.mp4"), None, Reach::Here)
                    .is_some(),
                "{dir}/{n}"
            );
        }
        // The oldest song is given up on: none of its pieces is ever asked for.
        assert!(early.get(oldest.as_str(), None, Reach::Here).is_none());
        std::thread::sleep(Duration::from_millis(200));
        let hits = hits.lock().unwrap();
        assert!(!hits.keys().any(|p| p.starts_with("/slow/i/")), "{hits:?}");
        assert_eq!(early.len(), 8);
    }

    #[test]
    fn a_slow_body_is_given_up_on_at_the_limit_and_its_place_is_given_back() {
        let (base, _) = server();
        let mut store = Early::new();
        store.fetch_limit = Duration::from_millis(400);
        let early = Arc::new(store);
        let began = Instant::now();
        // The playlist's headers come at once, its body a byte at a time for ten seconds.
        let playlist = Url::parse(&format!("{base}/trickle/song.mpd")).unwrap();
        early.warm(&playlist, Reach::Here);
        assert!(early.get(playlist.as_str(), None, Reach::Here).is_none());
        assert!(
            began.elapsed() < Duration::from_secs(4),
            "{:?}",
            began.elapsed()
        );
        wait_for_none_running(&early);
        assert_eq!(early.running(), 0);
        assert_eq!(early.len(), 0);
    }

    #[test]
    fn a_read_in_progress_is_given_up_when_the_song_is_abandoned() {
        let (base, _) = server();
        let early = Arc::new(Early::new());
        let began = Instant::now();
        let trickling = Url::parse(&format!("{base}/trickle/song.mpd")).unwrap();
        early.warm(&trickling, Reach::Here);
        std::thread::sleep(Duration::from_millis(300));
        // Two songs after it: its body is being read when it is given up on.
        early.warm(
            &Url::parse(&format!("{base}/m/song.mpd")).unwrap(),
            Reach::Here,
        );
        early.warm(
            &Url::parse(&format!("{base}/n/song.mpd")).unwrap(),
            Reach::Here,
        );
        assert!(early.get(trickling.as_str(), None, Reach::Here).is_none());
        assert!(
            began.elapsed() < Duration::from_secs(4),
            "{:?}",
            began.elapsed()
        );
    }

    #[test]
    fn a_fetch_that_fails_gives_back_its_place() {
        let (base, _) = server();
        let early = Arc::new(Early::new());
        // The server has no such playlist (404).
        let playlist = Url::parse(&format!("{base}/missing/nothing")).unwrap();
        early.warm(&playlist, Reach::Here);
        assert!(early.get(playlist.as_str(), None, Reach::Here).is_none());
        wait_for_none_running(&early);
        assert_eq!(early.running(), 0);
        assert_eq!(early.len(), 0);
        // And one that panics after its place was taken: the place and the slot go with the thread.
        let flight = early.flight(7).unwrap();
        let key = key_of("https://cdn.example/panics", Reach::Internet).unwrap();
        let ticket = early.expect(&key).unwrap();
        let ended = std::thread::spawn(move || {
            let _held = (flight, ticket);
            panic!("a fetch that goes wrong");
        })
        .join();
        assert!(ended.is_err());
        assert_eq!(early.running(), 0);
        assert_eq!(early.len(), 0);
    }

    #[test]
    fn a_redirected_playlist_is_kept_under_both_addresses() {
        let (base, hits) = server();
        let early = Arc::new(Early::new());
        let asked = Url::parse(&format!("{base}/redir/song.mpd")).unwrap();
        early.warm(&asked, Reach::Here);
        let at_first = early.get(asked.as_str(), None, Reach::Here).unwrap();
        let landed = format!("{base}/m/song.mpd");
        let at_last = early.get(&landed, None, Reach::Here).unwrap();
        assert_eq!(at_first.body, at_last.body);
        assert_eq!(at_last.url, landed);
        // Its pieces are those named from where it landed, and each was asked for once.
        for n in 0..3 {
            assert!(
                early
                    .get(&format!("{base}/m/i/{n}.mp4"), None, Reach::Here)
                    .is_some()
            );
        }
        let hits = hits.lock().unwrap();
        assert_eq!(hits.get("/m/song.mpd"), Some(&1));
    }

    #[test]
    fn a_full_store_of_old_pieces_still_takes_a_new_song_s() {
        let early = Arc::new(Early::new());
        let three_mb = "x".repeat(3 * 1024 * 1024);
        // An old song's pieces fill the store...
        for n in 0..8 {
            early.put(
                &format!("https://cdn.example/old{n}"),
                Reach::Internet,
                tests::piece(&three_mb),
            );
        }
        assert_eq!(early.bytes(), MOST_BYTES);
        // ...and a hi-res song's 8 MB piece is let in: the oldest finished pieces make room.
        let key = key_of("https://cdn.example/new0", Reach::Internet).unwrap();
        let ticket = early.expect(&key).unwrap();
        assert!(early.admit(&ticket.slot, 8 * 1024 * 1024));
        assert!(early.bytes() <= MOST_BYTES);
        assert!(
            early
                .get("https://cdn.example/old7", None, Reach::Internet)
                .is_some()
        );
        assert!(
            early
                .get("https://cdn.example/old0", None, Reach::Internet)
                .is_none()
        );
        // What is on its way alone being more than the store may hold is refused.
        let other = key_of("https://cdn.example/new1", Reach::Internet).unwrap();
        let second = early.expect(&other).unwrap();
        assert!(!early.admit(&second.slot, MOST_BYTES));
    }
}
