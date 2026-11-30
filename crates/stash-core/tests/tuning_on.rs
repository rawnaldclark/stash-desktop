//! With `STASH_TUNING=1` (for development) Tuning works as it did: a tuning is mpv's `pitch` = hz / 440, and the
//! player reports it. Needs libmpv; without it the test says so and passes.

mod common;

use common::library;
use stash_core::audio::Output;
use stash_core::player::{Player, tuning_available};

#[test]
fn with_the_switch_on_a_tuning_sets_the_pitch_as_before() {
    // Before anything reads the switch (it is read once per process). Only this test is in this process.
    unsafe { std::env::set_var("STASH_TUNING", "1") };
    assert!(tuning_available());
    let Some(library) = library() else { return };
    let player = Player::start(&library, &Output::Silent).unwrap();
    assert_eq!(player.pitch(), 1.0);
    player.set_tuning(432.0).unwrap();
    assert!((player.pitch() - 432.0 / 440.0).abs() < 1e-6);
    let state = player.state();
    assert_eq!((state.tuning, state.tuning_available), (432.0, true));
    player.set_tuning(440.0).unwrap();
    assert_eq!(player.pitch(), 1.0);
}
