//! `stashd retune in.wav out.wav --hz 432 [--cents 0]`: the Tuning engine run offline over a WAV file, the way the
//! phone's chain runs it (`stash-tuning`'s `Tuner`: glide, stage, limiter). It is the reference the player's output is
//! compared with once the stage is in the player, and a way to hear the engine without a player.
//!
//! Reads 8/16/24/32-bit integer and 32-bit float WAV of any channel count and rate; writes 32-bit float WAV. The
//! output lines up with the input and is as long (the stage's delay is cut off and its tail drained), unless
//! `--keep-latency`. At 440 Hz nothing is retuned and the samples are copied as they are.

use std::path::Path;

use anyhow::{Context, Result, bail};

/// A decoded WAV: interleaved samples as `f32` (full scale 1.0).
#[derive(Debug, PartialEq)]
pub struct Wav {
    pub channels: usize,
    pub rate: u32,
    pub samples: Vec<f32>,
}

fn u16_at(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// Reads a WAV file's bytes.
pub fn read_wav(bytes: &[u8]) -> Result<Wav> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        bail!("not a WAV file");
    }
    let mut at = 12;
    let mut format: Option<(u16, usize, u32, u16)> = None; // (tag, channels, rate, bits)
    while at + 8 <= bytes.len() {
        let id = &bytes[at..at + 4];
        let size = u32_at(bytes, at + 4) as usize;
        let body = at + 8;
        let end = (body + size).min(bytes.len());
        if id == b"fmt " && end - body >= 16 {
            let mut tag = u16_at(bytes, body);
            let channels = u16_at(bytes, body + 2) as usize;
            let rate = u32_at(bytes, body + 4);
            let bits = u16_at(bytes, body + 14);
            // WAVE_FORMAT_EXTENSIBLE: the real tag is the first two bytes of the sub-format GUID.
            if tag == 0xFFFE && end - body >= 26 {
                tag = u16_at(bytes, body + 24);
            }
            format = Some((tag, channels, rate, bits));
        } else if id == b"data" {
            let (tag, channels, rate, bits) = format.context("the data comes before the format")?;
            if channels == 0 || rate == 0 {
                bail!("the WAV has no channels or no rate");
            }
            let data = &bytes[body..end];
            let samples: Vec<f32> = match (tag, bits) {
                (1, 8) => data.iter().map(|b| (f32::from(*b) - 128.0) / 128.0).collect(),
                (1, 16) => data
                    .chunks_exact(2)
                    .map(|c| f32::from(i16::from_le_bytes([c[0], c[1]])) / 32768.0)
                    .collect(),
                (1, 24) => data
                    .chunks_exact(3)
                    .map(|c| (i32::from_le_bytes([0, c[0], c[1], c[2]]) >> 8) as f32 / 8_388_608.0)
                    .collect(),
                (1, 32) => data
                    .chunks_exact(4)
                    .map(|c| (f64::from(i32::from_le_bytes([c[0], c[1], c[2], c[3]])) / 2_147_483_648.0) as f32)
                    .collect(),
                (3, 32) => data
                    .chunks_exact(4)
                    .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                    .collect(),
                _ => bail!("WAV format {tag} at {bits} bits is not supported (8/16/24/32-bit integer or 32-bit float)"),
            };
            let whole = samples.len() / channels * channels;
            return Ok(Wav {
                channels,
                rate,
                samples: samples[..whole].to_vec(),
            });
        }
        // Chunks are padded to an even size.
        at = body + size + (size & 1);
    }
    bail!("the WAV has no data")
}

/// A 32-bit float WAV, as bytes.
pub fn write_wav(wav: &Wav) -> Vec<u8> {
    let data = (wav.samples.len() * 4) as u32;
    let mut b = Vec::with_capacity(44 + data as usize);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&3u16.to_le_bytes()); // IEEE float
    b.extend_from_slice(&(wav.channels as u16).to_le_bytes());
    b.extend_from_slice(&wav.rate.to_le_bytes());
    b.extend_from_slice(&(wav.rate * wav.channels as u32 * 4).to_le_bytes());
    b.extend_from_slice(&(wav.channels as u16 * 4).to_le_bytes());
    b.extend_from_slice(&32u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data.to_le_bytes());
    for s in &wav.samples {
        b.extend_from_slice(&s.to_le_bytes());
    }
    b
}

/// The frames one pass of the engine takes at a time: 10 ms, a period the output stage really uses.
fn chunk_frames(rate: u32) -> usize {
    (rate as usize / 100).max(1)
}

/// Retunes `wav` to `hz` with the song's own offset `cents`. Returns the result and the engine's latency in frames
/// (0 when nothing was retuned).
pub fn retuned(wav: &Wav, hz: f64, cents: f64, keep_latency: bool) -> Result<(Wav, usize)> {
    let (samples, latency) = stash_tuning::retune(
        &wav.samples,
        wav.channels,
        wav.rate,
        hz,
        cents,
        chunk_frames(wav.rate),
        keep_latency,
    )
    .with_context(|| format!("the engine does not take {} channels at {} Hz", wav.channels, wav.rate))?;
    Ok((
        Wav {
            channels: wav.channels,
            rate: wav.rate,
            samples,
        },
        latency,
    ))
}

/// The command: reads `input`, writes `output`, says what it did.
pub fn run(input: &Path, output: &Path, hz: f64, cents: f64, keep_latency: bool) -> Result<()> {
    if !hz.is_finite() || !cents.is_finite() {
        bail!("--hz and --cents are numbers");
    }
    let bytes = std::fs::read(input).with_context(|| format!("reading {}", input.display()))?;
    let wav = read_wav(&bytes).with_context(|| input.display().to_string())?;
    let (out, latency) = retuned(&wav, hz, cents, keep_latency)?;
    std::fs::write(output, write_wav(&out)).with_context(|| format!("writing {}", output.display()))?;
    let frames = wav.samples.len() / wav.channels;
    if latency == 0 {
        println!(
            "{} frames, {} channels, {} Hz: A = {hz} Hz is standard, copied as it is",
            frames, wav.channels, wav.rate
        );
    } else {
        println!(
            "{} frames, {} channels, {} Hz: retuned to A = {hz} Hz{}, engine latency {latency} frames ({:.1} ms){}",
            frames,
            wav.channels,
            wav.rate,
            if cents != 0.0 { format!(" for a song at {cents:+} cents") } else { String::new() },
            latency as f64 * 1000.0 / f64::from(wav.rate),
            if keep_latency { ", delay kept" } else { ", delay cut off" }
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_float_wav_round_trips_and_integer_wavs_read_to_full_scale_one() {
        let wav = Wav {
            channels: 2,
            rate: 44_100,
            samples: vec![0.0, 0.5, -0.25, 1.0, 0.125, -1.0],
        };
        assert_eq!(read_wav(&write_wav(&wav)).unwrap(), wav);

        // 16-bit: the same 6 samples as 16-bit PCM.
        let mut bytes = write_wav(&wav);
        bytes.truncate(36);
        bytes[20..22].copy_from_slice(&1u16.to_le_bytes());
        bytes[34..36].copy_from_slice(&16u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&12u32.to_le_bytes());
        for v in [0i16, 16384, -8192, 32767, 4096, -32768] {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        let read = read_wav(&bytes).unwrap();
        assert_eq!(read.samples[..3], [0.0, 0.5, -0.25]);
        assert_eq!(read.samples[5], -1.0);
    }

    #[test]
    fn what_is_not_a_wav_is_refused_in_words() {
        assert!(read_wav(b"nope").unwrap_err().to_string().contains("not a WAV"));
        assert!(read_wav(b"RIFF\0\0\0\0WAVE").unwrap_err().to_string().contains("no data"));
    }
}
