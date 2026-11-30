//! The whole of what Android runs between its decoder and its output when only Tuning is on: the song's offset eased in
//! at 60 cents a second, the pitch stage, then the soft limiter (`FloatDspChain.process`).

use crate::limiter::SoftLimiter;
use crate::math;
use crate::stage::{Outcome, Stage};

/// How fast a song's tuning correction is eased in when it changes mid-stream: half a semitone in under a second
/// (Android's `GLIDE_CENTS_PER_SECOND`).
pub const GLIDE_CENTS_PER_SECOND: f32 = 60.0;

/// Glide, then [`Stage`], then [`SoftLimiter`], for one output stream.
///
/// What it holds is the *wanted* tuning ([`set`](Tuner::set)) and the tuning *applied* to the stage so far:
/// - a new reference (a different `hz`) applies at once, and takes the song's offset with it;
/// - a new offset for the same reference (the next song at a gapless join) glides at 60 cents a second, a step of
///   `60 * frames / rate` for each chunk (so, as on Android, the size of the chunks sets how fine the glide is).
///
/// Whether the stage is in the path is the caller's to decide at a stream boundary (before the first frame, or after a
/// reset), from [`active`](Tuner::active): at 440 Hz it is not, and the samples must go to the output untouched. The
/// chain itself, when called, always runs the stage (at factor 1 if the tuning went back to 440 mid-stream), as
/// Android's does until its rebuild.
#[derive(Debug)]
pub struct Tuner {
    stage: Stage,
    limiter: SoftLimiter,
    rate: u32,
    channels: usize,
    /// What is wanted: the reference (sanitized) and the song's offset (within +-50 cents).
    want_hz: f32,
    want_cents: f32,
    /// What the stage is set to.
    applied_hz: f32,
    applied_cents: f32,
}

impl Tuner {
    /// A tuner for `channels` x `rate`, at standard (factor 1), or `None` where the stage refuses the format.
    pub fn new(channels: usize, rate: u32) -> Option<Tuner> {
        let stage = Stage::new(channels, rate)?;
        Some(Tuner {
            stage,
            limiter: SoftLimiter::new(rate),
            rate,
            channels,
            want_hz: math::STANDARD_HZ,
            want_cents: 0.0,
            applied_hz: math::STANDARD_HZ,
            applied_cents: 0.0,
        })
    }

    /// How many channels the tuner was made for.
    pub fn channels(&self) -> usize {
        self.channels
    }

    /// The delay from input to output, in frames.
    pub fn latency(&self) -> usize {
        self.stage.latency()
    }

    /// The reference and the song's offset in cents wanted from now on. The reference is kept within 392 to 494 Hz to a
    /// tenth (not a number: 440), the offset within +-50 cents (not a number: 0). Nothing moves until the next
    /// [`process`](Tuner::process) or [`reset`](Tuner::reset).
    pub fn set(&mut self, hz: f64, song_cents: f64) {
        self.want_hz = math::sanitize(hz as f32);
        self.want_cents = math::song_cents_or_standard(song_cents as f32) as f32;
    }

    /// True while what is wanted retunes the music at all (a reference other than 440 Hz once sanitized).
    pub fn active(&self) -> bool {
        math::is_retuned(self.want_hz)
    }

    /// The reference and offset the stage is set to right now (they trail what is wanted while a glide runs).
    pub fn applied(&self) -> (f32, f32) {
        (self.applied_hz, self.applied_cents)
    }

    /// Empties the stage and the limiter (a seek or a flush) and takes what is wanted at once: a glide across a seek
    /// would only be a fade-in of new audio.
    pub fn reset(&mut self) {
        self.stage.reset();
        self.limiter.reset();
        self.applied_hz = self.want_hz;
        self.applied_cents = self.want_cents;
        self.stage.set_factor(math::factor_for_song(self.applied_hz, self.applied_cents));
    }

    /// Retunes interleaved `samples` in place (the same number of frames comes out, `latency()` frames late).
    pub fn process(&mut self, samples: &mut [f32]) -> Outcome {
        let frames = samples.len() / self.channels;
        if frames == 0 {
            return Outcome::Ok;
        }
        let mut moved = false;
        if self.want_hz != self.applied_hz {
            self.applied_hz = self.want_hz;
            self.applied_cents = self.want_cents;
            moved = true;
        } else if self.want_cents != self.applied_cents {
            let step = GLIDE_CENTS_PER_SECOND * frames as f32 / self.rate as f32;
            let gap = self.want_cents - self.applied_cents;
            self.applied_cents = if gap.abs() <= step {
                self.want_cents
            } else {
                self.applied_cents + gap.signum() * step
            };
            moved = true;
        }
        if moved {
            self.stage.set_factor(math::factor_for_song(self.applied_hz, self.applied_cents));
        }
        let outcome = self.stage.process(samples);
        // The limiter goes last, so it catches the overshoot the stage can add to a loud master.
        self.limiter.process(samples, self.channels);
        outcome
    }

    /// The last `latency()` frames of a stream: feeds that much silence through and returns what comes out (the end of
    /// the song, which the stage was still holding).
    pub fn drain(&mut self) -> Vec<f32> {
        let mut tail = vec![0.0f32; self.latency() * self.channels];
        self.process(&mut tail);
        tail
    }
}

/// Renders a whole interleaved stream through a [`Tuner`] the way the player drives one: from a reset stage, in chunks
/// of `chunk_frames`, then the tail drained. `None` where the format is refused.
///
/// At a reference of 440 Hz (not [`active`](Tuner::active)) nothing is retuned and the samples come back as they were,
/// with no delay, exactly as the player leaves them. Otherwise the stream comes out `latency()` frames late and
/// `latency()` frames longer; with `keep_latency` false that delay is cut off, so it lines up with the input and is as
/// long. Returns the samples and the latency in frames.
pub fn retune(
    samples: &[f32],
    channels: usize,
    rate: u32,
    hz: f64,
    song_cents: f64,
    chunk_frames: usize,
    keep_latency: bool,
) -> Option<(Vec<f32>, usize)> {
    let mut tuner = Tuner::new(channels, rate)?;
    tuner.set(hz, song_cents);
    if !tuner.active() {
        return Some((samples.to_vec(), 0));
    }
    tuner.reset();
    let latency = tuner.latency();
    let mut out = samples[..samples.len() / channels * channels].to_vec();
    for chunk in out.chunks_mut(chunk_frames.max(1) * channels) {
        tuner.process(chunk);
    }
    out.extend(tuner.drain());
    if !keep_latency {
        out.drain(..latency * channels);
    }
    Some((out, latency))
}
