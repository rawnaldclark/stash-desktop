//! Android's `SoftLimiter` (`FloatDspChain.kt`): a stereo-linked gain envelope (fast attack, slow release) followed by
//! a soft clipper whose ceiling is below 0 dBFS. The envelope does the work on sustained overs; the clipper rounds the
//! first few transient samples it has not caught yet, from -1 dBFS up, never past [`SoftLimiter::CEILING`]. Below the
//! threshold it is the identity, bit for bit. Zero latency.
//!
//! The arithmetic is Kotlin's, in the same `f32` steps (`exp` and `tanh` through `f64`, as `kotlin.math` does).

#[derive(Debug, Clone)]
pub struct SoftLimiter {
    gain: f32,
    attack: f32,
    release: f32,
}

impl SoftLimiter {
    /// -1 dBFS: where gain reduction and the soft knee begin.
    pub const THRESHOLD: f32 = 0.891;
    /// The knee's asymptote, about -0.18 dBFS: strictly below full scale, with a little margin for inter-sample peaks.
    pub const CEILING: f32 = 0.98;
    pub const ATTACK_MS: f32 = 0.5;
    pub const RELEASE_MS: f32 = 80.0;

    /// A limiter for `rate` Hz.
    pub fn new(rate: u32) -> SoftLimiter {
        SoftLimiter {
            gain: 1.0,
            attack: coeff(Self::ATTACK_MS, rate),
            release: coeff(Self::RELEASE_MS, rate),
        }
    }

    /// Back to no gain reduction (a seek).
    pub fn reset(&mut self) {
        self.gain = 1.0;
    }

    /// True while gain reduction is still releasing.
    pub fn is_engaged(&self) -> bool {
        self.gain < 1.0 - 1e-6
    }

    /// Identity up to the threshold; above it a tanh knee that meets the line with slope 1 and approaches the ceiling.
    pub fn soft_clip(x: f32) -> f32 {
        let a = x.abs();
        if a <= Self::THRESHOLD {
            return x;
        }
        let headroom = Self::CEILING - Self::THRESHOLD;
        let y = Self::THRESHOLD + headroom * (f64::from((a - Self::THRESHOLD) / headroom).tanh() as f32);
        if x < 0.0 { -y } else { y }
    }

    /// Limits interleaved `samples` of `channels` in place. Non-finite samples become 0.
    pub fn process(&mut self, samples: &mut [f32], channels: usize) {
        if channels == 0 {
            return;
        }
        for frame in samples.chunks_exact_mut(channels) {
            let mut peak = 0.0f32;
            for v in frame.iter_mut() {
                if !v.is_finite() {
                    *v = 0.0;
                } else {
                    let a = v.abs();
                    if a > peak {
                        peak = a;
                    }
                }
            }
            let target = if peak > Self::THRESHOLD { Self::THRESHOLD / peak } else { 1.0 };
            self.gain += (target - self.gain) * if target < self.gain { self.attack } else { self.release };
            if self.gain > 1.0 {
                self.gain = 1.0;
            }
            for v in frame.iter_mut() {
                *v = Self::soft_clip(*v * self.gain);
            }
        }
    }
}

/// `1f - exp(-1f / (sampleRate * ms / 1000f))`.
fn coeff(ms: f32, rate: u32) -> f32 {
    1.0 - (f64::from(-1.0f32 / (rate as f32 * ms / 1000.0)).exp() as f32)
}
