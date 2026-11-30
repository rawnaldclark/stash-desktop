//! `stashd retune`: a WAV in, the same WAV retuned out, the engine of the phone run offline. A 440 Hz tone retuned to
//! A = 432 reads 432.00 Hz. No libmpv, no sound card.

use std::f64::consts::PI;
use std::path::PathBuf;
use std::process::Command;

const RATE: u32 = 44_100;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("stash-retune-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A stereo 16-bit PCM WAV of a sine at `hz`.
fn tone_wav(hz: f64, seconds: usize) -> Vec<u8> {
    let frames = RATE as usize * seconds;
    let data = (frames * 4) as u32;
    let mut b = Vec::new();
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&RATE.to_le_bytes());
    b.extend_from_slice(&(RATE * 4).to_le_bytes());
    b.extend_from_slice(&4u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data.to_le_bytes());
    for f in 0..frames {
        let v = (0.5 * 32767.0 * (2.0 * PI * hz * f as f64 / f64::from(RATE)).sin()) as i16;
        b.extend_from_slice(&v.to_le_bytes());
        b.extend_from_slice(&v.to_le_bytes());
    }
    b
}

/// The left channel of the 32-bit float WAV `stashd retune` writes.
fn left_channel(bytes: &[u8]) -> Vec<f32> {
    assert_eq!(&bytes[0..4], b"RIFF");
    assert_eq!(u16::from_le_bytes([bytes[20], bytes[21]]), 3, "IEEE float");
    assert_eq!(u16::from_le_bytes([bytes[22], bytes[23]]), 2, "stereo");
    assert_eq!(&bytes[36..40], b"data");
    bytes[44..]
        .chunks_exact(8)
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect()
}

/// A sine's frequency from its upward zero crossings, linearly interpolated.
fn sine_hz(x: &[f32], from: usize, to: usize) -> f64 {
    let (mut first, mut last, mut crossings) = (None, 0.0, 0usize);
    for i in from + 1..to {
        let (a, b) = (f64::from(x[i - 1]), f64::from(x[i]));
        if a < 0.0 && b >= 0.0 {
            let at = (i - 1) as f64 + (-a) / (b - a);
            first.get_or_insert(at);
            last = at;
            crossings += 1;
        }
    }
    (crossings - 1) as f64 * f64::from(RATE) / (last - first.unwrap())
}

fn retune(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_stashd"))
        .arg("retune")
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn a_440_hz_tone_retuned_to_432_reads_432_hz() {
    let dir = scratch("tone");
    let (input, output) = (dir.join("a440.wav"), dir.join("a432.wav"));
    std::fs::write(&input, tone_wav(440.0, 4)).unwrap();

    let ran = retune(&[input.to_str().unwrap(), output.to_str().unwrap(), "--hz", "432"]);
    assert!(ran.status.success(), "{}", String::from_utf8_lossy(&ran.stderr));
    let said = String::from_utf8_lossy(&ran.stdout);
    assert!(said.contains("retuned to A = 432"), "{said}");

    let left = left_channel(&std::fs::read(&output).unwrap());
    assert_eq!(left.len(), RATE as usize * 4, "as long as the input, lined up with it");
    let hz = sine_hz(&left, RATE as usize / 2, RATE as usize * 7 / 2);
    assert!((hz - 432.0).abs() < 0.01, "read {hz} Hz");

    // The input as it was, for comparison: the same measure reads 440.
    let original = std::fs::read(&input).unwrap();
    let plain: Vec<f32> = original[44..]
        .chunks_exact(4)
        .map(|c| f32::from(i16::from_le_bytes([c[0], c[1]])))
        .collect();
    assert!((sine_hz(&plain, RATE as usize / 2, RATE as usize * 7 / 2) - 440.0).abs() < 0.01);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn at_440_the_music_is_copied_as_it_is_and_a_song_offset_moves_the_result() {
    let dir = scratch("standard");
    let input = dir.join("a440.wav");
    std::fs::write(&input, tone_wav(440.0, 3)).unwrap();

    let same = dir.join("same.wav");
    let ran = retune(&[input.to_str().unwrap(), same.to_str().unwrap()]);
    assert!(ran.status.success());
    assert!(String::from_utf8_lossy(&ran.stdout).contains("standard, copied"));
    let left = left_channel(&std::fs::read(&same).unwrap());
    let hz = sine_hz(&left, RATE as usize / 2, RATE as usize * 5 / 2);
    assert!((hz - 440.0).abs() < 0.01, "{hz}");

    // A song that sits 10 cents sharp of the grid, retuned to 432: lands on 432 x 2^(-10/1200) less than a standard
    // song's 432... that is, 440 x (432/440) / 2^(10/1200) = 432 / 2^(10/1200) as heard from a recording at 440.
    let off = dir.join("off.wav");
    let ran = retune(&[input.to_str().unwrap(), off.to_str().unwrap(), "--hz", "432", "--cents", "10"]);
    assert!(ran.status.success(), "{}", String::from_utf8_lossy(&ran.stderr));
    let left = left_channel(&std::fs::read(&off).unwrap());
    let hz = sine_hz(&left, RATE as usize / 2, RATE as usize * 5 / 2);
    let want = 440.0 * (432.0 / 440.0) / 2f64.powf(10.0 / 1200.0);
    assert!((hz - want).abs() < 0.01, "read {hz}, wanted {want}");

    // A negative offset is read as a number, not another option.
    let neg = dir.join("neg.wav");
    let ran = retune(&[input.to_str().unwrap(), neg.to_str().unwrap(), "--hz", "432", "--cents", "-10"]);
    assert!(ran.status.success(), "{}", String::from_utf8_lossy(&ran.stderr));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn what_cannot_be_read_is_said_and_nothing_is_written() {
    let dir = scratch("bad");
    let (input, output) = (dir.join("nope.wav"), dir.join("out.wav"));
    std::fs::write(&input, b"this is not a wav file").unwrap();
    let ran = retune(&[input.to_str().unwrap(), output.to_str().unwrap(), "--hz", "432"]);
    assert!(!ran.status.success());
    assert!(String::from_utf8_lossy(&ran.stderr).contains("not a WAV"));
    assert!(!output.exists());
    let _ = std::fs::remove_dir_all(&dir);
}
