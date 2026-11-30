//! What the engine tests share: a small FFT and peak finder (as Android's host test has), and runs through a stage.
#![allow(dead_code)]

use std::f64::consts::PI;

use stash_tuning::Stage;

/// 432 over 440: what the pitch tests retune to.
pub const FACTOR: f64 = 432.0 / 440.0;

/// An in-place radix-2 FFT (`re.len()` a power of two).
pub fn fft(re: &mut [f64], im: &mut [f64]) {
    let n = re.len();
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    // Twiddles for the whole transform once: w^k = exp(-2 pi i k / n).
    let (cos, sin): (Vec<f64>, Vec<f64>) = (0..n / 2)
        .map(|k| {
            let a = -2.0 * PI * k as f64 / n as f64;
            (a.cos(), a.sin())
        })
        .unzip();
    let mut len = 2;
    while len <= n {
        let step = n / len;
        for i in (0..n).step_by(len) {
            for k in 0..len / 2 {
                let (cr, ci) = (cos[k * step], sin[k * step]);
                let (a, b) = (i + k, i + k + len / 2);
                let xr = re[b] * cr - im[b] * ci;
                let xi = re[b] * ci + im[b] * cr;
                re[b] = re[a] - xr;
                im[b] = im[a] - xi;
                re[a] += xr;
                im[a] += xi;
            }
        }
        len <<= 1;
    }
}

/// The strongest peak within 3 Hz of `hz` in `mag`, refined by a parabola through log magnitudes.
pub fn peak_near(mag: &[f64], hz: f64, bin_hz: f64) -> f64 {
    let lo = (((hz - 3.0) / bin_hz) as usize).max(1);
    let hi = (((hz + 3.0) / bin_hz) as usize).min(mag.len() - 2);
    let mut k = lo;
    for i in lo..=hi {
        if mag[i] > mag[k] {
            k = i;
        }
    }
    let (a, b, c) = (
        (mag[k - 1] + 1e-30).ln(),
        (mag[k] + 1e-30).ln(),
        (mag[k + 1] + 1e-30).ln(),
    );
    let d = a - 2.0 * b + c;
    let offset = if d.abs() < 1e-12 { 0.0 } else { 0.5 * (a - c) / d };
    (k as f64 + offset) * bin_hz
}

/// A sum of sines (`0.15` each) as `n` samples at `rate`.
pub fn partials(rate: u32, freqs: &[f64], n: usize) -> Vec<f64> {
    (0..n)
        .map(|f| freqs.iter().map(|p| 0.15 * (2.0 * PI * p * f as f64 / f64::from(rate)).sin()).sum())
        .collect()
}

/// Runs channel-0 signal `x` (copied to both channels) through a fresh stereo stage at `factor`, in chunks of `chunk`
/// frames, then `latency` frames of silence: channel 0 of the `n + latency` frames out, and the latency.
pub fn run(rate: u32, x: &[f64], factor: f32, chunk: usize) -> (Vec<f64>, usize) {
    let mut stage = Stage::new(2, rate).expect("a stage");
    stage.set_factor(factor);
    let latency = stage.latency();
    let total = x.len() + latency;
    let mut y = vec![0.0f64; total];
    let mut f = 0;
    while f < total {
        let frames = chunk.min(total - f);
        let mut buf = vec![0.0f32; frames * 2];
        for i in 0..frames {
            let v = if f + i < x.len() { x[f + i] as f32 } else { 0.0 };
            buf[i * 2] = v;
            buf[i * 2 + 1] = v;
        }
        assert_eq!(stage.process(&mut buf), stash_tuning::Outcome::Ok, "chunk processed cleanly");
        for i in 0..frames {
            y[f + i] = f64::from(buf[i * 2]);
        }
        f += frames;
    }
    (y, latency)
}

/// The frequency of a clean sine in `x[from..to]`, from its upward zero crossings (linearly interpolated): good to a
/// few thousandths of a hertz over a few seconds.
pub fn sine_hz(x: &[f32], rate: u32, from: usize, to: usize) -> f64 {
    let mut first = None;
    let mut last = 0.0;
    let mut crossings = 0usize;
    for i in from + 1..to {
        let (a, b) = (f64::from(x[i - 1]), f64::from(x[i]));
        if a < 0.0 && b >= 0.0 {
            let at = (i - 1) as f64 + (-a) / (b - a);
            if first.is_none() {
                first = Some(at);
            }
            last = at;
            crossings += 1;
        }
    }
    (crossings - 1) as f64 * f64::from(rate) / (last - first.unwrap())
}
