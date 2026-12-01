//! Timing notes for finding where a play's first seconds go. Off unless `STASH_DEBUG_TIMING` is set (to anything but
//! `0`); then each note is one line on stderr. A note says what took how long and nothing else: never an address, a
//! token or a name.

use std::sync::OnceLock;
use std::time::Duration;

/// Whether timing notes are written.
pub fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STASH_DEBUG_TIMING").is_ok_and(|v| v != "0" && !v.is_empty()))
}

/// Writes "[timing] what: N ms" when timing notes are on. `what` is a fixed word or two, such as "add-on stream".
pub fn note(what: &str, took: Duration) {
    if on() {
        eprintln!("[timing] {what}: {} ms", took.as_millis());
    }
}
