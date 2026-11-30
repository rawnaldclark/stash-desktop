//! The C ABI (version 1) a patched libmpv calls, declared in `include/stash_tuning.h`. Each handle is a [`Tuner`]: the
//! phone's glide, stage and limiter, so what mpv hears is what the tests measure.
//!
//! Every function accepts a null handle and does nothing (or answers 0), so a refused `create` can be passed along
//! without a check. Nothing here panics across the boundary: arguments that do not make sense are ignored.

use std::ffi::c_void;

use crate::{ABI_VERSION, Tuner};

fn tuner<'a>(handle: *mut c_void) -> Option<&'a mut Tuner> {
    // SAFETY: a non-null handle came from `stash_tuning_create` and has not been destroyed (the caller's contract);
    // the caller uses one handle from one thread at a time.
    unsafe { handle.cast::<Tuner>().as_mut() }
}

/// The ABI's version: 1. A caller refuses another major.
#[unsafe(no_mangle)]
pub extern "C" fn stash_tuning_version() -> i32 {
    ABI_VERSION
}

/// A stage for `channels` x `rate`, at standard (factor 1); null where the format is refused or memory ran out.
#[unsafe(no_mangle)]
pub extern "C" fn stash_tuning_create(channels: i32, rate: i32) -> *mut c_void {
    let (Ok(channels), Ok(rate)) = (usize::try_from(channels), u32::try_from(rate)) else {
        return std::ptr::null_mut();
    };
    match Tuner::new(channels, rate) {
        Some(t) => Box::into_raw(Box::new(t)).cast(),
        None => std::ptr::null_mut(),
    }
}

/// Frees a stage (null is fine).
#[unsafe(no_mangle)]
pub extern "C" fn stash_tuning_destroy(t: *mut c_void) {
    if !t.is_null() {
        // SAFETY: made by `stash_tuning_create`, and never used again.
        drop(unsafe { Box::from_raw(t.cast::<Tuner>()) });
    }
}

/// The delay from input to output in frames, fixed for the stage's life.
#[unsafe(no_mangle)]
pub extern "C" fn stash_tuning_latency(t: *mut c_void) -> i32 {
    tuner(t).map_or(0, |t| i32::try_from(t.latency()).unwrap_or(0))
}

/// The reference now (`hz`, 392 to 494; 440 as recorded) and the song's own offset from the 440 grid in cents (0 for a
/// standard recording or none known). A new reference applies on the next `process`; a new offset glides at 60 cents a
/// second.
#[unsafe(no_mangle)]
pub extern "C" fn stash_tuning_set(t: *mut c_void, hz: f64, song_cents: f64) {
    if let Some(t) = tuner(t) {
        t.set(hz, song_cents);
    }
}

/// 1 while what is set retunes the music (a reference other than 440 Hz), else 0.
#[unsafe(no_mangle)]
pub extern "C" fn stash_tuning_active(t: *mut c_void) -> i32 {
    tuner(t).is_some_and(|t| t.active()).into()
}

/// A seek or a flush: the stage and the limiter are emptied and what was set applies at once.
#[unsafe(no_mangle)]
pub extern "C" fn stash_tuning_reset(t: *mut c_void) {
    if let Some(t) = tuner(t) {
        t.reset();
    }
}

/// Retunes `frames` interleaved float frames in place: the stage, then the limiter. The same number of frames come
/// out, `stash_tuning_latency` frames late.
#[unsafe(no_mangle)]
pub extern "C" fn stash_tuning_process(t: *mut c_void, samples: *mut f32, frames: i32) {
    let Some(t) = tuner(t) else { return };
    let Ok(frames) = usize::try_from(frames) else { return };
    if samples.is_null() || frames == 0 {
        return;
    }
    // SAFETY: the caller owns `frames * channels` floats at `samples` (the contract in the header).
    let samples = unsafe { std::slice::from_raw_parts_mut(samples, frames * t.channels()) };
    t.process(samples);
}
