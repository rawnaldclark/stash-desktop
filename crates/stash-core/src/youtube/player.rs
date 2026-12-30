//! Where a YouTube video's sound plays from.
//!
//! YouTube's apps are asked in turn (the one that last gave a stream first) until one names a file of sound by a plain
//! address that also gives the file's last byte: an app can answer with addresses that play a megabyte (a minute) and
//! then refuse, or send nothing more, and only asking for the end tells. YouTube does that to some visitors, by the id it
//! gave them: the app asked first is asked once more as someone new. Scrambled addresses (the web's) are never taken: unscrambling them
//! is a moving target that Stash leaves alone, as Stash for Android does (`InnerTubeClient.playerForAudio`,
//! `PreviewUrlExtractor`, `AudioUrlTailProbe`).

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::innertube::{AFTER_BOT_CHECK, BOT_CHECK, Client, InnerTube, PLAYERS, trouble};
use super::parse::video_id;
use crate::addons::{AddonError, Code, Delivery, StreamInfo, Tier};
use crate::identity::clean_text;

/// How long the end of a file is waited for.
const PROBE: Duration = Duration::from_secs(4);
/// How long a visitor id got in place of one whose streams YouTube cut is kept, whatever YouTube does then: where it cuts
/// everyone's (a network it does not trust), a new id for each song would change nothing.
const SAME_VISITOR: Duration = Duration::from_secs(30 * 60);
/// The longest address taken.
const URL_CAP: usize = 4_096;
/// Lossy at 256 kbps or more is the higher tier.
const HIGH_BITRATE: u64 = 256_000;

/// One file of sound a player answer names.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Format {
    pub url: String,
    pub codec: &'static str,
    pub container: &'static str,
    pub bitrate: u64,
    pub sample_rate: Option<u32>,
    pub length: Option<u64>,
    pub duration_ms: Option<u64>,
}

fn number(value: Option<&Value>) -> Option<u64> {
    match value? {
        Value::String(s) => s.parse().ok(),
        Value::Number(n) => n.as_u64(),
        _ => None,
    }
}

/// The best file of sound in a player answer: sound only, named by a plain https address, the song as it was made
/// (no levelled-out or dubbed version); Opus at the highest bitrate, else whatever has the highest. A file to keep
/// (`keep`) is MP4 (AAC) before Opus: a file that can be tagged, and that every player opens.
pub(crate) fn pick(answer: &Value, keep: bool) -> Option<Format> {
    let formats = answer
        .pointer("/streamingData/adaptiveFormats")?
        .as_array()?;
    let mut best: Option<(bool, Format)> = None;
    for format in formats {
        let Some(mime) = format.get("mimeType").and_then(Value::as_str) else {
            continue;
        };
        let Some(url) = format.get("url").and_then(Value::as_str) else {
            continue;
        };
        // https (or this computer, for a test's server), and no sign-in inside it.
        let plain = mime.starts_with("audio/")
            && url.len() <= URL_CAP
            && crate::addons::checked_url(url, "the stream").is_ok()
            && format.get("isDrc").and_then(Value::as_bool) != Some(true)
            && format
                .pointer("/audioTrack/audioIsDefault")
                .and_then(Value::as_bool)
                != Some(false);
        if !plain {
            continue;
        }
        let opus = mime.contains("opus");
        let first = if keep {
            !opus && mime.starts_with("audio/mp4")
        } else {
            opus
        };
        let found = Format {
            url: url.to_string(),
            codec: if opus {
                "opus"
            } else if mime.contains("mp4a") {
                "aac"
            } else {
                "other"
            },
            container: if mime.starts_with("audio/webm") {
                "webm"
            } else {
                "mp4"
            },
            bitrate: number(format.get("bitrate")).unwrap_or(0),
            sample_rate: number(format.get("audioSampleRate")).and_then(|n| u32::try_from(n).ok()),
            length: number(format.get("contentLength")),
            duration_ms: number(format.get("approxDurationMs")),
        };
        let better = best
            .as_ref()
            .is_none_or(|(was_first, was)| (first, found.bitrate) > (*was_first, was.bitrate));
        if better {
            best = Some((first, found));
        }
    }
    best.map(|(_, format)| format)
}

/// What a player answer says of the video, when it gives no stream.
#[derive(Debug, PartialEq)]
pub(crate) enum Refusal {
    /// YouTube asks whether the listener is a bot: it is left alone for a while.
    BotCheck,
    /// The video is gone, or private.
    Gone(String),
    /// This app may not play it (its age, its country, its label), in YouTube's words.
    NotHere(String),
}

/// Why a player answer gives no stream; nothing when it is playable.
pub(crate) fn refusal(answer: &Value) -> Option<Refusal> {
    let status = answer
        .pointer("/playabilityStatus/status")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if status == "OK" {
        return None;
    }
    let reason = answer
        .pointer("/playabilityStatus/reason")
        .and_then(Value::as_str)
        .map(|said| clean_text(said, 200))
        .unwrap_or_default();
    let lower = reason.to_lowercase();
    // "Sign in to confirm you're not a bot" is the check; "Sign in to confirm your age" is not.
    let bot_check = lower.contains("not a bot")
        || [
            "confirm you\u{2019}re not",
            "confirm you're not",
            "confirm youre not",
        ]
        .iter()
        .any(|said| lower.contains(said));
    Some(if bot_check {
        Refusal::BotCheck
    } else if status == "ERROR" {
        Refusal::Gone(reason)
    } else {
        Refusal::NotHere(reason)
    })
}

/// When the address stops working, from its own `expire=` (seconds), in milliseconds.
fn expiry(url: &str) -> Option<i64> {
    let url = url::Url::parse(url).ok()?;
    let (_, at) = url.query_pairs().find(|(name, _)| name == "expire")?;
    at.parse::<i64>().ok()?.checked_mul(1_000)
}

/// The line to YouTube's player, and which app last gave a stream (of those with Opus: a song only another has must not
/// turn the next ones into AAC).
pub(crate) struct Players {
    winner: AtomicUsize,
    prober: ureq::Agent,
    /// When the visitor id was last let go because a stream was cut.
    new_visitor: Mutex<Option<Instant>>,
}

impl Default for Players {
    fn default() -> Self {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(PROBE))
            .http_status_as_error(false)
            .build();
        Self {
            winner: AtomicUsize::new(0),
            prober: config.into(),
            new_visitor: Mutex::default(),
        }
    }
}

impl Players {
    /// Whether the file at `url` gives its last byte. No is a plain refusal, or no answer at all from a file whose first
    /// byte comes at once: a cut file's rest is refused, or its connection stays open and silent. A file of unknown
    /// length, a slow line (its first byte does not come either) or a broken one passes, and the engine finds out.
    fn gives_its_end(&self, format: &Format) -> bool {
        let Some(length) = format.length.filter(|length| *length > 0) else {
            return true;
        };
        let ask = |range: String| self.prober.get(&format.url).header("Range", range).call();
        match ask(format!("bytes={}-", length - 1)) {
            Ok(answer) => !matches!(answer.status().as_u16(), 401 | 403 | 410),
            Err(ureq::Error::Timeout(_)) => {
                !ask("bytes=0-0".to_string()).is_ok_and(|answer| answer.status().is_success())
            }
            Err(_) => true,
        }
    }

    /// Lets go of the visitor id, one of a visitor whose streams YouTube cuts, so that the next question is a new
    /// visitor's. False when that was done a short while ago already.
    pub(crate) fn as_someone_new(&self, line: &InnerTube) -> bool {
        let mut last = self.new_visitor.lock().unwrap();
        if last.is_some_and(|at| at.elapsed() < SAME_VISITOR) {
            return false;
        }
        *last = Some(Instant::now());
        line.forget_visitor();
        true
    }

    /// Where the video `id` plays from; or (`keep`) the file of it to keep.
    pub(crate) fn stream(
        &self,
        line: &InnerTube,
        id: &str,
        keep: bool,
    ) -> Result<StreamInfo, AddonError> {
        let Some(id) = video_id(id) else {
            return Err(trouble(Code::NotFound, "that is not a YouTube video"));
        };
        let first = self.winner.load(Ordering::Relaxed) % PLAYERS.len();
        let mut order: std::collections::VecDeque<usize> = std::iter::once(first)
            .chain((0..PLAYERS.len()).filter(|n| *n != first))
            .collect();
        // What is said when no app gives a stream: the video's own trouble before the line's.
        let mut not_here: Option<String> = None;
        let mut failed: Option<AddonError> = None;
        // How many apps asked whether the listener is a bot. One app asking is that app's trouble (the next is
        // tried); all of them asking is YouTube's word on this visitor, and it is left alone for a while.
        let mut bot_checks = 0;
        // An app named a file that stops after its start.
        let mut cut = false;
        while let Some(n) = order.pop_front() {
            let client: &Client = &PLAYERS[n];
            let answer = match line.call(
                client,
                "player",
                json!({ "videoId": id, "contentCheckOk": true, "racyCheckOk": true }),
            ) {
                Ok(answer) => answer,
                // Left alone, or out of reach: the next app would hear the same.
                Err(e) if matches!(e.code, Code::RateLimited | Code::Network) => return Err(e),
                Err(e) => {
                    failed = Some(e);
                    continue;
                }
            };
            match refusal(&answer) {
                Some(Refusal::BotCheck) => {
                    bot_checks += 1;
                    continue;
                }
                Some(Refusal::Gone(why)) => {
                    return Err(trouble(
                        Code::NotFound,
                        said("the video is no longer on YouTube", &why),
                    ));
                }
                Some(Refusal::NotHere(why)) => {
                    not_here.get_or_insert(why);
                    continue;
                }
                None => {}
            }
            let Some(format) = pick(&answer, keep) else {
                continue;
            };
            if !self.gives_its_end(&format) {
                cut = true;
                // The app that serves most visitors whole files, with Opus: it may well serve the next one.
                if n == first && self.as_someone_new(line) {
                    order.push_front(n);
                }
                continue;
            }
            if client.opus {
                self.winner.store(n, Ordering::Relaxed);
            }
            return Ok(StreamInfo {
                expires_at: expiry(&format.url),
                url: format.url,
                manifest: Delivery::None,
                tier: if format.bitrate >= HIGH_BITRATE {
                    Tier::High
                } else {
                    Tier::Low
                },
                codec: Some(format.codec.to_string()),
                container: Some(format.container.to_string()),
                bit_depth: None,
                sample_rate: format.sample_rate,
                bitrate: Some(format.bitrate).filter(|rate| *rate > 0),
                duration_ms: format.duration_ms,
                encrypted: None,
                quota: None,
            });
        }
        // No app gave a stream, and none said why the video would not play: it may be this visitor YouTube won't serve
        // (it has refused some by their id, whatever the video). The id would be kept for good, so it is let go: the next
        // song is asked for as someone new.
        if not_here.is_none() && !cut {
            line.forget_visitor();
        }
        if bot_checks == PLAYERS.len() {
            line.quiet_for(AFTER_BOT_CHECK, BOT_CHECK);
            return Err(AddonError {
                retry_after: Some(AFTER_BOT_CHECK.as_secs() as u32),
                ..trouble(
                    Code::RateLimited,
                    format!("{BOT_CHECK}: it is left alone for a few minutes"),
                )
            });
        }
        Err(match (not_here, failed) {
            (Some(why), _) => trouble(
                Code::RegionUnavailable,
                said("YouTube does not play this video without signing in", &why),
            ),
            (None, Some(e)) => e,
            (None, None) if cut => trouble(
                Code::Unavailable,
                "YouTube gives only the first minute of this song at the moment",
            ),
            (None, None) => trouble(
                Code::Unavailable,
                "YouTube gave no address its sound plays from",
            ),
        })
    }
}

/// Stash's words, with YouTube's own after them when it gave any.
fn said(words: &str, youtube: &str) -> String {
    if youtube.is_empty() {
        words.to_string()
    } else {
        format!("{words} (“{youtube}”)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn format(mime: &str, bitrate: u64, url: Option<&str>) -> Value {
        let mut format = json!({ "mimeType": mime, "bitrate": bitrate, "contentLength": "1000", "audioSampleRate": "48000", "approxDurationMs": "200000" });
        if let Some(url) = url {
            format["url"] = json!(url);
        }
        format
    }

    #[test]
    fn the_best_plain_sound_is_picked() {
        let opus = "audio/webm; codecs=\"opus\"";
        // Scrambled (no plain address), not https, levelled out, dubbed: never taken.
        let mut levelled = format(opus, 162_000, Some("https://v.example/drc"));
        levelled["isDrc"] = json!(true);
        let mut dubbed = format(opus, 163_000, Some("https://v.example/dub"));
        dubbed["audioTrack"] = json!({ "audioIsDefault": false });
        let answer = json!({ "streamingData": { "adaptiveFormats": [
            format("video/mp4; codecs=\"avc1\"", 900_000, Some("https://v.example/video")),
            format("audio/mp4; codecs=\"mp4a.40.2\"", 130_000, Some("https://v.example/aac")),
            format(opus, 70_000, Some("https://v.example/opus-low")),
            format(opus, 128_000, Some("https://v.example/opus")),
            format(opus, 160_000, None),
            format(opus, 161_000, Some("http://v.example/plain")),
            levelled,
            dubbed,
        ] } });
        let best = pick(&answer, false).unwrap();
        assert_eq!(
            (best.url.as_str(), best.codec, best.container, best.bitrate),
            ("https://v.example/opus", "opus", "webm", 128_000)
        );
        // A file to keep is the MP4.
        let kept = pick(&answer, true).unwrap();
        assert_eq!(
            (kept.url.as_str(), kept.codec, kept.container),
            ("https://v.example/aac", "aac", "mp4")
        );
        assert_eq!(
            (best.sample_rate, best.length, best.duration_ms),
            (Some(48_000), Some(1_000), Some(200_000))
        );

        // Without Opus, the highest of the rest.
        let answer = json!({ "streamingData": { "adaptiveFormats": [
            format("audio/mp4; codecs=\"mp4a.40.5\"", 50_000, Some("https://v.example/low")),
            format("audio/mp4; codecs=\"mp4a.40.2\"", 130_000, Some("https://v.example/aac")),
        ] } });
        let best = pick(&answer, false).unwrap();
        assert_eq!(
            (best.url.as_str(), best.codec, best.container),
            ("https://v.example/aac", "aac", "mp4")
        );
        assert_eq!(pick(&json!({ "streamingData": {} }), false), None);
    }

    #[test]
    fn a_refusal_is_told_by_what_youtube_says() {
        let says = |status: &str, reason: &str| {
            refusal(&json!({ "playabilityStatus": { "status": status, "reason": reason } }))
        };
        assert_eq!(says("OK", ""), None);
        assert_eq!(
            says("LOGIN_REQUIRED", "Sign in to confirm you’re not a bot"),
            Some(Refusal::BotCheck)
        );
        assert_eq!(
            says("LOGIN_REQUIRED", "Sign in to confirm your age"),
            Some(Refusal::NotHere("Sign in to confirm your age".to_string()))
        );
        assert_eq!(
            says("ERROR", "This video is unavailable"),
            Some(Refusal::Gone("This video is unavailable".to_string()))
        );
        assert_eq!(
            says("UNPLAYABLE", "The page needs to be reloaded."),
            Some(Refusal::NotHere(
                "The page needs to be reloaded.".to_string()
            ))
        );
        assert_eq!(refusal(&json!({})), Some(Refusal::NotHere(String::new())));
    }

    #[test]
    fn an_address_says_when_it_ends() {
        assert_eq!(
            expiry("https://r1.example/videoplayback?expire=1794900000&itag=251"),
            Some(1_794_900_000_000)
        );
        assert_eq!(expiry("https://r1.example/videoplayback?itag=251"), None);
    }

    /// What YouTube's apps give of a song today, to visitors it has not met: `STASH_TRY_VIDEO` names the video (a song of
    /// two minutes or more), `STASH_TRY_VISITORS` how many visitors (8). Prints a line for each, and no address.
    /// `cargo test -p stash-core --lib what_each_app_gives -- --ignored --nocapture`
    #[test]
    #[ignore = "asks the real YouTube"]
    fn what_each_app_gives_of_a_song_past_its_first_megabyte() {
        use std::io::Read;
        const MEGABYTE: u64 = 1024 * 1024;
        let video = std::env::var("STASH_TRY_VIDEO").unwrap_or_else(|_| "dQw4w9WgXcQ".into());
        let visitors: usize = std::env::var("STASH_TRY_VISITORS").ok().and_then(|n| n.parse().ok()).unwrap_or(8);
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_per_read(Some(Duration::from_secs(8)))
            .http_status_as_error(false)
            .build()
            .into();
        for visitor in 1..=visitors {
            let line = InnerTube::default();
            for client in &PLAYERS[..if visitor == 1 { PLAYERS.len() } else { 2 }] {
                let name = client.name();
                let more = json!({ "videoId": video, "contentCheckOk": true, "racyCheckOk": true });
                let said = line.call(client, "player", more).map(|a| (refusal(&a), pick(&a, false)));
                let format = match said {
                    Ok((None, Some(format))) => format,
                    Ok((refused, _)) => {
                        println!("visitor {visitor}, {name}: no stream ({refused:?})");
                        continue;
                    }
                    Err(e) => {
                        println!("visitor {visitor}, {name}: {}", e.in_words());
                        continue;
                    }
                };
                let length = format.length.unwrap_or(0);
                let byte = |at: u64| {
                    let asked = agent.get(&format.url).header("Range", format!("bytes={at}-{at}")).call();
                    match asked {
                        Ok(answer) => answer.status().as_u16().to_string(),
                        Err(ureq::Error::Timeout(_)) => "silent".into(),
                        Err(_) => "broken".into(),
                    }
                };
                let bytes = [0, MEGABYTE - 1, MEGABYTE, length / 2, length.saturating_sub(1)].map(byte);
                // Read through, as the relay reads it.
                let mut came = 0u64;
                let how = match agent.get(&format.url).header("Range", "bytes=0-").call() {
                    Ok(answer) => {
                        let mut body = answer.into_body().into_reader();
                        let mut buffer = [0u8; 64 * 1024];
                        loop {
                            match body.read(&mut buffer) {
                                Ok(0) => break if came == length { "whole" } else { "ended early" },
                                Ok(n) => came += n as u64,
                                Err(e) if e.to_string().contains("timeout") => break "went silent",
                                Err(_) => break "broke off",
                            }
                        }
                    }
                    Err(_) => "not opened",
                };
                println!(
                    "visitor {visitor}, {name}: {} {} kbps, {length} bytes; first {}, last of the first megabyte {}, next {}, middle {}, last {}; read through: {came} bytes, {how}; believed: {}",
                    format.codec,
                    format.bitrate / 1000,
                    bytes[0],
                    bytes[1],
                    bytes[2],
                    bytes[3],
                    bytes[4],
                    Players::default().gives_its_end(&format)
                );
                std::thread::sleep(Duration::from_secs(1));
            }
        }
    }
}
