//! A safe wrapper for the C++ engine: one Tuning stage per output stream.

use std::ffi::c_void;
use std::ptr::NonNull;

unsafe extern "C" {
    fn stash_tuning_shim_create(channels: i32, rate: i32) -> *mut c_void;
    fn stash_tuning_shim_destroy(t: *mut c_void);
    fn stash_tuning_shim_latency(t: *mut c_void) -> i32;
    fn stash_tuning_shim_set_factor(t: *mut c_void, factor: f32);
    fn stash_tuning_shim_reset(t: *mut c_void);
    fn stash_tuning_shim_process(t: *mut c_void, samples: *mut f32, frames: i32) -> i32;
}

/// How one chunk went through the stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Retuned.
    Ok,
    /// The output went non-finite: the stage restarted and this chunk is silence.
    ResetNonFinite,
    /// The library threw: the stage restarted and this chunk is silence.
    ResetException,
    /// Out of memory: the chunk is left as it was.
    OutOfMemory,
}

/// A Tuning stage for one format, Signalsmith Stretch set up exactly as the phone sets it up: 200 ms blocks, a new one
/// every third of a block. Every chunk goes in and the same number of frames comes out, delayed by [`latency`]
/// frames: a pitch shift that keeps the tempo. The end of a stream is the caller's: feed `latency()` frames of
/// silence to get the tail out.
///
/// Freed when dropped. It can move between threads but is used from one at a time.
///
/// [`latency`]: Stage::latency
#[derive(Debug)]
pub struct Stage {
    handle: NonNull<c_void>,
    channels: usize,
    latency: usize,
}

// The engine owns its state and has no thread affinity; it is not safe to call from two threads at once (no `Sync`).
unsafe impl Send for Stage {}

impl Stage {
    /// A stage for `channels` x `rate`, or `None` (a format it refuses, or out of memory). Starts at factor 1.
    pub fn new(channels: usize, rate: u32) -> Option<Stage> {
        let (channels_c, rate_c) = (i32::try_from(channels).ok()?, i32::try_from(rate).ok()?);
        // SAFETY: plain arguments; a null result is the refusal.
        let handle = NonNull::new(unsafe { stash_tuning_shim_create(channels_c, rate_c) })?;
        // SAFETY: `handle` is a live stage.
        let latency = unsafe { stash_tuning_shim_latency(handle.as_ptr()) };
        Some(Stage {
            handle,
            channels,
            latency: usize::try_from(latency).unwrap_or(0),
        })
    }

    /// How many channels the stage was made for.
    pub fn channels(&self) -> usize {
        self.channels
    }

    /// The delay from input to output, in frames. Fixed for the stage's life.
    pub fn latency(&self) -> usize {
        self.latency
    }

    /// What every frequency is multiplied by from now on (not a number, zero or negative: ignored).
    pub fn set_factor(&mut self, factor: f32) {
        // SAFETY: a live stage.
        unsafe { stash_tuning_shim_set_factor(self.handle.as_ptr(), factor) }
    }

    /// Empties the stage (a seek): what was in it is gone, the next frames start clean.
    pub fn reset(&mut self) {
        // SAFETY: a live stage.
        unsafe { stash_tuning_shim_reset(self.handle.as_ptr()) }
    }

    /// Retunes interleaved `samples` in place (a whole number of frames; a partial last frame is left alone). NaN and
    /// infinity are read as silence.
    pub fn process(&mut self, samples: &mut [f32]) -> Outcome {
        let frames = samples.len() / self.channels;
        if frames == 0 {
            return Outcome::Ok;
        }
        // A chunk is far below `i32::MAX` frames; a longer slice is done in pieces.
        let mut worst = Outcome::Ok;
        for piece in samples[..frames * self.channels].chunks_mut(self.channels * (1 << 20)) {
            let n = (piece.len() / self.channels) as i32;
            // SAFETY: `piece` holds `n * channels` floats, the length the stage was made for.
            let code = unsafe { stash_tuning_shim_process(self.handle.as_ptr(), piece.as_mut_ptr(), n) };
            let outcome = match code {
                0 => Outcome::Ok,
                1 => Outcome::ResetNonFinite,
                2 => Outcome::ResetException,
                _ => Outcome::OutOfMemory,
            };
            if outcome != Outcome::Ok {
                worst = outcome;
            }
        }
        worst
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        // SAFETY: the handle is ours and is not used again.
        unsafe { stash_tuning_shim_destroy(self.handle.as_ptr()) }
    }
}
