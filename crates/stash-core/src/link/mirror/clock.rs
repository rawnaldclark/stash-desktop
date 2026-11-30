//! Sync clocks (stash-player `docs/sync-v1.md` "Clocks"), as the web player's `clock.ts` and the phone's `Hlc.kt`: the hybrid
//! logical clock that orders mirror edits, and the server-time offset it runs on. Pure: every input is passed in. All three
//! pass `tests/fixtures/sync-clock-vectors.json` (this computer has no handoff, so its `extrapolate` and `offer` are not here).

use std::cmp::Ordering;

use serde::{Deserialize, Serialize};

/// `[wallMs, counter, deviceId]`, compared as a tuple. `wallMs` is server-corrected time.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Hlc(pub i64, pub i64, pub String);

impl Hlc {
    pub fn wall(&self) -> i64 {
        self.0
    }
    pub fn counter(&self) -> i64 {
        self.1
    }
    pub fn device(&self) -> &str {
        &self.2
    }
}

impl Ord for Hlc {
    /// Wall, then counter, then the device id in plain code-unit order (device ids are ASCII).
    fn cmp(&self, other: &Self) -> Ordering {
        (self.0, self.1, self.2.as_bytes()).cmp(&(other.0, other.1, other.2.as_bytes()))
    }
}

impl PartialOrd for Hlc {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// -1, 0 or 1, as the web's `compareHlc`.
pub fn compare_hlc(a: &Hlc, b: &Hlc) -> i32 {
    match a.cmp(b) {
        Ordering::Less => -1,
        Ordering::Equal => 0,
        Ordering::Greater => 1,
    }
}

/// A local event: stamped after `last` (this device's previous stamp, or none) at corrected time `wall`.
pub fn hlc_tick(last: Option<&Hlc>, wall: i64, device: &str) -> Hlc {
    match last {
        Some(l) if wall <= l.0 => Hlc(l.0, l.1 + 1, device.to_string()),
        _ => Hlc(wall, 0, device.to_string()),
    }
}

/// A remote stamp seen: this device's clock moves past it, so its next edit orders after what it has seen.
pub fn hlc_recv(last: Option<&Hlc>, remote: &Hlc, wall: i64, device: &str) -> Hlc {
    let lw = last.map(|l| l.0);
    let w = wall.max(lw.unwrap_or(i64::MIN)).max(remote.0);
    let c = match last {
        Some(l) if w == l.0 && w == remote.0 => l.1.max(remote.1) + 1,
        Some(l) if w == l.0 => l.1 + 1,
        _ if w == remote.0 => remote.1 + 1,
        _ => 0,
    };
    Hlc(w, c, device.to_string())
}

/// How far past the server's own stamp (`serverAt` of the log row or slot that carried it) an HLC may be.
pub const MAX_FUTURE_MS: i64 = 10 * 60 * 1000;

/// A stamp from the future: its wall is more than 10 minutes after the `serverAt` of the row that carried it. The op is
/// skipped, not clamped: every reader sees the same `serverAt`, so all of them skip it alike.
pub fn from_the_future(at: &Hlc, server_at: i64) -> bool {
    at.0 > server_at + MAX_FUTURE_MS
}

/// One exchange with the server: this computer's clock when the request went out and when the answer came back, and the
/// answer's `X-Stash-Server-Time`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClockSample {
    pub sent: i64,
    pub received: i64,
    pub server_time: i64,
}

/// How many of the newest samples the offset looks at.
pub const OFFSET_SAMPLES: usize = 5;

/// `serverTime − localTime`, smoothed: for each of the newest 5 samples, `serverTime − floor((sent + received) / 2)`; the
/// offset is the lower median of those. No samples: 0. `wall = local + offset`.
pub fn clock_offset(samples: &[ClockSample]) -> i64 {
    let from = samples.len().saturating_sub(OFFSET_SAMPLES);
    let mut xs: Vec<i64> = samples[from..].iter().map(|s| s.server_time - (s.sent + s.received).div_euclid(2)).collect();
    if xs.is_empty() {
        return 0;
    }
    xs.sort_unstable();
    xs[(xs.len() - 1) >> 1]
}
