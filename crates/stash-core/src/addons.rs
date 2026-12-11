//! Add-ons: where music comes from. Stash desktop ships with none; the listener adds each one from a link.
//!
//! An add-on is an HTTP server described by a manifest (Stash Add-ons v1). The core is the host: it reads the
//! manifest, asks only for what the manifest lists, checks every answer before using it, and treats every URL an
//! add-on names as untrusted. Nothing an add-on sends is run: it is data.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use url::Url;

use crate::reach::{self, Reach};

mod album;
pub use album::{ALBUM_TRACKS_CAP, AlbumPage, AlbumTrack};

/// The longest URL an add-on may name.
const URL_CAP: usize = 16_384;
/// The largest answer read from an add-on's API (not its media).
const BODY_CAP: u64 = 2 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(15);
/// How long an Eclipse add-on's stream is waited for.
const ECLIPSE_STREAM_TIMEOUT: Duration = Duration::from_secs(45);
/// How long finding the add-on's server by its name, and then connecting to it, may take (together, less than
/// [`TIMEOUT`]).
const RESOLVE_TIMEOUT: Duration = Duration::from_secs(5);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);
/// How long a connection to an add-on's server is kept for the next request.
const IDLE_KEPT: Duration = Duration::from_secs(90);
/// How long a stream answer is kept at most (and when it names no expiry).
pub const ANSWER_KEPT: Duration = Duration::from_secs(30 * 60);
/// How much sooner than its expiry an answer is let go (the link must still last while it is played).
const ANSWER_MARGIN: Duration = Duration::from_secs(60);
/// How long an answer is kept at most when the song's length is not known.
const ANSWER_KEPT_UNKNOWN_LENGTH: Duration = Duration::from_secs(10 * 60);
/// How many answers are kept at most (the soonest to expire go first).
const MOST_ANSWERS: usize = 256;

/// A quality tier, lowest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tier {
    /// Lossy below 256 kbps.
    Low,
    /// Lossy at 256 kbps or more.
    High,
    /// Lossless up to 16-bit / 48 kHz.
    Lossless,
    /// Lossless above that.
    Hires,
}

impl Tier {
    pub fn as_str(self) -> &'static str {
        match self {
            Tier::Low => "low",
            Tier::High => "high",
            Tier::Lossless => "lossless",
            Tier::Hires => "hires",
        }
    }
}

/// How a stream is delivered: one file, or a DASH or HLS manifest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Delivery {
    None,
    Dash,
    Hls,
}

impl Delivery {
    pub fn as_str(self) -> &'static str {
        match self {
            Delivery::None => "none",
            Delivery::Dash => "dash",
            Delivery::Hls => "hls",
        }
    }
}

/// Which way an add-on speaks: Stash's own contract, or the looser one of Eclipse and its family, which
/// [`crate::eclipse`] reads into the same shapes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Dialect {
    #[default]
    V1,
    Eclipse,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Manifest {
    pub stash: u32,
    pub id: String,
    pub name: String,
    pub version: String,
    pub kind: String,
    #[serde(default)]
    pub description: Option<String>,
    pub resources: Vec<String>,
    /// The three below are the host's own notes on an Eclipse add-on, kept with the manifest; an add-on does not
    /// set them.
    #[serde(default)]
    pub dialect: Dialect,
    /// The add-on finds a song only by its ISRC.
    #[serde(default)]
    pub resolve_by_isrc: bool,
    /// The add-on's own word for the quality to ask for.
    #[serde(default)]
    pub quality: Option<String>,
    /// An Eclipse add-on that says its songs are not to be saved (`allowDownloads` set to nothing).
    #[serde(default)]
    pub no_downloads: bool,
    /// The defaults of the settings an Eclipse add-on declares, sent back with every request as Eclipse and
    /// BitChord send them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sent: Vec<(String, String)>,
    /// Where the add-on's link is, noted by the host when it was added: as near as the add-on may send Stash (see
    /// [`crate::reach`]). None for one added before this was noted.
    #[serde(default)]
    pub reach: Option<Reach>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Track {
    pub id: String,
    pub title: String,
    pub artist: String,
    #[serde(default)]
    pub album: Option<String>,
    #[serde(default)]
    pub duration_ms: Option<u64>,
    #[serde(default)]
    pub isrc: Option<String>,
    #[serde(default)]
    pub explicit: Option<bool>,
    #[serde(default)]
    pub max_tier: Option<Tier>,
    /// Its covers, as the add-on lists them.
    #[serde(default)]
    pub artwork: Vec<Artwork>,
}

/// A cover an add-on names.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Artwork {
    pub url: String,
}

impl Track {
    /// The first of its covers whose address keeps the URL rule (https, no oddities).
    pub fn art(&self) -> Option<&str> {
        self.artwork
            .iter()
            .map(|a| a.url.as_str())
            .find(|url| url.len() <= 2_048 && checked_url(url, "the cover").is_ok())
    }
}

/// A song the host knows, as it asks an add-on for it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Wanted {
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    /// The recording's own length. Left out when the host cannot vouch for it.
    pub duration_ms: Option<u64>,
    pub isrc: Option<String>,
    pub explicit: Option<bool>,
}

#[derive(Deserialize)]
struct ResolveResponse {
    item: Option<Track>,
}

#[derive(Deserialize)]
struct SearchResponse {
    tracks: Vec<Track>,
}

/// What a stream request accepts.
#[derive(Debug, Clone)]
pub struct StreamRequest {
    /// The highest tier wanted.
    pub tier: Tier,
    /// The lowest tier accepted.
    pub min_tier: Tier,
    /// The deliveries the engine can play.
    pub deliveries: Vec<Delivery>,
}

impl Default for StreamRequest {
    /// The best there is, in any delivery mpv plays.
    fn default() -> Self {
        Self {
            tier: Tier::Hires,
            min_tier: Tier::Low,
            deliveries: vec![Delivery::None, Delivery::Dash, Delivery::Hls],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamInfo {
    pub url: String,
    pub manifest: Delivery,
    pub tier: Tier,
    #[serde(default)]
    pub codec: Option<String>,
    #[serde(default)]
    pub container: Option<String>,
    #[serde(default)]
    pub bit_depth: Option<u32>,
    #[serde(default)]
    pub sample_rate: Option<u32>,
    #[serde(default)]
    pub bitrate: Option<u64>,
    #[serde(default)]
    pub duration_ms: Option<u64>,
    #[serde(default)]
    pub expires_at: Option<i64>,
    #[serde(default)]
    pub encrypted: Option<bool>,
    /// What is left of the listener's allowance after this answer, when the add-on counts one.
    #[serde(default)]
    pub quota: Option<Allowance>,
}

/// An add-on's daily allowance (contract `quota`): how much of it is used, of how much (`None`: no limit), and when it
/// is there again (seconds).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Allowance {
    pub used: u64,
    #[serde(default)]
    pub limit: Option<u64>,
    pub resets_at: i64,
    #[serde(default)]
    pub label: Option<String>,
}

/// Stash's own signature on what one of Stash's own add-ons counts against the listener's allowance (its streams, the
/// songs saved, the allowance itself), and what it said of that allowance (see [`crate::first_party`]). Only Stash's
/// own add-ons are signed: never one the listener added.
pub trait Signer: Send + Sync {
    /// The headers that sign a request about `what`: a track's id exactly as it is sent, or `quota`.
    fn headers(&self, what: &str) -> Vec<(&'static str, String)>;
    /// The add-on's clock, from a refusal that gave it: signatures are made at its time from then on.
    fn clock_from(&self, server_secs: i64);
    /// What the add-on said of the allowance, with an answer or a refusal.
    fn allowance(&self, told: &Allowance);
    /// While the allowance is spent, how many seconds until it is there again: the add-on is not asked meanwhile.
    fn spent_for(&self) -> Option<u32>;
    /// The add-on refused Stash's access token: the link may have changed.
    fn refused(&self);
}

/// Why a call to an add-on did not give an answer. The first eight are the add-on's own words (its `error.code`);
/// the last three are the host's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    BadRequest,
    Unauthorized,
    NotFound,
    QualityUnavailable,
    RegionUnavailable,
    RateLimited,
    QuotaExceeded,
    Unavailable,
    Timeout,
    Network,
    /// The add-on answered, but not with what the contract allows.
    InvalidResponse,
    /// The host will not use this add-on, and the message says why in the listener's words.
    Refused,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("add-on: {code:?}: {message}")]
pub struct AddonError {
    pub code: Code,
    pub message: String,
    /// How long the add-on asked to be left alone, in seconds.
    pub retry_after: Option<u32>,
    /// Who failed, when it was no add-on but a source built into Stash ("YouTube"): its message is then in the
    /// listener's words already.
    pub who: Option<&'static str>,
}

impl Code {
    /// The code in the contract's spelling; the host's own three in the same style.
    pub fn as_str(self) -> &'static str {
        match self {
            Code::BadRequest => "bad_request",
            Code::Unauthorized => "unauthorized",
            Code::NotFound => "not_found",
            Code::QualityUnavailable => "quality_unavailable",
            Code::RegionUnavailable => "region_unavailable",
            Code::RateLimited => "rate_limited",
            Code::QuotaExceeded => "quota_exceeded",
            Code::Unavailable => "unavailable",
            Code::Timeout => "timeout",
            Code::Network => "network",
            Code::InvalidResponse => "invalid_response",
            Code::Refused => "refused",
        }
    }
}

impl AddonError {
    /// The failure in a listener's words.
    pub fn in_words(&self) -> String {
        if self.code == Code::Refused {
            return self.message.clone();
        }
        if let Some(who) = self.who {
            return self.built_in_words(who);
        }
        let what = match self.code {
            Code::BadRequest => "the add-on did not understand the request",
            Code::Unauthorized => "the add-on did not accept your key",
            Code::NotFound => "the add-on does not have it",
            Code::QualityUnavailable => {
                "the add-on does not have it in a quality that was asked for"
            }
            Code::RegionUnavailable => "the add-on cannot give it in your region",
            Code::RateLimited => "the add-on is being asked too often",
            Code::QuotaExceeded => "your allowance with the add-on is used up",
            Code::Unavailable => "the add-on is not working right now",
            Code::Timeout => "the add-on did not answer in time",
            Code::Network => "the add-on could not be reached",
            Code::InvalidResponse => {
                "the add-on answered with something the contract does not allow"
            }
            Code::Refused => "",
        };
        match self.code {
            // The host's own messages say what was wrong with the answer.
            Code::InvalidResponse | Code::BadRequest if !self.message.is_empty() => {
                format!("{what} ({})", self.message)
            }
            // An add-on's own words for why it does not have a song (often what the listener has to set right).
            Code::NotFound if !self.message.is_empty() && self.message != what => {
                format!("{what} (it says: “{}”)", self.message)
            }
            _ => what.to_string(),
        }
    }

    pub fn host(code: Code, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            retry_after: None,
            who: None,
        }
    }

    /// The failure of a source built into Stash: its own words when it gave any, else the usual ones with its name.
    fn built_in_words(&self, who: &str) -> String {
        if !self.message.is_empty() {
            return self.message.clone();
        }
        match self.code {
            Code::NotFound => format!("{who} does not have it"),
            Code::QualityUnavailable | Code::RegionUnavailable => {
                format!("{who} cannot play it here")
            }
            Code::RateLimited | Code::QuotaExceeded => format!("{who} is being asked too often"),
            Code::Timeout => format!("{who} did not answer in time"),
            Code::Network => format!("{who} could not be reached"),
            Code::InvalidResponse => format!("{who}'s answer could not be read"),
            _ => format!("{who} is not working right now"),
        }
    }

    fn invalid(message: impl Into<String>) -> Self {
        Self::host(Code::InvalidResponse, message)
    }

    /// A miss for this song (try the next add-on), as opposed to trouble with the add-on itself.
    pub fn is_miss(&self) -> bool {
        matches!(
            self.code,
            Code::NotFound | Code::QualityUnavailable | Code::RegionUnavailable
        )
    }
}

type Result<T> = std::result::Result<T, AddonError>;

/// A source that is part of Stash itself (YouTube Music), asked the way an add-on is: the rest of the core then
/// deals with one kind of source.
pub trait BuiltIn: Send + Sync {
    /// Songs matching `query`, at most `limit`.
    fn search(&self, query: &str, limit: u32) -> Result<Vec<Track>>;
    /// Where its track `id` plays from: one plain file.
    fn stream(&self, id: &str) -> Result<StreamInfo>;
    /// The file of its track `id` to keep (when it offers `download`): what it plays, unless it says otherwise.
    fn download(&self, id: &str) -> Result<StreamInfo> {
        self.stream(id)
    }
}

/// The stream answers an add-on gave, kept until they expire: Android and the web player keep theirs the same way.
#[derive(Default)]
pub struct Answers {
    kept: std::sync::Mutex<std::collections::HashMap<String, (std::time::Instant, StreamInfo)>>,
}

impl Answers {
    /// What an answer is kept under: the track, and what was asked of it.
    fn key(id: &str, want: &StreamRequest) -> String {
        let deliveries: Vec<&str> = want.deliveries.iter().map(|d| d.as_str()).collect();
        format!(
            "{id:?}/{}/{}/{}",
            want.tier.as_str(),
            want.min_tier.as_str(),
            deliveries.join(",")
        )
    }

    /// The answer kept under `key`, when it is still good.
    fn get(&self, key: &str) -> Option<StreamInfo> {
        let mut kept = self.kept.lock().unwrap();
        match kept.get(key) {
            Some((until, info)) if *until > std::time::Instant::now() => Some(info.clone()),
            Some(_) => {
                kept.remove(key);
                None
            }
            None => None,
        }
    }

    /// How long `info` may be kept, as of `now_secs` (Unix seconds); `None` when it should not be kept at all.
    ///
    /// The link is used for the whole song (a DASH song's pieces and every seek ask it), so an answer is let go
    /// the song's length and 60 s before it expires (a song of unknown length is taken as ten minutes long): a replay then never starts on a link that dies a
    /// minute in. `expiresAt` is in Unix seconds (a value too large to be one is in milliseconds). An answer that
    /// names no expiry is kept [`ANSWER_KEPT`], or only [`ANSWER_KEPT_UNKNOWN_LENGTH`] when the song's length is not
    /// known either (the margin cannot be told then).
    fn life_of(info: &StreamInfo, now_secs: i64) -> Option<Duration> {
        // A length of nothing is no length (Stash's Tidal and Eclipse add-ons send none): the song is taken to be as
        // long as the cap says, and the margin is that and a minute.
        let song = info
            .duration_ms
            .filter(|ms| *ms > 0)
            .map(Duration::from_millis);
        let margin = song.unwrap_or(ANSWER_KEPT_UNKNOWN_LENGTH) + ANSWER_MARGIN;
        let cap = if song.is_some() {
            ANSWER_KEPT
        } else {
            ANSWER_KEPT_UNKNOWN_LENGTH
        };
        let life = match info.expires_at {
            Some(at) => {
                let at = if at > 100_000_000_000 { at / 1000 } else { at };
                let left = Duration::from_secs(at.saturating_sub(now_secs).max(0) as u64);
                left.checked_sub(margin)?.min(cap)
            }
            None => cap,
        };
        (!life.is_zero()).then_some(life)
    }

    /// Keeps `info` under `key` for as long as [`Answers::life_of`] allows.
    fn put(&self, key: String, info: &StreamInfo) {
        let now_secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        if let Some(life) = Self::life_of(info, now_secs) {
            self.put_for(key, info, life);
        }
    }

    fn put_for(&self, key: String, info: &StreamInfo, life: Duration) {
        let now = std::time::Instant::now();
        let mut kept = self.kept.lock().unwrap();
        kept.retain(|_, (until, _)| *until > now);
        while kept.len() >= MOST_ANSWERS {
            let Some(soonest) = kept
                .iter()
                .min_by_key(|(_, (until, _))| *until)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            kept.remove(&soonest);
        }
        kept.insert(key, (now + life, info.clone()));
    }

    /// Lets go of every answer that named `url` (its link failed to play: the add-on is asked afresh next time).
    pub fn forget_url(&self, url: &str) {
        self.kept
            .lock()
            .unwrap()
            .retain(|_, (_, info)| info.url != url);
    }

    /// How many answers are kept.
    pub fn len(&self) -> usize {
        self.kept.lock().unwrap().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// An add-on the listener added, ready to be asked.
pub struct Addon {
    pub manifest: Manifest,
    link: String,
    base: String,
    /// As near as it may send Stash: every connection made for it, and every address it names, is held to this.
    reach: Reach,
    agent: ureq::Agent,
    /// Set for a source built into Stash: it is asked in place of a server.
    built_in: Option<std::sync::Arc<dyn BuiltIn>>,
    /// Set for one of Stash's own add-ons: what it counts is signed (see [`Addon::signed_by`]).
    signer: Option<std::sync::Arc<dyn Signer>>,
    /// The stream answers it gave, kept until they expire (see [`Answers`]).
    answers: std::sync::Arc<Answers>,
}

impl Addon {
    /// Reads the add-on at `link`, the URL of its `manifest.json`.
    ///
    /// The link must be https (plain http only on this computer, for development), and the manifest must be a v1
    /// server add-on with a well-formed id. Redirects are not followed: an add-on is the origin its link names.
    /// Where the link is (the internet, the listener's network, this computer) is noted now, and holds from then
    /// on: the add-on may send Stash no nearer.
    pub fn from_link(link: &str) -> Result<Self> {
        Self::read_link(link, config())
    }

    /// [`Addon::from_link`] for one of Stash's own add-ons (see [`Addon::signed_by`]): it is asked as Stash, which is
    /// what its add-ons serve.
    pub fn from_own_link(link: &str) -> Result<Self> {
        Self::read_link(link, config_as(crate::first_party::USER_AGENT))
    }

    fn read_link(link: &str, config: ureq::config::Config) -> Result<Self> {
        let (url, base) = base_of(link)?;
        // Each place in turn, farthest first, until one answers: there the add-on is (see `Guarded::only`). A place
        // where the name has no address is passed over at once; one where nothing answers, after its wait.
        let mut answered = None;
        let mut trouble: Option<AddonError> = None;
        for place in [Reach::Internet, Reach::Home, Reach::Here] {
            match get_json::<serde_json::Value>(
                &reach::Guarded::only(place, config.clone()),
                url.as_str(),
            ) {
                Ok(given) => {
                    answered = Some((given, place));
                    break;
                }
                Err(e) if e.message == NONE_THERE => {}
                Err(e) if matches!(e.code, Code::Network | Code::Timeout) => {
                    trouble.get_or_insert(e);
                }
                Err(e) => return Err(e),
            }
        }
        let Some((mut given, reach)) = answered else {
            return Err(trouble.unwrap_or_else(|| AddonError::host(Code::Network, "")));
        };
        // The host's own notes are not an add-on's to set, nor to break by a field of the same name.
        if let Some(fields) = given.as_object_mut() {
            for note in [
                "dialect",
                "resolve_by_isrc",
                "quality",
                "no_downloads",
                "sent",
                "reach",
            ] {
                fields.remove(note);
            }
        }
        let mut manifest = match given.get("stash").map(|v| v.as_u64()) {
            Some(Some(1)) => {
                let mut manifest: Manifest = serde_json::from_value(given).map_err(|e| {
                    AddonError::invalid(format!("the manifest is not what the contract says: {e}"))
                })?;
                // The host's own notes are not an add-on's to set.
                (manifest.dialect, manifest.resolve_by_isrc, manifest.quality) =
                    (Dialect::V1, false, None);
                manifest.sent.clear();
                manifest
            }
            Some(Some(0)) => {
                return Err(AddonError::host(
                    Code::Refused,
                    "this add-on is made for Stash on the web, which Stash desktop cannot use yet",
                ));
            }
            Some(_) => {
                return Err(AddonError::host(
                    Code::Refused,
                    "this add-on needs a newer Stash",
                ));
            }
            // No `stash` at all: an add-on made for Eclipse and its family, read through the contract's mapping.
            None if crate::eclipse::is_manifest(&given) => crate::eclipse::manifest(&given)?,
            None => {
                return Err(AddonError::host(
                    Code::Refused,
                    "that address does not hold an add-on's manifest",
                ));
            }
        };
        check_manifest(&manifest)?;
        manifest.reach = Some(reach);
        Ok(Self {
            manifest,
            link: url.into(),
            base,
            reach,
            agent: agent(reach),
            built_in: None,
            signer: None,
            answers: Default::default(),
        })
    }

    /// An add-on added earlier, from the link and the manifest that were kept. Nothing is asked of the add-on, so
    /// it is there when the computer is offline; the link and the manifest are checked as when they were first read.
    pub fn from_stored(link: &str, manifest: &str) -> Result<Self> {
        let (url, base) = base_of(link)?;
        let manifest: Manifest = serde_json::from_str(manifest).map_err(|e| {
            AddonError::invalid(format!("the manifest that was kept cannot be read: {e}"))
        })?;
        check_manifest(&manifest)?;
        // One added before where it is was noted: by its address, or its name's form, alone.
        let reach = manifest
            .reach
            .unwrap_or_else(|| Reach::of_link_as_written(&url));
        Ok(Self {
            manifest,
            link: url.into(),
            base,
            reach,
            agent: agent(reach),
            built_in: None,
            signer: None,
            answers: Default::default(),
        })
    }

    /// The add-on as one of Stash's own (Stash's Tidal): what it counts against the listener's allowance (a stream, a
    /// song saved, the allowance itself) is signed by `signer`, and not asked for while the allowance is spent. It
    /// names itself to the add-on as Stash, which Stash's add-ons serve. Never for an add-on the listener added.
    pub fn signed_by(mut self, signer: std::sync::Arc<dyn Signer>) -> Self {
        self.agent = reach::Guarded::agent(self.reach, config_as(crate::first_party::USER_AGENT));
        self.signer = Some(signer);
        self
    }

    /// While the add-on's allowance is spent (one of Stash's own: see [`Addon::signed_by`]), the seconds until it is
    /// there again. It is not asked for songs meanwhile.
    pub fn spent_for(&self) -> Option<u32> {
        self.signer.as_ref().and_then(|s| s.spent_for())
    }

    /// The listener's allowance with the add-on (contract `quota`), asked now. Never counted.
    pub fn allowance(&self) -> Result<Allowance> {
        self.offers("quota")?;
        let told: Allowance = self.counted_json(&format!("{}/quota", self.base), "quota", false)?;
        if let Some(signer) = &self.signer {
            signer.allowance(&told);
        }
        Ok(told)
    }

    /// GETs `url`, a request the add-on counts (`counted`) or one about its allowance, for `what` (a track's id as
    /// sent, or `quota`). For one of Stash's own add-ons it is signed; signed again once at the add-on's own time when
    /// it says the clocks differ; not sent at all while the allowance is spent; and what it says of the allowance is
    /// kept. Any other add-on is asked as it always is.
    fn counted_json<T: serde::de::DeserializeOwned>(
        &self,
        url: &str,
        what: &str,
        counted: bool,
    ) -> Result<T> {
        let Some(signer) = &self.signer else {
            return get_json(&self.agent, url);
        };
        if counted && let Some(wait) = signer.spent_for() {
            return Err(AddonError {
                code: Code::QuotaExceeded,
                message: "today's allowance is used up".into(),
                retry_after: Some(wait),
                who: None,
            });
        }
        let ask = || fetch_with(&self.agent, url, None, &signer.headers(what));
        let mut fetched = ask()?;
        if fetched.status == 401 {
            match fetched.server_time {
                Some(at) => {
                    signer.clock_from(at);
                    fetched = ask()?;
                }
                None => signer.refused(),
            }
        }
        if let Some(told) = told_allowance(&fetched.body) {
            signer.allowance(&told);
        }
        decoded(fetched)
    }

    /// A source built into Stash, as an add-on of `reach`: it has no link, and `source` is asked in place of a
    /// server. Its manifest is checked like any other.
    pub fn built_in(
        manifest: Manifest,
        source: std::sync::Arc<dyn BuiltIn>,
        reach: Reach,
    ) -> Result<Self> {
        check_manifest(&manifest)?;
        Ok(Self {
            manifest,
            link: String::new(),
            base: String::new(),
            reach,
            agent: agent(reach),
            built_in: Some(source),
            signer: None,
            answers: Default::default(),
        })
    }

    /// Whether it is part of Stash itself, not an add-on the listener added.
    pub fn is_built_in(&self) -> bool {
        self.built_in.is_some()
    }

    /// Where its link is: as near as it may send Stash.
    pub fn reach(&self) -> Reach {
        self.reach
    }

    /// `url`, an address the add-on named, if the add-on may send Stash there by what is written in it.
    fn within_reach(&self, url: &str) -> Result<()> {
        let url = Url::parse(url).map_err(|e| AddonError::invalid(e.to_string()))?;
        reach::as_written(&url, self.reach)
            .map_err(|refused| self.hinted(AddonError::host(Code::Refused, refused.to_string())))
    }

    /// A refusal for being nearer than the add-on may reach, told how to mend it when the add-on was added before
    /// Stash noted where add-ons are (it was then placed by its link alone, and may be nearer than that).
    fn hinted(&self, mut e: AddonError) -> AddonError {
        if self.manifest.reach.is_none()
            && e.code == Code::Refused
            && e.message.ends_with("may not send Stash there")
        {
            e.message.push_str(
                " (it was added before Stash noted where add-ons are: check it for a new version in Settings, Add-ons)",
            );
        }
        e
    }

    /// `track` without the covers whose address names a place the add-on may not send Stash.
    fn screened(&self, mut track: Track) -> Track {
        track.artwork.retain(|a| {
            Url::parse(&a.url).is_ok_and(|u| reach::as_written(&u, self.reach).is_ok())
        });
        track
    }

    /// The address of the manifest. It can carry the listener's own key: keep it, do not show it.
    pub fn link(&self) -> &str {
        &self.link
    }

    /// The manifest as JSON, for keeping.
    /// What changed from `kept` (the add-on as it was added) to this, the add-on as its link gives it now, in the
    /// listener's words: nothing when nothing they would care about changed. Refused when the link now holds another
    /// add-on (another id): that one is added as a new one, never in this one's place.
    pub fn changes_from(&self, kept: &Addon) -> Result<Vec<Change>> {
        let (was, now) = (&kept.manifest, &self.manifest);
        if was.id != now.id {
            return Err(AddonError::host(
                Code::Refused,
                format!(
                    "its link now holds another add-on ({}): add that one as a new add-on",
                    short(&now.id)
                ),
            ));
        }
        let mut changes = Vec::new();
        let mut said = |words: String, more: bool| changes.push(Change { words, more });
        if was.name != now.name {
            said(
                format!(
                    "It is called {} now (was {}).",
                    short(&now.name),
                    short(&was.name)
                ),
                false,
            );
        }
        if was.version != now.version {
            said(
                format!(
                    "Version {} (was {}).",
                    short(&now.version),
                    short(&was.version)
                ),
                false,
            );
        }
        if was.description != now.description {
            said(
                match now
                    .description
                    .as_deref()
                    .map(str::trim)
                    .filter(|d| !d.is_empty())
                {
                    Some(text) => format!(
                        "It describes itself now as \u{201c}{}\u{201d}.",
                        described(text)
                    ),
                    None => "It no longer describes itself.".into(),
                },
                false,
            );
        }
        let (before, after) = (kept.abilities(), self.abilities());
        let gained: Vec<&str> = after
            .iter()
            .filter(|a| !before.contains(a))
            .map(String::as_str)
            .collect();
        let lost: Vec<&str> = before
            .iter()
            .filter(|a| !after.contains(a))
            .map(String::as_str)
            .collect();
        if !gained.is_empty() {
            said(
                format!("It can now be asked for {}.", listed(&gained)),
                true,
            );
        }
        if !lost.is_empty() {
            said(
                format!("It can no longer be asked for {}.", listed(&lost)),
                false,
            );
        }
        if self.reach != kept.reach {
            let nearer = self.reach > kept.reach;
            let may = match self.reach {
                Reach::Here => ": it may send Stash to other programs on this computer",
                Reach::Home => ": it may send Stash to other devices on your network",
                Reach::Internet => "",
            };
            said(
                format!(
                    "It is {} now (was {}){}.",
                    self.reach.words(),
                    kept.reach.words(),
                    if nearer { may } else { "" }
                ),
                nearer,
            );
        }
        if was.dialect != now.dialect {
            said(
                match now.dialect {
                    Dialect::Eclipse => "It speaks Eclipse's add-on protocol now.",
                    _ => "It speaks Stash's own add-on contract now.",
                }
                .into(),
                false,
            );
        }
        Ok(changes)
    }

    /// What it may be asked for, in the listener's words.
    fn abilities(&self) -> Vec<String> {
        let mut abilities: Vec<String> = self
            .manifest
            .resources
            .iter()
            .filter(|r| r.as_str() != "download")
            .map(|r| ability(r))
            .collect();
        if self.offers_download() {
            abilities.push(ability("download"));
        }
        abilities
    }

    pub fn manifest_json(&self) -> String {
        serde_json::to_string(&self.manifest).unwrap_or_else(|_| "{}".into())
    }

    /// The server the add-on is on: the part of its link that is safe to show.
    pub fn host(&self) -> String {
        Url::parse(&self.link)
            .ok()
            .and_then(|u| u.host_str().map(str::to_string))
            .unwrap_or_default()
    }

    pub fn offers_resource(&self, resource: &str) -> bool {
        self.manifest.resources.iter().any(|r| r == resource)
    }

    /// Whether songs can be saved from it: an add-on that lists `download`, or one made for Eclipse (whose stream
    /// is the whole file) that does not say no.
    pub fn offers_download(&self) -> bool {
        match self.manifest.dialect {
            Dialect::Eclipse => self.offers_resource("stream") && !self.manifest.no_downloads,
            _ => self.offers_resource("download"),
        }
    }

    /// A file to keep of one of its tracks (contract section 4.5): one progressive file, the best it has within
    /// `want`'s tiers. An Eclipse add-on is asked for its stream, which is the whole file.
    pub fn download(&self, id: &str, want: &StreamRequest) -> Result<StreamInfo> {
        let info = self
            .download_as_given(id, want)
            .map_err(|e| self.hinted(e))?;
        self.within_reach(&info.url)?;
        Ok(info)
    }

    /// As [`Addon::download`], but a lossless stream in pieces (DASH) is accepted too, for a host that can put the
    /// pieces together into one file: a source whose lossless only comes that way (Stash's Tidal) then gives it, and
    /// its plain file (AAC) only when it has no lossless. One request either way.
    pub fn download_pieces_too(&self, id: &str, want: &StreamRequest) -> Result<StreamInfo> {
        let info = self
            .download_with(id, want, true)
            .map_err(|e| self.hinted(e))?;
        self.within_reach(&info.url)?;
        Ok(info)
    }

    fn download_as_given(&self, id: &str, want: &StreamRequest) -> Result<StreamInfo> {
        self.download_with(id, want, false)
    }

    fn download_with(&self, id: &str, want: &StreamRequest, pieces: bool) -> Result<StreamInfo> {
        let want = StreamRequest {
            deliveries: if pieces { vec![Delivery::None, Delivery::Dash] } else { vec![Delivery::None] },
            ..want.clone()
        };
        if self.manifest.dialect == Dialect::Eclipse {
            if !self.offers_download() {
                return Err(AddonError::host(
                    Code::NotFound,
                    format!("{} does not let its songs be saved", self.manifest.name),
                ));
            }
            return self.stream_fresh(id, &want);
        }
        self.offers("download")?;
        // A source built into Stash plays one whole plain file: that is the file to keep.
        if let Some(source) = &self.built_in {
            return source.download(id);
        }
        let mut url = Url::parse(&format!("{}/download/", self.base))
            .map_err(|e| AddonError::invalid(e.to_string()))?;
        url.path_segments_mut()
            .map_err(|_| AddonError::invalid("the add-on's address has no path"))?
            .pop_if_empty()
            .push(id);
        url.query_pairs_mut()
            .append_pair("tier", want.tier.as_str())
            .append_pair("minTier", want.min_tier.as_str())
            .append_pair("manifest", if pieces { "none,dash" } else { "none" });
        let info: StreamInfo = self.counted_json(url.as_str(), id, true)?;
        check_stream(&info, &want)?;
        Ok(info)
    }

    fn offers(&self, resource: &str) -> Result<()> {
        if self.manifest.resources.iter().any(|r| r == resource) {
            Ok(())
        } else {
            Err(AddonError::host(
                Code::NotFound,
                format!("{} does not offer {resource}", self.manifest.name),
            ))
        }
    }

    /// Tracks matching `query`, at most `limit` (1 to 200).
    pub fn search(&self, query: &str, limit: u32) -> Result<Vec<Track>> {
        let found = self
            .search_as_given(query, limit)
            .map_err(|e| self.hinted(e))?;
        Ok(found.into_iter().map(|t| self.screened(t)).collect())
    }

    fn search_as_given(&self, query: &str, limit: u32) -> Result<Vec<Track>> {
        self.offers("search")?;
        if let Some(source) = &self.built_in {
            let mut tracks = source.search(query, limit.clamp(1, 200))?;
            tracks.truncate(limit.clamp(1, 200) as usize);
            return Ok(tracks);
        }
        let mut url = Url::parse(&format!("{}/search", self.base))
            .map_err(|e| AddonError::invalid(e.to_string()))?;
        let q: String = query.chars().take(200).collect();
        if self.manifest.dialect == Dialect::Eclipse {
            // An Eclipse add-on is sent only what Eclipse sends: the search, and its own settings.
            url.query_pairs_mut().append_pair("q", &q);
            self.eclipse_settings(&mut url);
            if let Some(quality) = &self.manifest.quality {
                url.query_pairs_mut().append_pair("quality", quality);
            }
            let mut tracks = crate::eclipse::search(&self.eclipse_get(url.as_str())?)?;
            tracks.truncate(limit.clamp(1, 200) as usize);
            return Ok(tracks);
        }
        url.query_pairs_mut()
            .append_pair("q", &q)
            .append_pair("limit", &limit.clamp(1, 200).to_string());
        let response: SearchResponse = get_json(&self.agent, url.as_str())?;
        Ok(response.tracks)
    }

    /// The add-on's lyrics (contract section 4.6) for one of its own tracks (`id`), else for the song `wanted`.
    /// `None` when it has none. An add-on made for Eclipse is not asked: its lyrics are not part of what is read.
    pub fn lyrics(
        &self,
        id: Option<&str>,
        wanted: &Wanted,
    ) -> Result<Option<crate::lyrics::Lyrics>> {
        self.lyrics_as_given(id, wanted).map_err(|e| self.hinted(e))
    }

    fn lyrics_as_given(
        &self,
        id: Option<&str>,
        wanted: &Wanted,
    ) -> Result<Option<crate::lyrics::Lyrics>> {
        self.offers("lyrics")?;
        if self.manifest.dialect == Dialect::Eclipse {
            return Ok(None);
        }
        let mut url = Url::parse(&format!("{}/lyrics", self.base))
            .map_err(|e| AddonError::invalid(e.to_string()))?;
        {
            let mut query = url.query_pairs_mut();
            match id {
                Some(id) => {
                    query.append_pair("id", id);
                }
                None => {
                    query
                        .append_pair("title", &wanted.title)
                        .append_pair("artist", &wanted.artist);
                    if let Some(album) = &wanted.album {
                        query.append_pair("album", album);
                    }
                    if let Some(ms) = wanted.duration_ms {
                        query.append_pair("durationMs", &ms.to_string());
                    }
                    if let Some(isrc) = &wanted.isrc {
                        query.append_pair("isrc", isrc);
                    }
                }
            }
        }
        match get_json::<crate::lyrics::Lyrics>(&self.agent, url.as_str()) {
            Ok(found) => Ok(found.checked()),
            Err(e) if e.code == Code::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// The add-on's own track for a song the host knows, or `None` when it does not have that song. Which of its
    /// tracks is the same song is the add-on's to decide (the contract's rules); the host checks the two things it
    /// can: a track whose length is off by more than 8 s or 3 % is refused, and so is one the add-on says it cannot
    /// give at `min_tier`.
    pub fn resolve(&self, wanted: &Wanted, min_tier: Option<Tier>) -> Result<Option<Track>> {
        let found = self
            .resolve_as_given(wanted, min_tier)
            .map_err(|e| self.hinted(e))?;
        Ok(found.map(|t| self.screened(t)))
    }

    fn resolve_as_given(&self, wanted: &Wanted, min_tier: Option<Tier>) -> Result<Option<Track>> {
        self.offers("resolve")?;
        if self.manifest.dialect == Dialect::Eclipse {
            return self.eclipse_resolve(wanted);
        }
        let mut url = Url::parse(&format!("{}/resolve", self.base))
            .map_err(|e| AddonError::invalid(e.to_string()))?;
        {
            let mut query = url.query_pairs_mut();
            query
                .append_pair("title", &wanted.title)
                .append_pair("artist", &wanted.artist);
            if let Some(album) = &wanted.album {
                query.append_pair("album", album);
            }
            if let Some(ms) = wanted.duration_ms {
                query.append_pair("durationMs", &ms.to_string());
            }
            if let Some(isrc) = &wanted.isrc {
                query.append_pair("isrc", isrc);
            }
            if let Some(explicit) = wanted.explicit {
                query.append_pair("explicit", if explicit { "true" } else { "false" });
            }
            if let Some(tier) = min_tier {
                query.append_pair("minTier", tier.as_str());
            }
        }
        let response: ResolveResponse = get_json(&self.agent, url.as_str())?;
        let Some(item) = response.item else {
            return Ok(None);
        };
        checked_item(item, wanted, min_tier).map(Some)
    }

    /// An Eclipse add-on's answer to a request, or what its failure means.
    fn eclipse_get(&self, url: &str) -> Result<serde_json::Value> {
        let fetched = fetch(&self.agent, url)?;
        if !(200..300).contains(&fetched.status) {
            return Err(crate::eclipse::error(
                fetched.status,
                fetched.retry_after,
                fetched.www_authenticate.as_deref(),
                &fetched.body,
            ));
        }
        serde_json::from_str(&fetched.body)
            .map_err(|e| AddonError::invalid(format!("the answer is not JSON: {e}")))
    }

    /// Whether asking the add-on for `wanted` ([`Addon::resolve`]) sends it anything: one that finds songs only by
    /// their ISRC is not asked for a song without one (it answers "no" without being asked).
    pub fn asks_for(&self, wanted: &Wanted) -> bool {
        !(self.manifest.dialect == Dialect::Eclipse
            && self.manifest.resolve_by_isrc
            && wanted.isrc.is_none())
    }

    /// Asks an Eclipse add-on for a song: by its ISRC when that is the only way the add-on has (and the song has
    /// one), else by its words.
    fn eclipse_resolve(&self, wanted: &Wanted) -> Result<Option<Track>> {
        let by_isrc = self.manifest.resolve_by_isrc;
        if by_isrc && wanted.isrc.is_none() {
            return Ok(None);
        }
        let route = if by_isrc { "resolve-isrc" } else { "resolve" };
        let mut url = Url::parse(&format!("{}/{route}", self.base))
            .map_err(|e| AddonError::invalid(e.to_string()))?;
        {
            let mut query = url.query_pairs_mut();
            if !by_isrc {
                query
                    .append_pair("title", &wanted.title)
                    .append_pair("artist", &wanted.artist);
            }
            if let Some(isrc) = &wanted.isrc {
                query.append_pair("isrc", isrc);
            }
            if let (false, Some(ms)) = (by_isrc, wanted.duration_ms) {
                query.append_pair("durationMs", &ms.to_string());
            }
        }
        self.eclipse_settings(&mut url);
        let answer = match self.eclipse_get(url.as_str()) {
            Ok(answer) => answer,
            // Not having the song is an answer, not a failure.
            Err(e) if e.code == Code::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let item = if by_isrc {
            crate::eclipse::resolved_by_isrc(&answer, wanted)
        } else {
            crate::eclipse::resolved(&answer)
        };
        item.map(|item| checked_item(item, wanted, None))
            .transpose()
    }

    /// Where to play the add-on's track `id` from, within what `want` accepts. The answer is checked: a tier outside
    /// the asked range, a delivery that was not asked for, an encrypted stream, a URL that is not https, or a tier
    /// its own codec contradicts are all refused as [`Code::InvalidResponse`].
    ///
    /// An answer is kept until it expires (its own `expiresAt`, or [`ANSWER_KEPT`] when it has none): asked again
    /// for the same song and tiers, the add-on is not asked, and so nothing more is counted against the listener's
    /// allowance. [`Answers::forget_url`] lets one go (its link failed).
    pub fn stream(&self, id: &str, want: &StreamRequest) -> Result<StreamInfo> {
        self.stream_remembering(id, want, true)
    }

    /// As [`Addon::stream`], but the add-on is asked now whatever it said before (a check of the add-on, a file to
    /// keep): the answer is not kept either.
    pub fn stream_fresh(&self, id: &str, want: &StreamRequest) -> Result<StreamInfo> {
        self.stream_remembering(id, want, false)
    }

    fn stream_remembering(
        &self,
        id: &str,
        want: &StreamRequest,
        remember: bool,
    ) -> Result<StreamInfo> {
        // A built-in source keeps its own answers; only an add-on's server is spared its repeat questions.
        let remember = remember && self.built_in.is_none();
        let key = Answers::key(id, want);
        if remember && let Some(info) = self.answers.get(&key) {
            self.within_reach(&info.url)?;
            crate::timing::note("add-on stream (remembered)", Duration::ZERO);
            return Ok(info);
        }
        let started = std::time::Instant::now();
        let info = self.stream_as_given(id, want).map_err(|e| self.hinted(e))?;
        crate::timing::note("add-on stream", started.elapsed());
        self.within_reach(&info.url)?;
        if remember {
            self.answers.put(key, &info);
        }
        Ok(info)
    }

    /// The answers of this add-on, to let one go from where its link was found to fail.
    pub fn answers(&self) -> std::sync::Arc<Answers> {
        std::sync::Arc::clone(&self.answers)
    }

    fn stream_as_given(&self, id: &str, want: &StreamRequest) -> Result<StreamInfo> {
        self.offers("stream")?;
        if let Some(source) = &self.built_in {
            let info = source.stream(id)?;
            check_stream(&info, want)?;
            return Ok(info);
        }
        let mut url = Url::parse(&format!("{}/stream/", self.base))
            .map_err(|e| AddonError::invalid(e.to_string()))?;
        url.path_segments_mut()
            .map_err(|_| AddonError::invalid("the add-on's address has no path"))?
            .pop_if_empty()
            .push(id);
        if self.manifest.dialect == Dialect::Eclipse {
            self.eclipse_settings(&mut url);
            url.query_pairs_mut()
                .append_pair("quality", &crate::eclipse::quality(&self.manifest, want));
            return self.eclipse_stream(url.as_str(), want);
        }
        let deliveries: Vec<&str> = want.deliveries.iter().map(|d| d.as_str()).collect();
        url.query_pairs_mut()
            .append_pair("tier", want.tier.as_str())
            .append_pair("minTier", want.min_tier.as_str())
            .append_pair("manifest", &deliveries.join(","));
        let info: StreamInfo = self.counted_json(url.as_str(), id, true)?;
        check_stream(&info, want)?;
        Ok(info)
    }

    /// Adds what an Eclipse add-on is sent with every request besides the request's own words: the defaults of the
    /// settings it declares (Eclipse and BitChord send them; an add-on may count on them).
    fn eclipse_settings(&self, url: &mut Url) {
        let mut query = url.query_pairs_mut();
        for (name, value) in &self.manifest.sent {
            query.append_pair(name, value);
        }
    }

    fn eclipse_stream(&self, url: &str, want: &StreamRequest) -> Result<StreamInfo> {
        // An add-on that fetches the file from elsewhere first can take half a minute on a song nobody asked it for
        // before (BitChord waits 45 s for the same reason).
        let fetch = |url: &str| fetch_within(&self.agent, url, Some(ECLIPSE_STREAM_TIMEOUT));
        let mut fetched = fetch(url)?;
        // "Still preparing this song": a 503 that asks for a short wait is waited out once.
        if fetched.status == 503
            && let Some(wait) = fetched.retry_after.filter(|s| (1..=30).contains(s))
        {
            std::thread::sleep(Duration::from_secs(wait.min(5)));
            fetched = fetch(url)?;
        }
        if !(200..300).contains(&fetched.status) {
            return Err(crate::eclipse::error(
                fetched.status,
                fetched.retry_after,
                fetched.www_authenticate.as_deref(),
                &fetched.body,
            ));
        }
        let answer: serde_json::Value = serde_json::from_str(&fetched.body)
            .map_err(|e| AddonError::invalid(format!("the answer is not JSON: {e}")))?;
        let streamed = crate::eclipse::stream(&answer)?;
        if !streamed.asked_for(want) {
            return Err(AddonError::host(
                Code::QualityUnavailable,
                "the add-on has it only in a quality that was not asked for",
            ));
        }
        Ok(streamed.info)
    }
}

/// The host's own checks on a track an add-on says is the song asked for: its length within 8 s or 3 %, and (when
/// the add-on says how good it can give it) not below the quality asked for.
fn checked_item(item: Track, wanted: &Wanted, min_tier: Option<Tier>) -> Result<Track> {
    if item.id.is_empty() {
        return Err(AddonError::invalid(
            "the add-on answered a track without an id",
        ));
    }
    if let (Some(asked), Some(theirs)) = (wanted.duration_ms, item.duration_ms) {
        let allowed = 8_000.max(asked * 3 / 100);
        if asked.abs_diff(theirs) > allowed {
            return Err(AddonError::invalid(format!(
                "the add-on answered a track of another length ({theirs} ms for {asked} ms)"
            )));
        }
    }
    if let (Some(least), Some(best)) = (min_tier, item.max_tier)
        && best < least
    {
        return Err(AddonError::invalid(
            "the add-on answered a track below the quality that was asked for",
        ));
    }
    Ok(item)
}

/// The link as a URL, and the address everything else of the add-on is under.
fn base_of(link: &str) -> Result<(Url, String)> {
    let mut url = checked_url(link.trim(), "the add-on link")?;
    // The address of its manifest ("…/manifest.json", or another name ending in .json), or the address the manifest
    // is under ("https://host/key"), as Eclipse and BitChord take either.
    let names_a_file = url
        .path_segments()
        .and_then(|mut parts| parts.next_back())
        .is_some_and(|last| last.to_ascii_lowercase().ends_with(".json"));
    if !names_a_file {
        url.path_segments_mut()
            .map_err(|_| AddonError::host(Code::BadRequest, "that is not an add-on's link"))?
            .pop_if_empty()
            .push("manifest.json");
    }
    let base = url
        .as_str()
        .split(['?', '#'])
        .next()
        .and_then(|u| u.rsplit_once('/'))
        .map(|(base, _)| base.to_string())
        .ok_or_else(|| AddonError::host(Code::BadRequest, "that is not an add-on's link"))?;
    Ok((url, base))
}

/// One way an add-on as its link gives it now differs from the add-on as it was added (see [`Addon::changes_from`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Change {
    /// The change, in a sentence.
    pub words: String,
    /// It gives the add-on more than the listener agreed to when they added it: something new it may be asked for,
    /// or a place nearer than before that it may send Stash.
    pub more: bool,
}

/// A resource an add-on lists, in the listener's words.
fn ability(resource: &str) -> String {
    match resource {
        "search" => "search".into(),
        "stream" => "playing songs".into(),
        "resolve" => "finding your library's songs".into(),
        "download" => "saving songs".into(),
        "lyrics" => "lyrics".into(),
        other => format!("\u{201c}{}\u{201d}", short(other)),
    }
}

/// "a", "a and b", "a, b and c".
fn listed(items: &[&str]) -> String {
    match items {
        [] => String::new(),
        [one] => one.to_string(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// An add-on's description, cut short at 200 characters.
fn described(text: &str) -> String {
    if text.chars().count() <= 200 {
        return text.to_string();
    }
    text.chars().take(200).collect::<String>() + "\u{2026}"
}

/// What an add-on says, cut short for a sentence of the host's.
fn short(text: &str) -> String {
    let text = text.trim();
    if text.chars().count() <= 40 {
        return text.to_string();
    }
    text.chars().take(40).collect::<String>() + "\u{2026}"
}

/// The agent for an add-on of `reach`: every connection it makes is held to that (see [`crate::reach::Guarded`]).
fn agent(reach: Reach) -> ureq::Agent {
    reach::Guarded::agent(reach, config())
}

fn config() -> ureq::config::Config {
    config_as(concat!("Stash-desktop/", env!("CARGO_PKG_VERSION")))
}

/// The add-on agent's settings, naming itself `user_agent`.
fn config_as(user_agent: &'static str) -> ureq::config::Config {
    ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        // Within the whole wait, so a name that is not found or a connection that is not made in time is told apart
        // from an add-on that is slow to answer (see `unanswered`).
        .timeout_resolve(Some(RESOLVE_TIMEOUT))
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .max_redirects(0)
        .http_status_as_error(false)
        .user_agent(user_agent)
        // A click after a pause is on the connection the last one used (the server may close it sooner).
        .max_idle_age(IDLE_KEPT)
        // Through a proxy, the guard would look up the proxy and never the add-on: none is used.
        .proxy(None)
        .build()
}

/// A URL an add-on (or the listener's link) names: https, or http on this computer only; no credentials in it.
pub(crate) fn checked_url(text: &str, what: &str) -> Result<Url> {
    if text.len() > URL_CAP {
        return Err(AddonError::invalid(format!(
            "{what} is longer than {URL_CAP} characters"
        )));
    }
    let url =
        Url::parse(text).map_err(|e| AddonError::invalid(format!("{what} is not a URL: {e}")))?;
    let loopback = match url.host() {
        Some(url::Host::Domain(name)) => name == "localhost",
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    };
    match url.scheme() {
        "https" => {}
        "http" if loopback => {}
        other => {
            return Err(AddonError::invalid(format!(
                "{what} must be https (it is {other})"
            )));
        }
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(AddonError::invalid(format!(
            "{what} carries a user name or password"
        )));
    }
    Ok(url)
}

fn check_manifest(m: &Manifest) -> Result<()> {
    if m.stash != 1 {
        return Err(AddonError::invalid(format!(
            "this add-on speaks contract {}, Stash desktop speaks 1",
            m.stash
        )));
    }
    let id = m.id.as_bytes();
    let id_ok = (1..=64).contains(&id.len())
        && (id[0].is_ascii_lowercase() || id[0].is_ascii_digit())
        && id
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'.' || *b == b'-');
    if !id_ok {
        return Err(AddonError::invalid("the add-on's id is not well-formed"));
    }
    if m.kind != "server" {
        return Err(AddonError::invalid(format!(
            "a {} add-on cannot be used here (server add-ons can)",
            m.kind
        )));
    }
    if m.name.trim().is_empty() || m.version.trim().is_empty() {
        return Err(AddonError::invalid("the add-on has no name or version"));
    }
    let mut seen = std::collections::HashSet::new();
    if !m.resources.iter().all(|r| seen.insert(r.as_str())) {
        return Err(AddonError::invalid("the add-on lists a resource twice"));
    }
    Ok(())
}

fn check_stream(info: &StreamInfo, want: &StreamRequest) -> Result<()> {
    checked_url(&info.url, "the stream URL")?;
    if !want.deliveries.contains(&info.manifest) {
        return Err(AddonError::invalid(format!(
            "the add-on answered a {} stream, which was not asked for",
            info.manifest.as_str()
        )));
    }
    if info.tier < want.min_tier || info.tier > want.tier {
        return Err(AddonError::invalid(format!(
            "the add-on answered tier {}, outside what was asked",
            info.tier.as_str()
        )));
    }
    if info.encrypted == Some(true) {
        return Err(AddonError::invalid(
            "the stream is encrypted; the contract defines no keys",
        ));
    }
    if let Some(codec) = info.codec.as_deref() {
        let lossless = matches!(codec, "flac" | "alac" | "pcm");
        if lossless != (info.tier >= Tier::Lossless) {
            return Err(AddonError::invalid(format!(
                "tier {} does not go with codec {codec}",
                info.tier.as_str()
            )));
        }
    }
    let above_cd =
        info.bit_depth.is_some_and(|b| b > 16) || info.sample_rate.is_some_and(|r| r > 48_000);
    if info.tier == Tier::Lossless && above_cd {
        return Err(AddonError::invalid(
            "a lossless (CD) tier was answered with a hi-res format",
        ));
    }
    Ok(())
}

#[derive(Deserialize)]
struct ErrorBody {
    error: ErrorDetail,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ErrorDetail {
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    retry_after: Option<u64>,
}

/// A request that got no answer. [`Code::Network`] only when nothing reached the add-on: its server's name was not
/// found, nothing listens there, there is no way to it, or connecting took too long (no connection, or its server is
/// down: the same for every request, and nothing was asked of it). Anything else is the add-on not working: a line
/// that broke once the request was on its way (it may have been asked, and have spent something on it), an answer
/// that is not HTTP, or a secure connection its server could not make (a certificate that does not hold: the server
/// answered).
/// What a request for a manifest says when the place asked has no address for the name (see `Addon::from_link`).
const NONE_THERE: &str = "the name has no address there";

pub(crate) fn unanswered(e: ureq::Error) -> AddonError {
    use std::io::ErrorKind;
    // An address nearer than the add-on may send Stash: refused before anything was sent.
    if let Some(words) = reach::refusal(&e) {
        return AddonError::host(Code::Refused, words);
    }
    if reach::none_there(&e) {
        return AddonError::host(Code::Network, NONE_THERE);
    }
    match e {
        ureq::Error::HostNotFound
        | ureq::Error::ConnectionFailed
        | ureq::Error::ConnectProxyFailed(_)
        | ureq::Error::Timeout(ureq::Timeout::Resolve | ureq::Timeout::Connect) => {
            AddonError::host(Code::Network, e.to_string())
        }
        // Connecting failed: nothing listens there, or there is no way to it. (A name that could not be looked up
        // comes as `HostNotFound`: see [`crate::reach::Guarded`].)
        ureq::Error::Io(ref io)
            if matches!(
                io.kind(),
                ErrorKind::ConnectionRefused
                    | ErrorKind::HostUnreachable
                    | ErrorKind::NetworkUnreachable
                    | ErrorKind::NetworkDown
                    | ErrorKind::AddrNotAvailable
                    | ErrorKind::PermissionDenied
            ) =>
        {
            AddonError::host(Code::Network, e.to_string())
        }
        ureq::Error::Timeout(_) => {
            AddonError::host(Code::Timeout, "the add-on did not answer in time")
        }
        other => AddonError::host(Code::Unavailable, other.to_string()),
    }
}

/// An answer that began and could not be read to its end. Too long, or not text, is not what the contract allows; a
/// line that broke or stalled on the way is the add-on not working, as [`unanswered`] says of one that broke before.
fn unread(e: ureq::Error) -> AddonError {
    match e {
        ureq::Error::BodyExceedsLimit(_) => {
            AddonError::invalid(format!("the answer could not be read: {e}"))
        }
        ureq::Error::Io(ref io) if io.kind() == std::io::ErrorKind::InvalidData => {
            AddonError::invalid(format!("the answer could not be read: {e}"))
        }
        ureq::Error::Timeout(_) => {
            AddonError::host(Code::Timeout, "the add-on did not answer in time")
        }
        other => AddonError::host(
            Code::Unavailable,
            format!("the answer stopped coming in: {other}"),
        ),
    }
}

/// An answer as it came: its status, what it says about waiting and signing in, and its text.
struct Fetched {
    status: u16,
    retry_after: Option<u64>,
    www_authenticate: Option<String>,
    /// The add-on's clock (seconds), when it gave it with a refusal of Stash's signature.
    server_time: Option<i64>,
    body: String,
}

fn fetch(agent: &ureq::Agent, url: &str) -> Result<Fetched> {
    fetch_within(agent, url, None)
}

/// [`fetch`], waiting as long as `wait` for the whole answer when it is given (else the agent's own time).
fn fetch_within(agent: &ureq::Agent, url: &str, wait: Option<Duration>) -> Result<Fetched> {
    fetch_with(agent, url, wait, &[])
}

/// [`fetch_within`], sending `headers` with the request.
fn fetch_with(
    agent: &ureq::Agent,
    url: &str,
    wait: Option<Duration>,
    headers: &[(&'static str, String)],
) -> Result<Fetched> {
    let mut request = agent.get(url);
    for (name, value) in headers {
        request = request.header(*name, value.as_str());
    }
    let request = match wait {
        Some(wait) => request.config().timeout_global(Some(wait)).build(),
        None => request,
    };
    let mut response = request.call().map_err(unanswered)?;
    let header = |name: &str| {
        response
            .headers()
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string)
    };
    let retry_after = header("retry-after").and_then(|v| v.trim().parse::<u64>().ok());
    let www_authenticate = header("www-authenticate");
    let server_time = header("x-stash-server-time")
        .and_then(|v| v.trim().parse::<i64>().ok())
        .filter(|t| *t > 0);
    let status = response.status().as_u16();
    let body = match response
        .body_mut()
        .with_config()
        .limit(BODY_CAP)
        .read_to_string()
    {
        Ok(body) => body,
        // An error's own words could not be read: its status still says what it is.
        Err(_) if status >= 400 => String::new(),
        Err(e) => return Err(unread(e)),
    };
    Ok(Fetched {
        status,
        retry_after,
        www_authenticate,
        server_time,
        body,
    })
}

/// GETs `url` and reads a JSON answer of type `T`, or the add-on's error (contract section 7).
fn get_json<T: serde::de::DeserializeOwned>(agent: &ureq::Agent, url: &str) -> Result<T> {
    decoded(fetch(agent, url)?)
}

/// What an answer says of the listener's allowance: a stream's `quota`, or the `quota` of a refusal (contract section 7).
fn told_allowance(body: &str) -> Option<Allowance> {
    let value: serde_json::Value = serde_json::from_str(body).ok()?;
    let quota = value
        .get("quota")
        .or_else(|| value.get("error").and_then(|e| e.get("quota")))?;
    serde_json::from_value(quota.clone()).ok()
}

/// A JSON answer of type `T`, or the add-on's error (contract section 7).
fn decoded<T: serde::de::DeserializeOwned>(fetched: Fetched) -> Result<T> {
    let Fetched {
        status,
        retry_after: header_retry,
        body,
        ..
    } = fetched;

    if (200..300).contains(&status) {
        return serde_json::from_str(&body).map_err(|e| {
            AddonError::invalid(format!("the answer is not what the contract says: {e}"))
        });
    }
    if (300..400).contains(&status) {
        return Err(AddonError::invalid(format!(
            "the add-on redirected ({status}); redirects are not followed"
        )));
    }
    let detail = serde_json::from_str::<ErrorBody>(&body)
        .ok()
        .map(|b| b.error);
    let by_status = match status {
        401 => Code::Unauthorized,
        404 => Code::NotFound,
        429 => Code::RateLimited,
        451 => Code::RegionUnavailable,
        400..=499 => Code::BadRequest,
        _ => Code::Unavailable,
    };
    let code = match detail.as_ref().and_then(|d| d.code.as_deref()) {
        Some("bad_request") => Code::BadRequest,
        Some("unauthorized") => Code::Unauthorized,
        Some("not_found") => Code::NotFound,
        Some("quality_unavailable") => Code::QualityUnavailable,
        Some("region_unavailable") => Code::RegionUnavailable,
        Some("rate_limited") => Code::RateLimited,
        Some("quota_exceeded") => Code::QuotaExceeded,
        Some("unavailable") => Code::Unavailable,
        _ => by_status,
    };
    let retry_after = detail
        .as_ref()
        .and_then(|d| d.retry_after)
        .or(header_retry)
        .filter(|s| (1..=86_400).contains(s))
        .map(|s| s as u32);
    let message: String = detail
        .and_then(|d| d.message)
        .unwrap_or_default()
        .chars()
        .take(300)
        .collect();
    Err(AddonError {
        code,
        message,
        retry_after,
        who: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(json: &str) -> Result<()> {
        check_manifest(&serde_json::from_str::<Manifest>(json).unwrap())
    }

    #[test]
    fn out_of_reach_is_only_a_request_that_never_reached_the_add_on() {
        use std::io::{Error, ErrorKind};
        let io = |kind: ErrorKind| ureq::Error::Io(Error::new(kind, "x"));
        let code = |e: ureq::Error| unanswered(e).code;
        // Nothing reached it: no name, nothing listening, no way there, connecting took too long.
        for e in [
            ureq::Error::HostNotFound,
            ureq::Error::ConnectionFailed,
            ureq::Error::Timeout(ureq::Timeout::Resolve),
            ureq::Error::Timeout(ureq::Timeout::Connect),
            io(ErrorKind::ConnectionRefused),
            io(ErrorKind::HostUnreachable),
            io(ErrorKind::NetworkUnreachable),
            io(ErrorKind::NetworkDown),
        ] {
            assert_eq!(code(e), Code::Network);
        }
        // It was reached: a line that broke on the way, a certificate that does not hold, an answer that is not
        // HTTP, an answer too slow.
        for e in [
            io(ErrorKind::ConnectionReset),
            io(ErrorKind::ConnectionAborted),
            io(ErrorKind::UnexpectedEof),
            io(ErrorKind::InvalidData),
            io(ErrorKind::Other),
        ] {
            assert_eq!(code(e), Code::Unavailable);
        }
        assert_eq!(
            code(ureq::Error::Timeout(ureq::Timeout::Global)),
            Code::Timeout
        );
        // A name that is not found, as the system says it (with no kind of its own), is out of reach too.
        let lookup = agent(Reach::Internet)
            .get("http://stash-test.invalid/manifest.json")
            .call()
            .map(|_| ())
            .map_err(unanswered);
        assert_eq!(lookup.unwrap_err().code, Code::Network);
    }

    #[test]
    fn an_answer_that_stops_coming_in_is_the_add_on_not_working() {
        use std::io::{Error, ErrorKind};
        let code = |e: ureq::Error| unread(e).code;
        assert_eq!(
            code(ureq::Error::Io(Error::new(ErrorKind::UnexpectedEof, "x"))),
            Code::Unavailable
        );
        assert_eq!(
            code(ureq::Error::Io(Error::new(ErrorKind::ConnectionReset, "x"))),
            Code::Unavailable
        );
        assert_eq!(
            code(ureq::Error::Timeout(ureq::Timeout::Global)),
            Code::Timeout
        );
        // Too long, or not text: not what the contract allows.
        assert_eq!(
            code(ureq::Error::BodyExceedsLimit(BODY_CAP)),
            Code::InvalidResponse
        );
        assert_eq!(
            code(ureq::Error::Io(Error::new(ErrorKind::InvalidData, "x"))),
            Code::InvalidResponse
        );

        // From a server on this computer that sends its answer's head and then hangs up partway through.
        let cut = |head: &'static str| {
            let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = server.local_addr().unwrap().port();
            std::thread::spawn(move || {
                use std::io::{Read, Write};
                let (mut line, _) = server.accept().unwrap();
                let mut asked = [0u8; 1024];
                let _ = line.read(&mut asked);
                let _ = line.write_all(head.as_bytes());
                let _ = line.write_all(b"{\"tracks\": [");
            });
            get_json::<serde_json::Value>(
                &agent(Reach::Here),
                &format!("http://127.0.0.1:{port}/search?q=x"),
            )
            .unwrap_err()
        };
        let broke =
            cut("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 400\r\n\r\n");
        assert_eq!(broke.code, Code::Unavailable, "{broke:?}");
        // An error whose words were cut: its status still says what it is.
        let busy =
            cut("HTTP/1.1 429 Too Many Requests\r\nRetry-After: 30\r\nContent-Length: 400\r\n\r\n");
        assert_eq!(
            (busy.code, busy.retry_after),
            (Code::RateLimited, Some(30)),
            "{busy:?}"
        );
    }

    #[test]
    fn a_manifest_must_be_a_v1_server_add_on_with_a_well_formed_id() {
        let good = r#"{"stash":1,"id":"example-lossless","name":"Example","version":"1.0.0","kind":"server","resources":["search","stream"]}"#;
        assert!(manifest(good).is_ok());
        assert!(manifest(&good.replace("\"stash\":1", "\"stash\":2")).is_err());
        assert!(manifest(&good.replace("example-lossless", "Example Lossless")).is_err());
        assert!(manifest(&good.replace("\"server\"", "\"frame\"")).is_err());
        assert!(
            manifest(&good.replace("[\"search\",\"stream\"]", "[\"search\",\"search\"]")).is_err()
        );
    }

    #[test]
    fn urls_are_https_or_this_computer_and_never_carry_credentials() {
        assert!(checked_url("https://addon.example.org/manifest.json", "link").is_ok());
        assert!(checked_url("http://127.0.0.1:8787/manifest.json", "link").is_ok());
        assert!(checked_url("http://localhost:8787/manifest.json", "link").is_ok());
        assert!(checked_url("http://addon.example.org/manifest.json", "link").is_err());
        assert!(checked_url("http://192.168.1.10/manifest.json", "link").is_err());
        assert!(checked_url("file:///C:/music/a.flac", "link").is_err());
        assert!(checked_url("https://user:pw@addon.example.org/manifest.json", "link").is_err());
    }

    fn info(json: &str) -> StreamInfo {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn a_stream_answer_is_checked_against_what_was_asked() {
        let want = StreamRequest {
            tier: Tier::Hires,
            min_tier: Tier::Lossless,
            deliveries: vec![Delivery::None],
        };
        let ok = r#"{"url":"https://cdn.example.org/a.flac","manifest":"none","tier":"lossless","codec":"flac","bitDepth":16,"sampleRate":44100,"cors":false}"#;
        assert!(check_stream(&info(ok), &want).is_ok());
        // Below the asked range; a delivery not asked for; encrypted; lossless tier with a lossy codec; CD tier, hi-res format.
        assert!(
            check_stream(
                &info(
                    &ok.replace("\"lossless\"", "\"high\"")
                        .replace("flac\"", "aac\"")
                ),
                &want
            )
            .is_err()
        );
        assert!(check_stream(&info(&ok.replace("\"none\"", "\"dash\"")), &want).is_err());
        assert!(
            check_stream(
                &info(&ok.replace("\"cors\":false", "\"cors\":false,\"encrypted\":true")),
                &want
            )
            .is_err()
        );
        assert!(
            check_stream(
                &info(&ok.replace("\"codec\":\"flac\"", "\"codec\":\"aac\"")),
                &want
            )
            .is_err()
        );
        assert!(
            check_stream(
                &info(&ok.replace("\"bitDepth\":16", "\"bitDepth\":24")),
                &want
            )
            .is_err()
        );
        assert!(
            check_stream(
                &info(&ok.replace("https://cdn.example.org", "http://cdn.example.org")),
                &want
            )
            .is_err()
        );
    }

    #[test]
    fn an_add_on_names_nothing_nearer_than_where_it_is() {
        let kept = |reach: Option<&str>| {
            let note = reach
                .map(|r| format!(r#","reach":"{r}""#))
                .unwrap_or_default();
            format!(
                r#"{{"stash":1,"id":"example-lossless","name":"Example","version":"1.0.0","kind":"server","resources":["search","stream"]{note}}}"#
            )
        };
        // Noted on the internet when it was added; its address now leads to this computer: nothing is sent there.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let link = format!("http://127.0.0.1:{port}/manifest.json");
        let rebound = Addon::from_stored(&link, &kept(Some("internet"))).unwrap();
        assert_eq!(rebound.reach(), Reach::Internet);
        let refused = rebound.search("anything", 5).unwrap_err();
        assert_eq!(refused.code, Code::Refused);
        assert_eq!(
            refused.in_words(),
            "127.0.0.1 is on this computer, and an add-on on the internet may not send Stash there"
        );
        listener.set_nonblocking(true).unwrap();
        assert!(listener.accept().is_err(), "nothing connected");

        // What it names is held to that too: a stream on the listener's network is refused, and covers that are not on
        // the internet are dropped.
        assert_eq!(
            rebound
                .within_reach("https://192.168.0.1/a.flac")
                .unwrap_err()
                .in_words(),
            "192.168.0.1 is on your network, and an add-on on the internet may not send Stash there"
        );
        assert!(
            rebound
                .within_reach("https://cdn.example.org/a.flac")
                .is_ok()
        );
        let track: Track = serde_json::from_str(
            r#"{"id":"1","title":"T","artist":"A","artwork":[{"url":"http://127.0.0.1:1/x.jpg"},{"url":"https://10.0.0.1/x.jpg"},{"url":"https://img.example.org/x.jpg"}]}"#,
        )
        .unwrap();
        let screened = rebound.screened(track);
        assert_eq!(screened.art(), Some("https://img.example.org/x.jpg"));
        assert_eq!(screened.artwork.len(), 1);

        // One kept from before where it is was noted: by its link as written.
        let here = Addon::from_stored(&link, &kept(None)).unwrap();
        assert_eq!(here.reach(), Reach::Here);
        assert!(here.within_reach("https://192.168.0.1/a.flac").is_ok());
        let named =
            Addon::from_stored("https://addon.example.org/manifest.json", &kept(None)).unwrap();
        assert_eq!(named.reach(), Reach::Internet);
    }

    #[test]
    fn what_changed_in_an_add_on_is_said_and_what_gives_it_more_is_marked() {
        let made = |reach: &str, resources: &str, extra: &str| {
            Addon::from_stored(
                "https://addon.example.org/manifest.json",
                &format!(
                    r#"{{"stash":1,"id":"example-lossless","name":"Example","version":"1.0.0","kind":"server","resources":{resources},"reach":"{reach}"{extra}}}"#
                ),
            )
            .unwrap()
        };
        let kept = made("internet", r#"["search","stream"]"#, "");
        assert_eq!(
            made("internet", r#"["search","stream"]"#, "")
                .changes_from(&kept)
                .unwrap(),
            []
        );

        let changed = made(
            "home",
            r#"["search","stream","download","lyrics","x-new"]"#,
            r#","description":"Now with lyrics""#,
        );
        let said: Vec<(String, bool)> = changed
            .changes_from(&kept)
            .unwrap()
            .into_iter()
            .map(|c| (c.words, c.more))
            .collect();
        assert_eq!(
            said,
            [
                (
                    "It describes itself now as \u{201c}Now with lyrics\u{201d}.".to_string(),
                    false
                ),
                (
                    "It can now be asked for lyrics, \u{201c}x-new\u{201d} and saving songs.".to_string(),
                    true
                ),
                (
                    "It is on your network now (was on the internet): it may send Stash to other devices on your network."
                        .to_string(),
                    true
                ),
            ]
        );
        // Back again: less is never marked.
        let back: Vec<bool> = kept
            .changes_from(&changed)
            .unwrap()
            .iter()
            .map(|c| c.more)
            .collect();
        assert_eq!(back, [false, false, false]);
        assert_eq!(
            kept.changes_from(&changed).unwrap()[1].words,
            "It can no longer be asked for lyrics, \u{201c}x-new\u{201d} and saving songs."
        );

        // Another add-on at the same link is not taken in this one's place.
        let other = Addon::from_stored(
            "https://addon.example.org/manifest.json",
            r#"{"stash":1,"id":"someone-else","name":"Example","version":"1.0.0","kind":"server","resources":["search"]}"#,
        )
        .unwrap();
        let refused = other.changes_from(&kept).unwrap_err();
        assert_eq!(refused.code, Code::Refused);
        assert!(
            refused.in_words().contains("someone-else"),
            "{}",
            refused.in_words()
        );
    }

    #[test]
    fn an_add_on_s_link_is_its_manifest_s_address_or_the_address_it_is_under() {
        let read = |link: &str| base_of(link).map(|(url, base)| (url.to_string(), base));
        let both = |url: &str, base: &str| Ok((url.to_string(), base.to_string()));
        let under = both(
            "https://a.example/key/manifest.json",
            "https://a.example/key",
        );
        assert_eq!(read("https://a.example/key/manifest.json"), under);
        assert_eq!(read("https://a.example/key"), under);
        assert_eq!(read("https://a.example/key/"), under);
        assert_eq!(read("  https://a.example/key \n"), under);
        assert_eq!(
            read("https://a.example"),
            both("https://a.example/manifest.json", "https://a.example")
        );
        // A manifest under another name, and a link with words after it.
        assert_eq!(
            read("https://a.example/key/Addon.JSON?x=1"),
            both(
                "https://a.example/key/Addon.JSON?x=1",
                "https://a.example/key"
            )
        );
        assert_eq!(
            read("https://a.example/key?token=1"),
            both(
                "https://a.example/key/manifest.json?token=1",
                "https://a.example/key"
            )
        );
        assert!(read("ftp://a.example/key").is_err());
        assert!(read("http://a.example/key").is_err());
        assert!(read("not a link").is_err());
    }
}

#[cfg(test)]
mod answers_tests {
    use super::*;

    fn info(url: &str, expires_at: Option<i64>) -> StreamInfo {
        StreamInfo {
            url: url.into(),
            manifest: Delivery::Dash,
            tier: Tier::Lossless,
            codec: None,
            container: None,
            bit_depth: None,
            sample_rate: None,
            bitrate: None,
            duration_ms: None,
            expires_at,
            encrypted: None,
            quota: None,
        }
    }

    fn now_secs() -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64
    }

    #[test]
    fn an_answer_is_kept_for_the_same_song_and_tiers_only() {
        let answers = Answers::default();
        let want = StreamRequest::default();
        let key = Answers::key("77", &want);
        answers.put(key.clone(), &info("https://a.example/m.mpd", None));
        assert_eq!(answers.get(&key).unwrap().url, "https://a.example/m.mpd");
        assert!(answers.get(&Answers::key("78", &want)).is_none());
        let lower = StreamRequest {
            tier: Tier::High,
            ..StreamRequest::default()
        };
        assert!(answers.get(&Answers::key("77", &lower)).is_none());
    }

    #[test]
    fn an_answer_goes_when_it_expires() {
        let answers = Answers::default();
        let key = Answers::key("1", &StreamRequest::default());
        // Gone already, or going within the margin: never kept.
        answers.put(key.clone(), &info("https://a.example/1", Some(now_secs() - 1000)));
        answers.put(key.clone(), &info("https://a.example/1", Some(now_secs() + 20)));
        assert!(answers.is_empty());
        // A kept answer goes once its time is out.
        answers.put_for(key.clone(), &info("https://a.example/1", None), Duration::from_millis(30));
        std::thread::sleep(Duration::from_millis(60));
        assert!(answers.get(&key).is_none());
        assert!(answers.is_empty());
    }

    #[test]
    fn expires_at_is_in_unix_seconds_and_milliseconds_are_told_by_their_size() {
        let now = now_secs();
        let mut song = info("https://a.example/1", Some(now + 600));
        song.duration_ms = Some(1000);
        // Ten minutes ahead, a one second song: kept for what is left less the margin (a minute and a second).
        let life = Answers::life_of(&song, now).unwrap();
        assert!(life > Duration::from_secs(530) && life <= Duration::from_secs(539), "{life:?}");
        // The same time written in milliseconds is the same time.
        song.expires_at = Some((now + 600) * 1000);
        let in_ms = Answers::life_of(&song, now).unwrap();
        assert_eq!(life, in_ms);
        // And through the cache itself.
        let answers = Answers::default();
        let key = Answers::key("k", &StreamRequest::default());
        answers.put(key.clone(), &info("https://a.example/1", Some(now_secs() + 1800)));
        assert_eq!(answers.get(&key).unwrap().url, "https://a.example/1");
    }

    #[test]
    fn an_answer_is_let_go_before_a_whole_song_can_outlast_its_link() {
        let now = now_secs();
        // A ten minute song: let go ten minutes and a minute before the link ends.
        let mut song = info("https://a.example/1", Some(now + 3600));
        song.duration_ms = Some(10 * 60 * 1000);
        // Half an hour at most, the link's hour less eleven minutes being more.
        assert_eq!(Answers::life_of(&song, now), Some(ANSWER_KEPT));
        song.expires_at = Some(now + 20 * 60);
        let life = Answers::life_of(&song, now).unwrap();
        assert!(life <= Duration::from_secs(9 * 60) && life > Duration::from_secs(8 * 60), "{life:?}");
        // A link that ends within the song and its minute is never kept.
        song.expires_at = Some(now + 10 * 60 + 30);
        assert_eq!(Answers::life_of(&song, now), None);
        // A song of unknown length (or of none): taken as ten minutes long, so it is let go eleven minutes before the
        // link ends, and kept ten minutes at most.
        let unknown = info("https://a.example/2", Some(now + 3600));
        assert_eq!(
            Answers::life_of(&unknown, now),
            Some(Duration::from_secs(10 * 60))
        );
        let mut nothing = info("https://a.example/2", Some(now + 3600));
        nothing.duration_ms = Some(0);
        assert_eq!(Answers::life_of(&nothing, now), Some(Duration::from_secs(10 * 60)));
        // Five minutes left: not kept (a ten minute song would not finish on it).
        assert_eq!(Answers::life_of(&info("https://a.example/3", Some(now + 5 * 60)), now), None);
        // Half an hour left: kept for the nineteen minutes before the margin, and so for ten (the cap) at most.
        let life = Answers::life_of(&info("https://a.example/4", Some(now + 30 * 60)), now).unwrap();
        assert!(life <= Duration::from_secs(19 * 60), "{life:?}");
        assert_eq!(life, ANSWER_KEPT_UNKNOWN_LENGTH);
        // Twelve minutes left: a minute of it is kept, no more.
        let life = Answers::life_of(&info("https://a.example/5", Some(now + 12 * 60)), now).unwrap();
        assert!(life <= Duration::from_secs(60) && life > Duration::from_secs(50), "{life:?}");
    }

    #[test]
    fn an_answer_without_expiry_is_kept_ten_minutes_when_the_song_is_of_unknown_length() {
        let answers = Answers::default();
        let key = Answers::key("2", &StreamRequest::default());
        answers.put(key.clone(), &info("https://a.example/2", None));
        let kept = answers.kept.lock().unwrap();
        let (until, _) = kept.get(&key).unwrap();
        let left = until.duration_since(std::time::Instant::now());
        assert!(left > Duration::from_secs(9 * 60) && left <= ANSWER_KEPT_UNKNOWN_LENGTH);
    }

    #[test]
    fn a_failed_link_lets_its_answer_go() {
        let answers = Answers::default();
        let a = Answers::key("1", &StreamRequest::default());
        let b = Answers::key("2", &StreamRequest::default());
        answers.put(a.clone(), &info("https://a.example/1", None));
        answers.put(b.clone(), &info("https://a.example/2", None));
        answers.forget_url("https://a.example/1");
        assert!(answers.get(&a).is_none());
        assert!(answers.get(&b).is_some());
    }

    #[test]
    fn the_answers_kept_are_bounded() {
        let answers = Answers::default();
        for n in 0..MOST_ANSWERS + 20 {
            answers.put(format!("k{n}"), &info(&format!("https://a.example/{n}"), None));
        }
        assert!(answers.len() <= MOST_ANSWERS);
    }
}
