//! What an audio file is (spec §2.15; Lokal reads it with Symphonia, Stash with lofty, already in its core).
//!
//! lofty reads the stream's properties; containers it does not read (Matroska and WebM, FLAC in Ogg), or files it
//! cannot parse, are named from their first bytes, with the length unknown (0). An MP4 in fragments (a song a service
//! sends in pieces, or makes as it sends it) has no length in its header, and lofty says nothing of ALAC in one: both
//! are read here.

use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;

use lofty::config::ParseOptions;
use lofty::file::{AudioFile, FileType};
use lofty::iff::wav::{WavFile, WavFormat};
use lofty::mp4::{Mp4Codec, Mp4File};
use lofty::probe::Probe;
use serde_json::{Value, json};

/// How much of the file's start is read to name it.
const HEAD: usize = 64 * 1024;

/// `{success: true, codec, audio_codec, bit_depth, bitDepth, sample_rate, sampleRate, channels, duration (s),
/// duration_ms, bitrate (bytes*8/duration), format}`; codec one of flac, alac, aac, mp3, opus, vorbis, wavpack,
/// pcm_s16le, pcm_s24le, pcm_s32le, pcm_f32le, unknown; format as Symphonia names it (flac, isomp4, ogg, wave, adts,
/// mkv, webm, wv, mp3). Fails `Unreadable audio: …`, or `The addon produced no audio stream`.
pub fn probe(path: &Path) -> Result<Value, String> {
    let unreadable = |e: std::io::Error| format!("Unreadable audio: {e}");
    let size = std::fs::metadata(path).map_err(unreadable)?.len();
    let head = read_head(path).map_err(unreadable)?;
    let sniffed = sniff(&head);
    if let Some(found) = sniffed.as_ref().filter(|found| found.beyond_lofty) {
        return Ok(summary(found.codec, found.format, &Stream::default(), size));
    }
    match read_with_lofty(path) {
        Ok((mut codec, format, mut stream)) => {
            if format == "isomp4" {
                if codec == "unknown"
                    && let Some(playable) = crate::live::playable(&head)
                {
                    codec = playable.codec();
                    let (rate, depth) = playable.sound();
                    stream.sample_rate = rate.unwrap_or(stream.sample_rate);
                    stream.bit_depth = depth.map_or(stream.bit_depth, |bits| bits as u8);
                }
                if stream.duration <= 0.0 {
                    stream.duration = length_of_fragments(path).unwrap_or(0.0);
                }
            }
            if codec == "unknown" && stream.is_empty() {
                return Err("The addon produced no audio stream".into());
            }
            Ok(summary(codec, format, &stream, size))
        }
        Err(why) => match sniffed {
            Some(found) => Ok(summary(found.codec, found.format, &Stream::default(), size)),
            None => Err(format!("Unreadable audio: {why}")),
        },
    }
}

/// The largest `moov` or `moof` looked into: a real one is a few kilobytes, a long song's `moov` a few hundred.
const BOX_MOST: u64 = 16 * 1024 * 1024;

/// The big-endian 32-bit number at `at`.
fn word(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

/// The bodies of `data`'s boxes named `name`, in order; a broken box ends the list.
fn boxes<'a>(data: &'a [u8], name: &'static [u8; 4]) -> impl Iterator<Item = &'a [u8]> {
    let mut at = 0usize;
    std::iter::from_fn(move || {
        loop {
            let length = word(data, at)? as usize;
            if length < 8 || length > data.len() - at {
                return None;
            }
            let (kind, body) = (&data[at + 4..at + 8], &data[at + 8..at + length]);
            at += length;
            if kind == name {
                return Some(body);
            }
        }
    })
}

/// How long an MP4 in fragments is, in seconds: the lengths of all the samples its fragments (`moof`) list, added up.
/// `None` for one that is not in fragments, has more than one track, or cannot be followed to its end: a length that
/// may be wrong is not said.
fn length_of_fragments(path: &Path) -> Option<f64> {
    let mut file = File::open(path).ok()?;
    let size = file.metadata().ok()?.len();
    // The track's clock (`mdhd`), and a sample's length where no fragment says it (`trex`).
    let mut clock = None;
    let mut usual = 0u32;
    let (mut ticks, mut fragments) = (0u64, 0usize);
    let mut at = 0u64;
    while at < size {
        file.seek(SeekFrom::Start(at)).ok()?;
        let mut head = [0u8; 16];
        file.read_exact(&mut head[..8]).ok()?;
        let mut start = at + 8;
        let mut length = u64::from(word(&head, 0)?);
        if length == 1 {
            file.read_exact(&mut head[8..]).ok()?;
            length = u64::from_be_bytes(head[8..].try_into().ok()?);
            start += 8;
        } else if length == 0 {
            // To the end of the file.
            length = size - at;
        }
        let end = at.checked_add(length)?;
        if end < start || end > size {
            return None;
        }
        let kind: [u8; 4] = head[4..8].try_into().ok()?;
        if &kind == b"moov" || &kind == b"moof" {
            if end - start > BOX_MOST {
                return None;
            }
            let mut body = vec![0u8; (end - start) as usize];
            file.read_exact(&mut body).ok()?;
            if &kind == b"moov" {
                let mut tracks = boxes(&body, b"trak");
                let track = tracks.next()?;
                if tracks.next().is_some() {
                    return None;
                }
                let mdhd = boxes(boxes(track, b"mdia").next()?, b"mdhd").next()?;
                // Version 1 has 64-bit dates before the clock.
                clock = word(mdhd, if *mdhd.first()? == 1 { 20 } else { 12 });
                usual = boxes(&body, b"mvex")
                    .next()
                    .and_then(|mvex| boxes(mvex, b"trex").next())
                    .and_then(|trex| word(trex, 12))
                    .unwrap_or(0);
            } else {
                fragments += 1;
                for traf in boxes(&body, b"traf") {
                    ticks += ticks_of(traf, usual)?;
                }
            }
        }
        at = end;
    }
    let clock = clock.filter(|clock| *clock > 0)?;
    (fragments > 0 && ticks > 0).then(|| ticks as f64 / f64::from(clock))
}

/// The lengths of the samples one `traf` lists, added up.
fn ticks_of(traf: &[u8], usual: u32) -> Option<u64> {
    let tfhd = boxes(traf, b"tfhd").next()?;
    let flags = word(tfhd, 0)? & 0x00ff_ffff;
    // After the track's number: an offset (8 bytes) and a description (4), when their flags are set, then the length.
    let mut at = 8;
    if flags & 0x1 != 0 {
        at += 8;
    }
    if flags & 0x2 != 0 {
        at += 4;
    }
    let usual = if flags & 0x8 != 0 { word(tfhd, at)? } else { usual };
    let mut ticks = 0u64;
    for trun in boxes(traf, b"trun") {
        let flags = word(trun, 0)? & 0x00ff_ffff;
        let count = word(trun, 4)? as usize;
        if flags & 0x100 == 0 {
            ticks += count as u64 * u64::from(usual);
            continue;
        }
        let mut at = 8;
        for flag in [0x1, 0x4] {
            if flags & flag != 0 {
                at += 4;
            }
        }
        // Each sample's entry: its length first, then its size, flags and offset when theirs are set.
        let step = 4 * [0x100, 0x200, 0x400, 0x800].iter().filter(|flag| flags & **flag != 0).count();
        for sample in 0..count {
            ticks += u64::from(word(trun, at + sample * step)?);
        }
    }
    Some(ticks)
}

/// The extension a probed `format` is kept under (flac, mp3, m4a, ogg, wav, aac, webm, wv), when known.
pub fn extension_of(format: &str) -> Option<&'static str> {
    match format {
        "flac" => Some("flac"),
        "mp3" => Some("mp3"),
        "isomp4" => Some("m4a"),
        "ogg" => Some("ogg"),
        "wave" => Some("wav"),
        "adts" => Some("aac"),
        "mkv" | "webm" => Some("webm"),
        "wv" | "wavpack" => Some("wv"),
        _ => None,
    }
}

/// What lofty read of the audio stream (0 when unknown).
#[derive(Debug, Default, Clone, PartialEq)]
struct Stream {
    sample_rate: u32,
    bit_depth: u8,
    channels: u8,
    /// Seconds.
    duration: f64,
}

impl Stream {
    fn is_empty(&self) -> bool {
        self.sample_rate == 0 && self.channels == 0 && self.duration <= 0.0
    }
}

fn summary(codec: &str, format: &str, stream: &Stream, size: u64) -> Value {
    let duration = stream.duration;
    let bitrate = if duration > 0.0 {
        (size as f64 * 8.0 / duration) as u64
    } else {
        0
    };
    json!({
        "success": true,
        "codec": codec,
        "audio_codec": codec,
        "bit_depth": stream.bit_depth,
        "bitDepth": stream.bit_depth,
        "sample_rate": stream.sample_rate,
        "sampleRate": stream.sample_rate,
        "channels": stream.channels,
        "duration": duration,
        "duration_ms": (duration * 1000.0).round() as u64,
        "bitrate": bitrate,
        "format": format,
    })
}

fn read_head(path: &Path) -> std::io::Result<Vec<u8>> {
    let mut head = Vec::with_capacity(HEAD);
    File::open(path)?.take(HEAD as u64).read_to_end(&mut head)?;
    Ok(head)
}

/// The codec and container lofty finds by the file's content (never its name: add-ons write any audio to
/// `audio.flac`), and the stream's properties.
fn read_with_lofty(path: &Path) -> Result<(&'static str, &'static str, Stream), String> {
    let options = ParseOptions::new().read_tags(false).read_cover_art(false);
    let file = File::open(path).map_err(|e| e.to_string())?;
    let probe = Probe::new(BufReader::new(file))
        .options(options)
        .guess_file_type()
        .map_err(|e| e.to_string())?;
    let Some(kind) = probe.file_type() else {
        return Err("unknown format".into());
    };
    match kind {
        FileType::Mp4 => {
            let mut reader = probe.into_inner();
            let mp4 = Mp4File::read_from(&mut reader, options).map_err(|e| e.to_string())?;
            let found = mp4.properties();
            let codec = match found.codec() {
                Some(Mp4Codec::AAC) => "aac",
                Some(Mp4Codec::ALAC) => "alac",
                Some(Mp4Codec::MP3) => "mp3",
                Some(Mp4Codec::FLAC) => "flac",
                _ => "unknown",
            };
            let stream = Stream {
                sample_rate: found.sample_rate().unwrap_or(0),
                bit_depth: found.bit_depth().unwrap_or(0),
                channels: found.channels().unwrap_or(0),
                duration: found.duration().as_secs_f64(),
            };
            Ok((codec, "isomp4", stream))
        }
        FileType::Wav => {
            let mut reader = probe.into_inner();
            let wav = WavFile::read_from(&mut reader, options).map_err(|e| e.to_string())?;
            let found = wav.properties();
            let codec = match (found.format(), found.bit_depth()) {
                (WavFormat::PCM, 16) => "pcm_s16le",
                (WavFormat::PCM, 24) => "pcm_s24le",
                (WavFormat::PCM, 32) => "pcm_s32le",
                (WavFormat::IEEE_FLOAT, 32) => "pcm_f32le",
                _ => "unknown",
            };
            let stream = Stream {
                sample_rate: found.sample_rate(),
                bit_depth: found.bit_depth(),
                channels: found.channels(),
                duration: found.duration().as_secs_f64(),
            };
            Ok((codec, "wave", stream))
        }
        other => {
            let (codec, format) = names_of(other);
            let tagged = probe.read().map_err(|e| e.to_string())?;
            let found = tagged.properties();
            let stream = Stream {
                sample_rate: found.sample_rate().unwrap_or(0),
                bit_depth: found.bit_depth().unwrap_or(0),
                channels: found.channels().unwrap_or(0),
                duration: found.duration().as_secs_f64(),
            };
            Ok((codec, format, stream))
        }
    }
}

/// lofty's file type as Symphonia's codec and container names.
fn names_of(kind: FileType) -> (&'static str, &'static str) {
    match kind {
        FileType::Aac => ("aac", "adts"),
        FileType::Flac => ("flac", "flac"),
        FileType::Mpeg => ("mp3", "mp3"),
        FileType::Mp4 => ("unknown", "isomp4"),
        FileType::Opus => ("opus", "ogg"),
        FileType::Vorbis => ("vorbis", "ogg"),
        FileType::Speex => ("unknown", "ogg"),
        FileType::Wav => ("unknown", "wave"),
        FileType::WavPack => ("wavpack", "wv"),
        FileType::Aiff => ("unknown", "aiff"),
        FileType::Ape => ("unknown", "ape"),
        FileType::Mpc => ("unknown", "mpc"),
        FileType::Custom(name) => ("unknown", name),
        _ => ("unknown", "unknown"),
    }
}

/// A file named by its first bytes.
#[derive(Debug, Clone, PartialEq)]
struct Sniffed {
    codec: &'static str,
    format: &'static str,
    /// lofty cannot read it at all (so its guess, which may take a stray frame sync for MP3, is not asked).
    beyond_lofty: bool,
}

fn sniffed(codec: &'static str, format: &'static str) -> Option<Sniffed> {
    Some(Sniffed {
        codec,
        format,
        beyond_lofty: false,
    })
}

/// Names the file from its magic bytes: `fLaC`, `OggS` (+ `OpusHead` / `\x01vorbis` / `\x7FFLAC`), `ftyp`, EBML
/// (`1A 45 DF A3`), `ID3` or an MPEG frame sync, `RIFF`…`WAVE`, `wvpk`, an ADTS sync.
fn sniff(head: &[u8]) -> Option<Sniffed> {
    if head.starts_with(b"fLaC") {
        return sniffed("flac", "flac");
    }
    if head.starts_with(b"OggS") {
        return sniff_ogg(head);
    }
    if head.len() >= 8 && &head[4..8] == b"ftyp" {
        return sniffed(codec_named(head, &MP4_CODECS), "isomp4");
    }
    if head.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
        let format = if contains(head, b"webm") {
            "webm"
        } else {
            "mkv"
        };
        return Some(Sniffed {
            codec: codec_named(head, &MATROSKA_CODECS),
            format,
            beyond_lofty: true,
        });
    }
    if head.len() >= 12 && head.starts_with(b"RIFF") && &head[8..12] == b"WAVE" {
        return sniffed(wave_codec(head), "wave");
    }
    if head.starts_with(b"wvpk") {
        return sniffed("wavpack", "wv");
    }
    if head.starts_with(b"ID3") {
        return sniff_after_id3(head);
    }
    frame_sync(head)
}

fn sniff_ogg(head: &[u8]) -> Option<Sniffed> {
    // The first page's first packet follows its 27-byte header and segment table.
    let packet = head
        .get(26)
        .and_then(|&segments| head.get(27 + segments as usize..))
        .unwrap_or(&[]);
    if packet.starts_with(b"OpusHead") {
        return sniffed("opus", "ogg");
    }
    if packet.starts_with(b"\x01vorbis") {
        return sniffed("vorbis", "ogg");
    }
    if packet.starts_with(b"\x7FFLAC") {
        return Some(Sniffed {
            codec: "flac",
            format: "ogg",
            beyond_lofty: true,
        });
    }
    sniffed("unknown", "ogg")
}

/// What follows an ID3v2 tag: FLAC, or MPEG / ADTS frames (MP3 when unclear).
fn sniff_after_id3(head: &[u8]) -> Option<Sniffed> {
    if head.len() < 10 {
        return sniffed("mp3", "mp3");
    }
    let size = head[6..10]
        .iter()
        .fold(0usize, |size, &b| (size << 7) | usize::from(b & 0x7f));
    let footer = if head[5] & 0x10 != 0 { 10 } else { 0 };
    let rest = head.get(10 + size + footer..).unwrap_or(&[]);
    if rest.starts_with(b"fLaC") {
        return sniffed("flac", "flac");
    }
    frame_sync(rest).or_else(|| sniffed("mp3", "mp3"))
}

/// An ADTS (`FFF`, layer 0) or MPEG audio (11 sync bits, a layer) frame at the start.
fn frame_sync(head: &[u8]) -> Option<Sniffed> {
    match head {
        [0xFF, second, ..] if second & 0xF6 == 0xF0 => sniffed("aac", "adts"),
        [0xFF, second, ..] if second & 0xE0 == 0xE0 && second & 0x06 != 0 => sniffed("mp3", "mp3"),
        _ => None,
    }
}

/// The PCM kind a WAVE `fmt ` chunk names.
fn wave_codec(head: &[u8]) -> &'static str {
    let Some(at) = find(head, b"fmt ") else {
        return "unknown";
    };
    let u16_at = |i: usize| head.get(i..i + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    let mut tag = u16_at(at + 8);
    let bits = u16_at(at + 22);
    if tag == Some(0xFFFE) {
        // WAVE_FORMAT_EXTENSIBLE: the sub-format GUID starts with the real tag.
        tag = u16_at(at + 32);
    }
    match (tag, bits) {
        (Some(1), Some(16)) => "pcm_s16le",
        (Some(1), Some(24)) => "pcm_s24le",
        (Some(1), Some(32)) => "pcm_s32le",
        (Some(3), Some(32)) => "pcm_f32le",
        _ => "unknown",
    }
}

/// MP4 sample entries, in the order they are looked for.
const MP4_CODECS: [(&[u8], &str); 5] = [
    (b"alac", "alac"),
    (b"mp4a", "aac"),
    (b"fLaC", "flac"),
    (b"Opus", "opus"),
    (b".mp3", "mp3"),
];

/// Matroska codec ids.
const MATROSKA_CODECS: [(&[u8], &str); 6] = [
    (b"A_OPUS", "opus"),
    (b"A_VORBIS", "vorbis"),
    (b"A_FLAC", "flac"),
    (b"A_AAC", "aac"),
    (b"A_ALAC", "alac"),
    (b"A_MPEG/L3", "mp3"),
];

/// The codec of the first tag in `table` the head holds.
fn codec_named(head: &[u8], table: &[(&[u8], &'static str)]) -> &'static str {
    table
        .iter()
        .find(|(tag, _)| contains(head, tag))
        .map_or("unknown", |&(_, codec)| codec)
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    find(haystack, needle).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_file(name: &str, bytes: &[u8]) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "stash-probe-{}-{}",
            std::process::id(),
            crate::hex(&crate::random_bytes(4))
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    /// A WAVE file of `seconds` of 16-bit stereo silence at 44.1 kHz.
    fn wave(seconds: u32) -> Vec<u8> {
        let rate = 44_100u32;
        let data_len = rate * 4 * seconds;
        let mut out = Vec::new();
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data_len).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes()); // PCM
        out.extend_from_slice(&2u16.to_le_bytes()); // channels
        out.extend_from_slice(&rate.to_le_bytes());
        out.extend_from_slice(&(rate * 4).to_le_bytes());
        out.extend_from_slice(&4u16.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_len.to_le_bytes());
        out.resize(out.len() + data_len as usize, 0);
        out
    }

    #[test]
    fn reads_a_wave_file_whatever_its_name() {
        let path = temp_file("audio.flac", &wave(1));
        let info = probe(&path).unwrap();
        assert_eq!(info["success"], true);
        assert_eq!(info["codec"], "pcm_s16le");
        assert_eq!(info["audio_codec"], "pcm_s16le");
        assert_eq!(info["format"], "wave");
        assert_eq!(info["sample_rate"], 44_100);
        assert_eq!(info["sampleRate"], 44_100);
        assert_eq!(info["bit_depth"], 16);
        assert_eq!(info["channels"], 2);
        assert_eq!(info["duration_ms"], 1000);
        assert!(info["bitrate"].as_u64().unwrap() > 1_400_000);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn names_what_lofty_cannot_read_from_its_bytes() {
        let mut webm = vec![0x1A, 0x45, 0xDF, 0xA3, 0x9F, 0x42, 0x82, 0x84];
        webm.extend_from_slice(b"webm....A_OPUS....");
        let path = temp_file("audio.flac", &webm);
        let info = probe(&path).unwrap();
        assert_eq!(info["codec"], "opus");
        assert_eq!(info["format"], "webm");
        assert_eq!(info["duration"], 0.0);
        assert_eq!(info["bitrate"], 0);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    fn mp4_box(name: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut data = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        data.extend_from_slice(name);
        data.extend_from_slice(body);
        data
    }

    fn words(numbers: &[u32]) -> Vec<u8> {
        numbers.iter().flat_map(|n| n.to_be_bytes()).collect()
    }

    /// The start of an MP4 in fragments with one ALAC track, 96 kHz and 24 bit, 4,096 samples a packet.
    fn fragmented_start() -> Vec<u8> {
        let mut cookie = words(&[0, 4096]);
        cookie.extend([0, 24, 40, 10, 14, 2, 0, 255]);
        cookie.extend(words(&[0, 0, 96_000]));
        let mut entry = vec![0u8; 16];
        entry.extend([0, 2, 0, 16, 0, 0, 0, 0]);
        entry.extend(words(&[0]));
        entry.extend(mp4_box(b"alac", &cookie));
        let mut stsd = words(&[0, 1]);
        stsd.extend(mp4_box(b"alac", &entry));
        let mut stbl = mp4_box(b"stsd", &stsd);
        for name in [b"stts", b"stsc", b"stco"] {
            stbl.extend(mp4_box(name, &words(&[0, 0])));
        }
        stbl.extend(mp4_box(b"stsz", &words(&[0, 0, 0])));
        let mut handler = words(&[0, 0]);
        handler.extend(b"soun");
        handler.extend([0u8; 13]);
        let mut mdia = mp4_box(b"mdhd", &words(&[0, 0, 0, 96_000, 0, 0]));
        mdia.extend(mp4_box(b"hdlr", &handler));
        mdia.extend(mp4_box(b"minf", &mp4_box(b"stbl", &stbl)));
        let mut trak = mp4_box(b"tkhd", &[0u8; 84]);
        trak.extend(mp4_box(b"mdia", &mdia));
        let mut moov = mp4_box(b"mvhd", &[0u8; 100]);
        moov.extend(mp4_box(b"trak", &trak));
        moov.extend(mp4_box(b"mvex", &mp4_box(b"trex", &words(&[0, 1, 1, 4096, 0, 0]))));
        let mut file = mp4_box(b"ftyp", b"iso5\0\0\x02\0iso5iso6mp41");
        file.extend(mp4_box(b"moov", &moov));
        file
    }

    /// A fragment: its `tfhd` and `trun` bodies, then some sound.
    fn fragment(tfhd: &[u32], trun: &[u32]) -> Vec<u8> {
        let mut traf = mp4_box(b"tfhd", &words(tfhd));
        traf.extend(mp4_box(b"trun", &words(trun)));
        let mut moof = mp4_box(b"mfhd", &words(&[0, 1]));
        moof.extend(mp4_box(b"traf", &traf));
        let mut data = mp4_box(b"moof", &moof);
        data.extend(mp4_box(b"mdat", &[7u8; 100]));
        data
    }

    #[test]
    fn an_mp4_in_fragments_is_named_and_measured() {
        let mut file = fragmented_start();
        // The length every sample has by default: 40 packets of 4,096.
        file.extend(fragment(&[0x2_0000, 1], &[0x201, 40, 0, 1, 1]));
        // This fragment's own: 10 of 2,048, with an offset before it.
        file.extend(fragment(&[0x2_0009, 1, 0, 0, 2048], &[0, 10]));
        // Each sample's own, beside its size.
        file.extend(fragment(&[0x2_0000, 1], &[0x301, 2, 0, 1000, 50, 96, 50]));
        let path = temp_file("audio.m4a", &file);
        let info = probe(&path).unwrap();
        assert_eq!(info["codec"], "alac");
        assert_eq!(info["format"], "isomp4");
        assert_eq!((&info["sample_rate"], &info["bit_depth"]), (&json!(96_000), &json!(24)));
        let ticks: f64 = 40.0 * 4096.0 + 10.0 * 2048.0 + 1096.0;
        assert_eq!(info["duration_ms"], json!((ticks / 96.0).round() as u64));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());

        // One cut short in the middle of a fragment: still ALAC, but no length is made up.
        let path = temp_file("audio.m4a", &file[..file.len() - 50]);
        let info = probe(&path).unwrap();
        assert_eq!((&info["codec"], &info["duration_ms"]), (&json!("alac"), &json!(0)));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn unreadable_files_say_so() {
        let path = temp_file("audio.flac", b"this is not audio at all, only words");
        let error = probe(&path).unwrap_err();
        assert!(error.starts_with("Unreadable audio: "), "{error}");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
        assert!(
            probe(Path::new("no/such/file.flac"))
                .unwrap_err()
                .starts_with("Unreadable audio: ")
        );
    }

    #[test]
    fn sniffs_magic_bytes() {
        let name = |head: &[u8]| sniff(head).map(|s| (s.codec, s.format));
        assert_eq!(name(b"fLaC\0\0\0\x22"), Some(("flac", "flac")));
        let mut ogg = b"OggS".to_vec();
        ogg.resize(26, 0);
        ogg.push(1); // one segment
        ogg.push(19);
        ogg.extend_from_slice(b"OpusHead\x01\x02");
        assert_eq!(name(&ogg), Some(("opus", "ogg")));
        ogg.truncate(28);
        ogg.extend_from_slice(b"\x01vorbis\0\0");
        assert_eq!(name(&ogg), Some(("vorbis", "ogg")));
        assert_eq!(
            name(b"\0\0\0\x20ftypM4A \0\0\0\0stsd....alac"),
            Some(("alac", "isomp4"))
        );
        assert_eq!(name(b"\0\0\0\x20ftypisom....mp4a"), Some(("aac", "isomp4")));
        assert_eq!(
            name(&[0x1A, 0x45, 0xDF, 0xA3, b'm', b'a', b't']),
            Some(("unknown", "mkv"))
        );
        assert_eq!(name(&[0xFF, 0xF1, 0x50, 0x80]), Some(("aac", "adts")));
        assert_eq!(name(&[0xFF, 0xFB, 0x90, 0x64]), Some(("mp3", "mp3")));
        assert_eq!(
            name(b"ID3\x04\0\0\0\0\0\x02\0\0fLaC"),
            Some(("flac", "flac"))
        );
        assert_eq!(
            name(b"ID3\x04\0\0\0\0\0\0\xFF\xFB\x90"),
            Some(("mp3", "mp3"))
        );
        assert_eq!(name(b"wvpk...."), Some(("wavpack", "wv")));
        assert_eq!(name(&wave(0)), Some(("pcm_s16le", "wave")));
        assert_eq!(name(b"plain text"), None);
    }

    #[test]
    fn formats_keep_their_extensions() {
        assert_eq!(extension_of("isomp4"), Some("m4a"));
        assert_eq!(extension_of("wave"), Some("wav"));
        assert_eq!(extension_of("adts"), Some("aac"));
        assert_eq!(extension_of("mkv"), Some("webm"));
        assert_eq!(extension_of("wavpack"), Some("wv"));
        assert_eq!(extension_of("aiff"), None);
    }
}
