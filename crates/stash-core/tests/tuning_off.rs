//! Tuning is not available in this build (the first PC release): whatever Tuning is asked for, mpv's `pitch` stays 1
//! and the player says 440. Needs libmpv (see `common::library`); without it the test says so and passes.

mod common;

use common::library;
use stash_core::audio::Output;
use stash_core::player::{Player, STANDARD_HZ, tuning_available};

#[test]
fn a_tuning_asked_for_leaves_the_pitch_at_one_while_tuning_is_off() {
    // The switch is read once per process; this file never turns it on.
    assert!(!tuning_available());
    let Some(library) = library() else { return };
    let player = Player::start(&library, &Output::Silent).unwrap();
    assert_eq!(player.pitch(), Some(1.0));
    // What a stored 432 does at startup, and a change from the window.
    for hz in [432.0, 444.0, 392.0, f64::NAN] {
        player.set_tuning(hz).unwrap();
        assert_eq!(player.pitch(), Some(1.0), "after asking for {hz}");
        let state = player.state();
        assert_eq!(
            (state.tuning, state.tuning_available),
            (STANDARD_HZ, false),
            "after asking for {hz}"
        );
    }
    // Speed is untouched by all this.
    player.set_speed(1.25).unwrap();
    assert_eq!(player.state().speed, 1.25);
    assert_eq!(player.pitch(), Some(1.0));
}
