//! Saving a lossless stream that comes in pieces (DASH) as one FLAC file.
//!
//! A source whose lossless is only a playlist of pieces (Stash's Tidal) used to be saved as its plain file, which is
//! AAC: the file kept was not the quality played. Here the playlist is read, every piece is fetched in order (each
//! held to the add-on's reach, as any stream is), and the FLAC frames inside the pieces are written out behind
//! FLAC's own header ([`stash_core::fmp4_flac`]). Nothing is decoded: the file holds the frames the source sent.

use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::time::{Duration, Instant};

use stash_core::downloads::{self, MAX_FILE, Trouble};
use stash_core::fmp4_flac::{Header, Piece};
use stash_core::reach::Reach;
use url::Url;

/// The largest playlist read.
const MAX_PLAYLIST: u64 = 2 << 20;
/// The largest piece read (a few seconds of hi-res sound is well under it).
const MAX_PIECE: u64 = 64 << 20;
/// The most pieces a song may have (four seconds each: over eleven hours).
const MOST_PIECES: usize = 10_000;
/// How many times a piece that did not come is asked for again before the song is given up on for now.
const PIECE_TRIES: u32 = 3;

/// One request's body, whole, held to `most` bytes. A server too busy or asked too often is everyone's trouble.
fn whole(url: &str, reach: Reach, most: u64, what: &str) -> Result<(Vec<u8>, String), Trouble> {
    let up = downloads::open_stream(url, reach, None)?;
    match up.status {
        200..=299 => {}
        429 => return Err(Trouble::Held(format!("{what}'s server answered 429"), None)),
        502..=504 => return Err(Trouble::Busy(format!("{what}'s server answered {}", up.status), None)),
        status => return Err(Trouble::Failed(format!("{what}'s server answered {status}"))),
    }
    let mut bytes = Vec::with_capacity(up.length.unwrap_or(0).min(most) as usize);
    up.body
        .take(most + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| Trouble::Busy(format!("{what} stopped coming in: {e}"), None))?;
    if bytes.len() as u64 > most {
        return Err(Trouble::Failed(format!("{what} is larger than it can be")));
    }
    Ok((bytes, up.url))
}

/// Fetches the DASH stream at `url` into `part` as a FLAC file, saying how far it got (`progress(bytes, of)`; the
/// whole size is not known ahead) and stopping when `cancelled` says so. Answers the file's first bytes and its size,
/// as [`downloads::fetch`] does. A stream that is not FLAC in pieces this can list is the song's own failure, in
/// words: the caller then asks for the plain file.
pub(crate) fn fetch(
    url: &str,
    reach: Reach,
    part: &Path,
    cancelled: &dyn Fn() -> bool,
    progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<(Vec<u8>, u64), Trouble> {
    let (playlist, landed) = whole(url, reach, MAX_PLAYLIST, "the playlist")?;
    let text = String::from_utf8_lossy(&playlist);
    if crate::pieces::kind_of(&text) != Some(crate::pieces::Kind::Dash) {
        return Err(Trouble::Failed("the add-on's lossless link is not a playlist of pieces".into()));
    }
    let at = Url::parse(&landed).map_err(|e| Trouble::Failed(format!("the playlist's address: {e}")))?;
    let pieces = crate::pieces::first_pieces(&text, &at, MOST_PIECES + 1);
    // The first is the description; a playlist that does not say where it ends (or names no pieces) is not saved.
    if pieces.len() < 2 || pieces.len() > MOST_PIECES {
        return Err(Trouble::Failed("the playlist does not list its pieces".into()));
    }
    let (init, _) = whole(pieces[0].as_str(), reach, MAX_PIECE, "the stream's first piece")?;
    let header = Header::from_init(&init).map_err(|e| Trouble::Failed(e.to_string()))?;

    if let Some(folder) = part.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let mut out = std::io::BufWriter::new(std::fs::File::create(part)?);
    out.write_all(&header.bytes)?;
    let (mut got, mut ticks) = (header.bytes.len() as u64, 0u64);
    let mut told = Instant::now();
    for (n, piece) in pieces[1..].iter().enumerate() {
        if cancelled() {
            return Err(Trouble::Cancelled);
        }
        // A piece that fails once is usually a passing fault: asked again a moment later, a few times.
        let mut tries = 0;
        let bytes = loop {
            match whole(piece.as_str(), reach, MAX_PIECE, "a piece of the stream") {
                Ok((bytes, _)) => break bytes,
                Err(Trouble::Busy(..)) if tries + 1 < PIECE_TRIES && !cancelled() => {
                    tries += 1;
                    std::thread::sleep(Duration::from_millis(400 * u64::from(tries)));
                }
                Err(e) => return Err(e),
            }
        };
        let read = Piece::read(&bytes).map_err(|e| Trouble::Failed(format!("piece {}: {e}", n + 1)))?;
        for frames in &read.frames {
            out.write_all(frames)?;
            got += frames.len() as u64;
        }
        ticks += read.ticks;
        if got > MAX_FILE {
            return Err(Trouble::Failed("the file is larger than a song can be".into()));
        }
        if told.elapsed() >= Duration::from_millis(250) {
            // The size is guessed from the pieces so far, so the list shows a bar that moves.
            let guess = got / (n as u64 + 1) * (pieces.len() as u64 - 1);
            progress(got, Some(guess.max(got)));
            told = Instant::now();
        }
    }
    // The length, now that every piece has passed: written into the header the file began with.
    let finished = header.with_samples(ticks);
    let mut file = out.into_inner().map_err(|e| Trouble::from(e.into_error()))?;
    file.seek(SeekFrom::Start(0))?;
    file.write_all(&finished)?;
    file.flush()?;
    progress(got, Some(got));
    Ok((finished[..finished.len().min(64)].to_vec(), got))
}
