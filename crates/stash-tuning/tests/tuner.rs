//! The Rust side of the phone's chain: the soft limiter, the 60 cents-per-second glide, and the tuner that runs glide,
//! stage and limiter together.

mod common;

use std::f64::consts::PI;

use common::{partials, sine_hz};
use stash_tuning::{GLIDE_CENTS_PER_SECOND, SoftLimiter, Tuner, retune};

// ---- the limiter ----

#[test]
fn below_the_threshold_the_limiter_is_the_identity_bit_for_bit() {
    let mut limiter = SoftLimiter::new(48_000);
    let original: Vec<f32> = (0..9600)
        .map(|i| SoftLimiter::THRESHOLD * ((i as f32 * 0.137).sin()))
        .collect();
    let mut samples = original.clone();
    limiter.process(&mut samples, 2);
    assert_eq!(samples, original);
    assert!(!limiter.is_engaged());
    // The knee itself, sample by sample.
    for v in [0.0f32, 0.5, -0.5, 0.891, -0.891] {
        assert_eq!(SoftLimiter::soft_clip(v), v);
    }
}

#[test]
fn the_limiter_never_passes_its_ceiling_and_the_knee_is_smooth() {
    // The knee meets the line at the threshold and approaches the ceiling from below, never past it.
    let mut last = SoftLimiter::THRESHOLD;
    for i in 1..2000 {
        let y = SoftLimiter::soft_clip(SoftLimiter::THRESHOLD + i as f32 * 0.01);
        assert!(y >= last && y <= SoftLimiter::CEILING, "{y}");
        last = y;
    }
    assert_eq!(SoftLimiter::soft_clip(-3.0), -SoftLimiter::soft_clip(3.0));
    assert!(SoftLimiter::soft_clip(1e6) <= SoftLimiter::CEILING);

    // A loud stereo signal (a bass boost's worth over full scale) through the whole limiter.
    let mut limiter = SoftLimiter::new(44_100);
    let mut samples: Vec<f32> = (0..44_100 * 2)
        .map(|i| 4.0 * ((i / 2) as f32 * 0.05).sin() * if i % 2 == 0 { 1.0 } else { 0.7 })
        .collect();
    limiter.process(&mut samples, 2);
    assert!(samples.iter().all(|v| v.abs() <= SoftLimiter::CEILING));
    assert!(limiter.is_engaged());
}

#[test]
fn the_limiter_reads_non_finite_samples_as_silence_and_releases_in_time() {
    let mut limiter = SoftLimiter::new(48_000);
    let mut samples = vec![f32::NAN, 0.2, f32::INFINITY, -0.2];
    limiter.process(&mut samples, 2);
    assert_eq!(samples, vec![0.0, 0.2, 0.0, -0.2]);

    // Gain reduction from a loud burst releases (80 ms): after two seconds of quiet the level is back within 0.1% of
    // what went in. (Android's limiter, ported as it is, never quite gets back to 1: its f32 gain stalls about 0.0001
    // short, so `is_engaged` stays true until a reset. Inaudible: 0.001 dB.)
    let mut burst = vec![3.0f32; 4800 * 2];
    limiter.process(&mut burst, 2);
    assert!(limiter.is_engaged());
    let mut quiet = vec![0.1f32; 96_000 * 2];
    limiter.process(&mut quiet, 2);
    assert!(quiet[quiet.len() - 1] > 0.0999, "{}", quiet[quiet.len() - 1]);
    limiter.reset();
    assert!(!limiter.is_engaged());
}

#[test]
fn the_limiter_is_stereo_linked() {
    // A loud left channel pulls a quiet right channel down with it (one gain for the frame).
    let mut limiter = SoftLimiter::new(48_000);
    let mut samples: Vec<f32> = (0..9600).flat_map(|_| [2.0f32, 0.5]).collect();
    limiter.process(&mut samples, 2);
    let last = &samples[samples.len() - 2..];
    assert!(last[1] < 0.5 * 0.9, "the quiet channel was pulled down: {}", last[1]);
}

// ---- the glide ----

const RATE: u32 = 48_000;

fn chunk_10ms() -> Vec<f32> {
    vec![0.0f32; 480 * 2]
}

#[test]
fn a_new_song_offset_glides_at_sixty_cents_a_second() {
    assert_eq!(GLIDE_CENTS_PER_SECOND, 60.0);
    let mut t = Tuner::new(2, RATE).unwrap();
    t.set(432.0, 0.0);
    t.reset();
    assert_eq!(t.applied(), (432.0, 0.0));

    // The next song sits at +50 cents: eased in over half a second of 10 ms chunks (0.6 cents each).
    t.set(432.0, 50.0);
    t.process(&mut chunk_10ms());
    assert!((t.applied().1 - 0.6).abs() < 1e-4, "{:?}", t.applied());
    for _ in 0..49 {
        t.process(&mut chunk_10ms());
    }
    assert!((t.applied().1 - 30.0).abs() < 1e-3, "after 0.5 s: {:?}", t.applied());
    for _ in 0..100 {
        t.process(&mut chunk_10ms());
    }
    assert_eq!(t.applied(), (432.0, 50.0), "it arrives and stays");

    // And down again, the other way: 100 cents away, 60 of them in a second.
    t.set(432.0, -50.0);
    for _ in 0..100 {
        t.process(&mut chunk_10ms());
    }
    assert!((t.applied().1 + 10.0).abs() < 1e-2, "{:?}", t.applied());
}

#[test]
fn a_new_reference_applies_at_once_and_takes_the_offset_with_it() {
    let mut t = Tuner::new(2, RATE).unwrap();
    t.set(432.0, 10.0);
    t.reset();
    t.set(444.0, -20.0);
    t.process(&mut chunk_10ms());
    assert_eq!(t.applied(), (444.0, -20.0));
}

#[test]
fn a_reset_takes_what_is_wanted_without_a_glide() {
    let mut t = Tuner::new(2, RATE).unwrap();
    t.set(432.0, 0.0);
    t.reset();
    t.set(432.0, 40.0);
    t.reset();
    assert_eq!(t.applied(), (432.0, 40.0));
}

#[test]
fn what_is_wanted_is_kept_to_its_limits_and_only_other_than_440_is_active() {
    let mut t = Tuner::new(2, RATE).unwrap();
    assert!(!t.active());
    t.set(432.0, 0.0);
    assert!(t.active());
    t.set(440.04, 0.0);
    assert!(!t.active(), "440.04 rounds to 440.0");
    t.set(f64::NAN, f64::NAN);
    assert!(!t.active());
    t.reset();
    assert_eq!(t.applied(), (440.0, 0.0));
    t.set(1000.0, 500.0);
    t.reset();
    assert_eq!(t.applied(), (494.0, 50.0));
}

// ---- the whole chain ----

#[test]
fn a_440_tone_retuned_to_432_reads_432_hz_and_lines_up_with_the_input() {
    let rate = 44_100u32;
    let x: Vec<f32> = (0..rate as usize * 4)
        .flat_map(|f| {
            let v = (0.5 * (2.0 * PI * 440.0 * f as f64 / f64::from(rate)).sin()) as f32;
            [v, v]
        })
        .collect();
    let (out, latency) = retune(&x, 2, rate, 432.0, 0.0, 480, false).unwrap();
    assert_eq!(out.len(), x.len(), "aligned and as long as the input");
    assert!(latency > 0);
    let left: Vec<f32> = out.iter().step_by(2).copied().collect();
    let hz = sine_hz(&left, rate, rate as usize / 2, rate as usize * 7 / 2);
    assert!((hz - 432.0).abs() < 0.02, "{hz}");
    // The whole tone, its tail included: the last half second is still the tone, not silence.
    let tail_peak = left[left.len() - rate as usize / 2..].iter().fold(0.0f32, |a, v| a.max(v.abs()));
    assert!(tail_peak > 0.4, "the last 0.5 s has the tone ({tail_peak})");

    // With the delay kept: `latency` frames longer and the same samples shifted.
    let (kept, same_latency) = retune(&x, 2, rate, 432.0, 0.0, 480, true).unwrap();
    assert_eq!(same_latency, latency);
    assert_eq!(kept.len(), x.len() + latency * 2);
    assert_eq!(&kept[latency * 2..], &out[..]);
}

#[test]
fn at_440_nothing_is_touched_and_nothing_is_delayed() {
    let x: Vec<f32> = (0..9600).map(|i| (i as f32 * 0.01).sin() * 0.9).collect();
    let (out, latency) = retune(&x, 2, 48_000, 440.0, 0.0, 480, true).unwrap();
    assert_eq!((out, latency), (x, 0));
}

#[test]
fn the_chunk_size_does_not_change_the_retuned_stream() {
    let rate = 48_000u32;
    let mono = partials(rate, &[110.0, 220.0, 660.0], rate as usize * 2);
    let x: Vec<f32> = mono.iter().flat_map(|v| [*v as f32, *v as f32 * 0.5]).collect();
    let (reference, _) = retune(&x, 2, rate, 432.0, 0.0, 2048, true).unwrap();
    for chunk in [480, 37, 4096, 1000] {
        let (other, _) = retune(&x, 2, rate, 432.0, 0.0, chunk, true).unwrap();
        assert_eq!(other, reference, "chunks of {chunk}");
    }
}

#[test]
fn a_loud_master_stays_under_the_limiters_ceiling_once_retuned() {
    let rate = 44_100u32;
    // A hot signal with peaks about -0.1 dBFS: the stage raises them, the limiter must catch them.
    let mono = partials(rate, &[55.0, 220.0, 880.0, 3520.0], rate as usize * 3);
    let peak = mono.iter().fold(0.0f64, |a, v| a.max(v.abs()));
    let x: Vec<f32> = mono.iter().flat_map(|v| [(*v / peak * 0.99) as f32; 2]).collect();
    let (out, _) = retune(&x, 2, rate, 432.0, 0.0, 480, false).unwrap();
    assert!(out.iter().all(|v| v.abs() <= SoftLimiter::CEILING), "a sample is over the ceiling");
    assert!(out.iter().any(|v| v.abs() > 0.5), "and it is not silence");
}
