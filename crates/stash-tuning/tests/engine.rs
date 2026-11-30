//! Android's `tuning_pitch_test.cpp`, ported: the engine through the safe stage, driven as the output stage drives it
//! (chunks of 2048 frames, then the stage's latency of silence). It is what catches a re-vendored header that lost the
//! STASH PATCH (every retuned partial 0.4 to 3 Hz off), a block size that lets bass notes pull on each other, and a
//! latency that no longer matches the real delay. Also: the output does not depend on the chunk size.

mod common;

use std::f64::consts::PI;

use common::{FACTOR, fft, partials, peak_near, run};
use stash_tuning::{Outcome, Stage};

const CHUNK: usize = 2048;
const PITCH_TOLERANCE_HZ: f64 = 0.5;
const DELAY_TOLERANCE_MS: f64 = 1.0;
const EDGE_TOLERANCE_MS: f64 = 5.0;
const RATES: [u32; 4] = [44_100, 48_000, 96_000, 192_000];

/// Every partial of `freqs` comes out at hz x 432/440, within `PITCH_TOLERANCE_HZ`.
fn check_pitch(rate: u32, freqs: &[f64]) {
    let n = rate as usize * 4;
    let x = partials(rate, freqs, n);
    let (y, latency) = run(rate, &x, FACTOR as f32, CHUNK);
    // A clean stretch from 0.5 s after the stage filled up, a power of two long, Hann-windowed, zero-padded 4x.
    let segment: usize = if rate > 48_000 { 1 << 18 } else { 1 << 17 };
    let start = latency + rate as usize / 2;
    let pad = segment * 4;
    let mut re = vec![0.0f64; pad];
    let mut im = vec![0.0f64; pad];
    for i in 0..segment {
        re[i] = y[start + i] * (0.5 - 0.5 * (2.0 * PI * i as f64 / (segment - 1) as f64).cos());
    }
    fft(&mut re, &mut im);
    let mag: Vec<f64> = (0..pad / 2).map(|i| (re[i] * re[i] + im[i] * im[i]).sqrt()).collect();
    let bin_hz = f64::from(rate) / pad as f64;
    for &p in freqs {
        let want = p * FACTOR;
        let got = peak_near(&mag, want, bin_hz);
        assert!(
            (got - want).abs() <= PITCH_TOLERANCE_HZ,
            "{p} Hz at {rate} Hz came out {got:.3}, wanted {want:.3} (within {PITCH_TOLERANCE_HZ})"
        );
    }
}

#[test]
fn a_chord_with_two_bass_notes_a_fourth_apart_is_retuned_at_every_rate() {
    for rate in RATES {
        check_pitch(rate, &[55.0, 82.41, 440.0, 880.0, 1320.0]);
    }
}

#[test]
fn a_lone_bass_note_is_retuned_at_every_rate() {
    for rate in RATES {
        check_pitch(rate, &[55.0]);
        check_pitch(rate, &[82.41]);
    }
}

fn centroid(s: &[f64]) -> f64 {
    let (mut e, mut m) = (0.0, 0.0);
    for (i, v) in s.iter().enumerate() {
        e += v * v;
        m += v * v * i as f64;
    }
    m / e
}

/// First and last frame where the 10 ms RMS envelope is over half its peak.
fn edges(s: &[f64], rate: u32) -> (i64, i64) {
    let win = rate as usize / 100;
    let mut env = vec![0.0f64; s.len()];
    let mut acc = 0.0;
    for f in 0..s.len() {
        acc += s[f] * s[f];
        if f >= win {
            acc -= s[f - win] * s[f - win];
        }
        env[f] = (if acc > 0.0 { acc / win as f64 } else { 0.0 }).sqrt();
    }
    let peak = env.iter().cloned().fold(0.0, f64::max);
    let (mut first, mut last) = (-1i64, -1i64);
    for (f, v) in env.iter().enumerate() {
        if *v > peak / 2.0 {
            if first < 0 {
                first = f as i64;
            }
            last = f as i64;
        }
    }
    (first, last)
}

#[test]
fn a_burst_comes_out_delayed_by_exactly_the_reported_latency_and_as_long() {
    for rate in RATES {
        let (n, on, off, edge) = (rate as usize * 3, rate as usize, rate as usize * 2, rate as usize / 100);
        let mut x = vec![0.0f64; n];
        for f in on..off {
            let ramp = if f - on < edge {
                0.5 - 0.5 * (PI * (f - on) as f64 / edge as f64).cos()
            } else if off - f < edge {
                0.5 - 0.5 * (PI * (off - f) as f64 / edge as f64).cos()
            } else {
                1.0
            };
            x[f] = 0.3 * ramp * (2.0 * PI * 440.0 * f as f64 / f64::from(rate)).sin();
        }
        let (y, latency) = run(rate, &x, FACTOR as f32, CHUNK);
        assert_eq!(y.len(), n + latency, "frames out = frames in + latency");
        let delay_ms = (centroid(&y) - centroid(&x)) * 1000.0 / f64::from(rate);
        let latency_ms = latency as f64 * 1000.0 / f64::from(rate);
        let (in_first, in_last) = edges(&x, rate);
        let (out_first, out_last) = edges(&y[latency..], rate);
        let onset_ms = (out_first - in_first) as f64 * 1000.0 / f64::from(rate);
        let span_ms = ((out_last - out_first) - (in_last - in_first)) as f64 * 1000.0 / f64::from(rate);
        assert!(
            (delay_ms - latency_ms).abs() <= DELAY_TOLERANCE_MS,
            "{rate} Hz: delay {delay_ms:.2} ms vs latency {latency_ms:.2} ms"
        );
        assert!(onset_ms.abs() <= EDGE_TOLERANCE_MS, "{rate} Hz: onset {onset_ms:+.2} ms");
        assert!(span_ms.abs() <= EDGE_TOLERANCE_MS, "{rate} Hz: length {span_ms:+.2} ms");
    }
}

#[test]
fn nan_and_infinite_input_never_poison_the_stage() {
    let rate = 48_000u32;
    let mut stage = Stage::new(2, rate).unwrap();
    stage.set_factor(FACTOR as f32);
    for round in 0..40usize {
        let mut buf: Vec<f32> = (0..CHUNK * 2)
            .map(|i| match round {
                3 => f32::NAN,
                5 => f32::INFINITY,
                _ => (0.3 * (2.0 * PI * 440.0 * (round * CHUNK + i / 2) as f64 / f64::from(rate)).sin()) as f32,
            })
            .collect();
        assert_eq!(stage.process(&mut buf), Outcome::Ok);
        assert!(buf.iter().all(|v| v.is_finite()), "round {round} stays finite");
    }
}

#[test]
fn the_output_does_not_depend_on_the_chunk_size() {
    // Odd sizes included; 2048 and 10 ms periods are the real ones. Max difference exactly 0 (the investigation).
    for rate in [44_100u32, 48_000, 96_000, 192_000] {
        let x = partials(rate, &[55.0, 82.41, 440.0, 1320.0], rate as usize);
        let (reference, _) = run(rate, &x, FACTOR as f32, 2048);
        for chunk in [rate as usize / 100, 37, 333, 1000, 4096] {
            let (other, _) = run(rate, &x, FACTOR as f32, chunk);
            assert_eq!(other, reference, "{rate} Hz in chunks of {chunk} frames differs from 2048");
        }
    }
}

#[test]
fn a_reset_forgets_what_came_before() {
    let rate = 48_000u32;
    let x = partials(rate, &[220.0], rate as usize);
    let (fresh, _) = run(rate, &x, FACTOR as f32, CHUNK);
    let mut stage = Stage::new(2, rate).unwrap();
    stage.set_factor(FACTOR as f32);
    // Something else goes through first, then a reset.
    let mut junk: Vec<f32> = (0..CHUNK * 8).map(|i| ((i * 7919) % 200) as f32 / 400.0 - 0.25).collect();
    stage.process(&mut junk);
    stage.reset();
    let total = x.len() + stage.latency();
    let mut y = vec![0.0f64; total];
    let mut f = 0;
    while f < total {
        let frames = CHUNK.min(total - f);
        let mut buf = vec![0.0f32; frames * 2];
        for i in 0..frames {
            let v = if f + i < x.len() { x[f + i] as f32 } else { 0.0 };
            buf[i * 2] = v;
            buf[i * 2 + 1] = v;
        }
        stage.process(&mut buf);
        for i in 0..frames {
            y[f + i] = f64::from(buf[i * 2]);
        }
        f += frames;
    }
    assert_eq!(y, fresh);
}

#[test]
fn a_format_the_engine_refuses_is_none() {
    assert!(Stage::new(0, 44_100).is_none());
    assert!(Stage::new(33, 44_100).is_none());
    assert!(Stage::new(2, 0).is_none());
    assert!(Stage::new(1, 44_100).is_some());
    assert!(Stage::new(6, 48_000).is_some());
}
