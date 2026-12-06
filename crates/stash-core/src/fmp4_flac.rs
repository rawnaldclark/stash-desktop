//! FLAC out of a fragmented MP4: a lossless stream that comes in pieces (DASH), written as one `.flac` file.
//!
//! A source that streams lossless in pieces (Tidal) sends an `init` piece (the `moov` box, which describes the
//! track) and then media pieces (a `moof` box that lists the samples, and an `mdat` box that holds them). For FLAC
//! in MP4 each sample is one whole FLAC frame, and the track's description carries FLAC's own metadata blocks
//! (`dfLa`, STREAMINFO first). So the FLAC file is those blocks behind the `fLaC` mark, and then every `mdat`'s
//! bytes in order. Nothing is decoded or changed: the file holds the very frames the source sent.
//!
//! STREAMINFO in a stream usually says "length unknown" (0 samples). The pieces say how long each sample is, so
//! the length is counted while they pass and written into STREAMINFO at the end ([`Header::with_samples`]).

/// Why a piece is not what this module reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotFlac(pub String);

impl std::fmt::Display for NotFlac {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

fn no(why: &str) -> NotFlac {
    NotFlac(why.to_string())
}

/// The boxes directly inside `data`: (type, payload). A box that runs past the end stops the walk.
fn boxes<'a>(data: &'a [u8]) -> impl Iterator<Item = ([u8; 4], &'a [u8])> + 'a {
    let mut at = 0usize;
    std::iter::from_fn(move || {
        let head = data.get(at..at + 8)?;
        let mut size = u32::from_be_bytes(head[..4].try_into().ok()?) as u64;
        let kind: [u8; 4] = head[4..8].try_into().ok()?;
        let mut start = at + 8;
        if size == 1 {
            size = u64::from_be_bytes(data.get(at + 8..at + 16)?.try_into().ok()?);
            start = at + 16;
        } else if size == 0 {
            size = (data.len() - at) as u64;
        }
        let end = at.checked_add(usize::try_from(size).ok()?)?;
        if end < start || end > data.len() {
            return None;
        }
        at = end;
        Some((kind, &data[start..end]))
    })
}

fn child<'a>(data: &'a [u8], kind: &[u8; 4]) -> Option<&'a [u8]> {
    boxes(data).find(|(k, _)| k == kind).map(|(_, payload)| payload)
}

/// The start of a FLAC file, made from a stream's `init` piece.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    /// `fLaC` and the metadata blocks, STREAMINFO first.
    pub bytes: Vec<u8>,
    pub sample_rate: u32,
    /// The track's clock: how many ticks of a sample's duration make a second.
    pub timescale: u32,
}

impl Header {
    /// Reads the `init` piece (`ftyp` + `moov`) of a FLAC-in-MP4 stream.
    pub fn from_init(init: &[u8]) -> Result<Self, NotFlac> {
        let moov = child(init, b"moov").ok_or_else(|| no("the first piece does not describe a track"))?;
        let mdia = child(moov, b"trak")
            .and_then(|trak| child(trak, b"mdia"))
            .ok_or_else(|| no("the first piece has no track"))?;
        // mdhd: version (1) + flags (3), then created/modified (4 each, or 8 each in version 1), then the timescale.
        let mdhd = child(mdia, b"mdhd").ok_or_else(|| no("the track has no clock"))?;
        let skip = if mdhd.first() == Some(&1) { 4 + 16 } else { 4 + 8 };
        let timescale = mdhd
            .get(skip..skip + 4)
            .map(|b| u32::from_be_bytes(b.try_into().unwrap()))
            .filter(|t| *t > 0)
            .ok_or_else(|| no("the track's clock cannot be read"))?;
        let stsd = child(mdia, b"minf")
            .and_then(|minf| child(minf, b"stbl"))
            .and_then(|stbl| child(stbl, b"stsd"))
            .ok_or_else(|| no("the track does not say what it holds"))?;
        // stsd: version/flags (4), entry count (4), then the entries. A sound entry is 28 bytes before its own boxes.
        let entry = stsd
            .get(8..)
            .and_then(|entries| child(entries, b"fLaC"))
            .ok_or_else(|| no("the stream is not FLAC"))?;
        let dfla = entry
            .get(28..)
            .and_then(|inner| child(inner, b"dfLa"))
            .ok_or_else(|| no("the FLAC stream does not carry its description"))?;
        // dfLa: version/flags (4), then FLAC's metadata blocks as a .flac file has them.
        let blocks = dfla.get(4..).ok_or_else(|| no("the FLAC description is empty"))?;
        // STREAMINFO must be first: type 0, 34 bytes.
        if blocks.len() < 4 + 34 || blocks[0] & 0x7F != 0 || blocks[1..4] != [0, 0, 34] {
            return Err(no("the FLAC description does not start with its stream's facts"));
        }
        // Keep the blocks that are whole, and mark the last of them as the last (a .flac needs exactly one such mark).
        let mut bytes = b"fLaC".to_vec();
        let (mut at, mut last_at) = (0usize, 0usize);
        while let Some(head) = blocks.get(at..at + 4) {
            let len = u32::from_be_bytes([0, head[1], head[2], head[3]]) as usize;
            let Some(block) = blocks.get(at..at + 4 + len) else { break };
            last_at = bytes.len();
            bytes.extend_from_slice(block);
            bytes[last_at] &= 0x7F;
            at += 4 + len;
            if head[0] & 0x80 != 0 {
                break;
            }
        }
        bytes[last_at] |= 0x80;
        let info = &bytes[8..8 + 34];
        let sample_rate = (u32::from(info[10]) << 12) | (u32::from(info[11]) << 4) | (u32::from(info[12]) >> 4);
        if sample_rate == 0 {
            return Err(no("the FLAC stream does not say its sample rate"));
        }
        Ok(Self { bytes, sample_rate, timescale })
    }

    /// The header with the stream's length written into STREAMINFO: `ticks` of the track's clock (the sum of
    /// [`Piece::ticks`]). A stream that already says its length keeps it.
    pub fn with_samples(&self, ticks: u64) -> Vec<u8> {
        let mut bytes = self.bytes.clone();
        let info = &mut bytes[8..8 + 34];
        let said = (u64::from(info[13] & 0x0F) << 32) | u64::from(u32::from_be_bytes([info[14], info[15], info[16], info[17]]));
        let samples = (u128::from(ticks) * u128::from(self.sample_rate) / u128::from(self.timescale)) as u64;
        // 36 bits hold it; a length that does not fit is left unknown.
        if said == 0 && samples > 0 && samples < (1 << 36) {
            info[13] = (info[13] & 0xF0) | ((samples >> 32) as u8 & 0x0F);
            info[14..18].copy_from_slice(&(samples as u32).to_be_bytes());
        }
        bytes
    }
}

/// One media piece: its FLAC frames, and how long they play.
#[derive(Debug, PartialEq, Eq)]
pub struct Piece<'a> {
    /// The `mdat` payloads, in order: whole FLAC frames.
    pub frames: Vec<&'a [u8]>,
    /// The samples' durations added up, in the track's clock.
    pub ticks: u64,
}

impl<'a> Piece<'a> {
    /// Reads a media piece (`moof` + `mdat`, once or several times).
    pub fn read(piece: &'a [u8]) -> Result<Self, NotFlac> {
        let (mut frames, mut ticks) = (Vec::new(), 0u64);
        for (kind, payload) in boxes(piece) {
            match &kind {
                b"mdat" => frames.push(payload),
                b"moof" => {
                    for (k, traf) in boxes(payload) {
                        if &k == b"traf" {
                            ticks += traf_ticks(traf);
                        }
                    }
                }
                _ => {}
            }
        }
        if frames.is_empty() {
            return Err(no("a piece of the stream holds no sound"));
        }
        Ok(Self { frames, ticks })
    }
}

/// The durations of a track fragment's samples, added up: each sample's own (`trun`), else the fragment's default.
fn traf_ticks(traf: &[u8]) -> u64 {
    let be32 = |b: &[u8], at: usize| b.get(at..at + 4).map(|x| u32::from_be_bytes(x.try_into().unwrap()));
    let mut default = 0u64;
    if let Some(tfhd) = child(traf, b"tfhd") {
        let flags = be32(tfhd, 0).unwrap_or(0) & 0x00FF_FFFF;
        // After version/flags and the track id: base data offset (8), sample description index (4), then the default
        // sample duration, each there only when its flag is set.
        let mut at = 8;
        if flags & 0x1 != 0 {
            at += 8;
        }
        if flags & 0x2 != 0 {
            at += 4;
        }
        if flags & 0x8 != 0 {
            default = u64::from(be32(tfhd, at).unwrap_or(0));
        }
    }
    let mut ticks = 0u64;
    for (kind, trun) in boxes(traf) {
        if &kind != b"trun" {
            continue;
        }
        let flags = be32(trun, 0).unwrap_or(0) & 0x00FF_FFFF;
        let count = u64::from(be32(trun, 4).unwrap_or(0));
        if flags & 0x100 == 0 {
            ticks += count * default;
            continue;
        }
        // Each sample's fields, in this order, each there only when its flag is set: duration, size, flags, offset.
        let mut at = 8 + if flags & 0x1 != 0 { 4 } else { 0 } + if flags & 0x4 != 0 { 4 } else { 0 };
        let step = [0x100u32, 0x200, 0x400, 0x800].iter().filter(|f| flags & **f != 0).count() * 4;
        for _ in 0..count {
            match be32(trun, at) {
                Some(d) => ticks += u64::from(d),
                None => break,
            }
            at += step;
        }
    }
    ticks
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bx(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut out = ((payload.len() + 8) as u32).to_be_bytes().to_vec();
        out.extend_from_slice(kind);
        out.extend_from_slice(payload);
        out
    }

    /// STREAMINFO for 44.1 kHz, 2 channels, 16 bits, with `samples` as its length.
    fn streaminfo(samples: u64) -> Vec<u8> {
        let mut info = vec![0x10, 0x00, 0x10, 0x00, 0, 0, 0, 0, 0, 0];
        let packed: u64 = (44_100u64 << 44) | (1 << 41) | (15 << 36) | samples;
        info.extend_from_slice(&packed.to_be_bytes());
        info.extend_from_slice(&[0u8; 16]);
        assert_eq!(info.len(), 34);
        info
    }

    fn init(samples: u64, extra_block: bool) -> Vec<u8> {
        let mut blocks = vec![if extra_block { 0x00 } else { 0x80 }, 0, 0, 34];
        blocks.extend_from_slice(&streaminfo(samples));
        if extra_block {
            // A VORBIS_COMMENT block (type 4), marked last.
            blocks.extend_from_slice(&[0x84, 0, 0, 4, 1, 2, 3, 4]);
        }
        let dfla = bx(b"dfLa", &[&[0u8; 4][..], &blocks].concat());
        let entry = bx(b"fLaC", &[&[0u8; 28][..], &dfla].concat());
        let stsd = bx(b"stsd", &[&[0u8, 0, 0, 0, 0, 0, 0, 1][..], &entry].concat());
        let mdhd = bx(b"mdhd", &[&[0u8; 12][..], &44_100u32.to_be_bytes(), &[0u8; 8]].concat());
        let mdia = bx(b"mdia", &[mdhd, bx(b"minf", &bx(b"stbl", &stsd))].concat());
        [bx(b"ftyp", b"isom"), bx(b"moov", &bx(b"trak", &mdia))].concat()
    }

    fn piece(frames: &[u8], durations: &[u32]) -> Vec<u8> {
        // tfhd with no optional fields; trun with a duration and a size for each sample.
        let tfhd = bx(b"tfhd", &[0, 0, 0, 0, 0, 0, 0, 1]);
        let mut trun = vec![0, 0, 0x03, 0x00];
        trun.extend_from_slice(&(durations.len() as u32).to_be_bytes());
        for d in durations {
            trun.extend_from_slice(&d.to_be_bytes());
            trun.extend_from_slice(&9u32.to_be_bytes());
        }
        let moof = bx(b"moof", &bx(b"traf", &[tfhd, bx(b"trun", &trun)].concat()));
        [moof, bx(b"mdat", frames)].concat()
    }

    #[test]
    fn the_init_piece_becomes_the_start_of_a_flac_file() {
        let header = Header::from_init(&init(0, false)).unwrap();
        assert_eq!(&header.bytes[..4], b"fLaC");
        assert_eq!(header.bytes.len(), 4 + 4 + 34);
        assert_eq!(header.bytes[4], 0x80); // STREAMINFO, and the last block
        assert_eq!((header.sample_rate, header.timescale), (44_100, 44_100));
    }

    #[test]
    fn other_blocks_are_kept_and_only_the_last_is_marked_last() {
        let header = Header::from_init(&init(0, true)).unwrap();
        assert_eq!(header.bytes.len(), 4 + 4 + 34 + 4 + 4);
        assert_eq!(header.bytes[4], 0x00);
        assert_eq!(header.bytes[4 + 4 + 34], 0x84);
    }

    #[test]
    fn a_piece_gives_its_frames_and_its_length() {
        let bytes = piece(b"FRAMEDATA", &[4096, 4096, 1000]);
        let piece = Piece::read(&bytes).unwrap();
        assert_eq!(piece.frames, vec![&b"FRAMEDATA"[..]]);
        assert_eq!(piece.ticks, 9192);
    }

    #[test]
    fn a_default_duration_counts_for_every_sample() {
        // tfhd with a default sample duration (flag 0x8) of 4096; trun with 3 samples and no durations of their own.
        let tfhd = bx(b"tfhd", &[0, 0, 0, 0x08, 0, 0, 0, 1, 0, 0, 0x10, 0]);
        let trun = bx(b"trun", &[0, 0, 0, 0, 0, 0, 0, 3]);
        let bytes = [bx(b"moof", &bx(b"traf", &[tfhd, trun].concat())), bx(b"mdat", b"x")].concat();
        assert_eq!(Piece::read(&bytes).unwrap().ticks, 3 * 4096);
    }

    #[test]
    fn the_length_is_written_only_when_the_stream_did_not_say_it() {
        let unknown = Header::from_init(&init(0, false)).unwrap();
        let bytes = unknown.with_samples(10_000_000);
        let info = &bytes[8..42];
        let samples = (u64::from(info[13] & 0x0F) << 32) | u64::from(u32::from_be_bytes([info[14], info[15], info[16], info[17]]));
        assert_eq!(samples, 10_000_000);
        // The sample rate, channels and bit depth beside it are untouched.
        assert_eq!(&bytes[8..8 + 13], &unknown.bytes[8..8 + 13]);
        assert_eq!(bytes[21] & 0xF0, unknown.bytes[21] & 0xF0);

        let known = Header::from_init(&init(777, false)).unwrap();
        assert_eq!(known.with_samples(10_000_000), known.bytes);
    }

    #[test]
    fn what_is_not_a_flac_stream_is_refused_in_words() {
        assert!(Header::from_init(b"not an mp4 at all").is_err());
        assert!(Header::from_init(&bx(b"moov", &bx(b"trak", b""))).is_err());
        assert!(Piece::read(&bx(b"moof", b"")).is_err());
    }
}
