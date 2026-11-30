//! Android's `TuningMath` (`core/model`), the parts the engine uses: what a reference means and how much it moves a
//! song. In `f32`, as Android is, so the values agree to the last bit.

/// The A above middle C as recorded.
pub const STANDARD_HZ: f32 = 440.0;
/// How far a reference can go: about two semitones either side of standard.
pub const MIN_HZ: f32 = 392.0;
pub const MAX_HZ: f32 = 494.0;
/// A song's own tuning sits within half a semitone of the 440 grid, in cents.
pub const MAX_SONG_CENTS: f32 = 50.0;

/// `hz` as it can be kept: within range, to the nearest tenth of a hertz. Anything that is not a number is standard.
pub fn sanitize(hz: f32) -> f32 {
    if !hz.is_finite() {
        return STANDARD_HZ;
    }
    round_to_tenth(hz.clamp(MIN_HZ, MAX_HZ))
}

/// True when `hz` changes the music at all: anything but standard once sanitized.
pub fn is_retuned(hz: f32) -> bool {
    sanitize(hz) != STANDARD_HZ
}

/// What every frequency is multiplied by: 432 Hz gives 0.981818...
pub fn factor(hz: f32) -> f32 {
    (f64::from(sanitize(hz)) / f64::from(STANDARD_HZ)) as f32
}

/// What one song's frequencies are multiplied by: the reference over the song's own tuning, which sits `song_cents`
/// from the 440 grid. A song at 442 (+7.85 cents) retuned to 432 gets 432/442; a song already at the reference gets 1.
/// `song_cents` 0 is a standard recording (and what a song with no reading, or a reading that is not a number, counts
/// as). At standard nothing is shifted, whatever the song's own tuning.
pub fn factor_for_song(hz: f32, song_cents: f32) -> f32 {
    if !is_retuned(hz) {
        return 1.0;
    }
    (f64::from(sanitize(hz)) / f64::from(STANDARD_HZ) / 2f64.powf(song_cents_or_standard(song_cents) / 1200.0)) as f32
}

/// How far that moves the song, in cents: negative is lower. 0 at standard.
pub fn shift_cents(hz: f32, song_cents: f32) -> f64 {
    if !is_retuned(hz) {
        0.0
    } else {
        cents(hz) - song_cents_or_standard(song_cents)
    }
}

/// A song's offset within the half semitone a tuning can be known to; anything else reads as standard.
pub fn song_cents_or_standard(song_cents: f32) -> f64 {
    if song_cents.is_finite() {
        f64::from(song_cents.clamp(-MAX_SONG_CENTS, MAX_SONG_CENTS))
    } else {
        0.0
    }
}

/// The offset from standard in cents (hundredths of a semitone): 432 Hz is -31.77.
pub fn cents(hz: f32) -> f64 {
    1200.0 * (f64::from(sanitize(hz)) / f64::from(STANDARD_HZ)).ln() / 2f64.ln()
}

/// To the nearest tenth, in `f32` as typed: 431.55 times 10 lands on 4315.5 and rounds up to 431.6.
fn round_to_tenth(v: f32) -> f32 {
    (v * 10.0).round() / 10.0
}

#[cfg(test)]
mod tests {
    //! `TuningMathTest`'s cases for what is ported.
    use super::*;

    #[test]
    fn four_thirty_two_is_31_77_cents_lower_a_factor_of_432_over_440() {
        assert!((cents(432.0) + 31.77).abs() < 0.005);
        assert!((f64::from(factor(432.0)) - 432.0 / 440.0).abs() < 1e-7);
        assert!(sanitize(432.0) < STANDARD_HZ);
    }

    #[test]
    fn standard_is_zero_cents_factor_one_and_not_retuned() {
        assert!(cents(440.0).abs() < 1e-12);
        assert_eq!(factor(440.0), 1.0);
        assert!(!is_retuned(440.0));
        assert!(!is_retuned(440.04)); // rounds to 440.0
        assert!(is_retuned(440.1));
    }

    #[test]
    fn higher_references_read_as_higher() {
        assert!((cents(444.0) - 15.67).abs() < 0.01);
        assert!(sanitize(444.0) > STANDARD_HZ);
        // 415 is the baroque semitone down: about 101 cents.
        assert!((cents(415.0) + 101.27).abs() < 0.01);
    }

    #[test]
    fn values_clamp_to_392_and_494() {
        assert_eq!(sanitize(300.0), 392.0);
        assert_eq!(sanitize(391.9), 392.0);
        assert_eq!(sanitize(600.0), 494.0);
        assert_eq!(sanitize(494.04), 494.0);
        assert_eq!(cents(1000.0), cents(494.0));
    }

    #[test]
    fn values_keep_one_decimal() {
        assert_eq!(sanitize(431.54), 431.5);
        assert_eq!(sanitize(431.55), 431.6);
        assert_eq!(sanitize(431.5), 431.5);
    }

    #[test]
    fn anything_that_is_not_a_number_reads_as_standard() {
        assert_eq!(sanitize(f32::NAN), 440.0);
        assert_eq!(sanitize(f32::INFINITY), 440.0);
        assert_eq!(sanitize(f32::NEG_INFINITY), 440.0);
    }

    #[test]
    fn a_song_off_the_grid_is_shifted_by_the_reference_over_its_own_tuning() {
        // A song at 442 Hz (+7.85 cents) retuned to 432 gets 432/442.
        let cents_442 = (1200.0 * (442.0f64 / 440.0).ln() / 2f64.ln()) as f32;
        let f = factor_for_song(432.0, cents_442);
        assert!((f64::from(f) - 432.0 / 442.0).abs() < 1e-6, "{f}");
        // A song already at the reference gets 1.
        let cents_432 = cents(432.0) as f32;
        assert!((factor_for_song(432.0, cents_432) - 1.0).abs() < 1e-6);
        // At standard nothing is shifted, whatever the song's own tuning.
        assert_eq!(factor_for_song(440.0, 23.0), 1.0);
        assert_eq!(shift_cents(440.0, 23.0), 0.0);
        // A reading of 0, or none (not a number), is a standard recording; the offset is within +-50.
        assert_eq!(factor_for_song(432.0, 0.0), factor(432.0));
        assert_eq!(factor_for_song(432.0, f32::NAN), factor(432.0));
        assert_eq!(factor_for_song(432.0, 500.0), factor_for_song(432.0, 50.0));
        assert!((shift_cents(432.0, 0.0) + 31.77).abs() < 0.005);
    }
}
