//! Pasted music links, after Android's (`MusicLinks`, `SpotifyEmbedClient`): what a Spotify or YouTube Music link
//! is, as far as the link alone says, and what Spotify's public embed page shows of a playlist, album or song.
//!
//! Nothing here needs a login. A Spotify link is read from its embed page (`open.spotify.com/embed/{kind}/{id}`),
//! which anyone can open and which lists a playlist's first [`EMBED_CAP`] songs. A YouTube Music link is read by the
//! YouTube Music source the library already has ([`crate::youtube`]); this module only says which page to ask for.

use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use serde_json::Value;
use ureq::ResponseExt;

/// The songs an embed page lists of a playlist: Spotify's own cap.
pub const EMBED_CAP: usize = 100;
/// The longest pasted text looked through for a link.
const MAX_TEXT: usize = 4_000;
/// The largest page read.
const MAX_PAGE: u64 = 8 << 20;

/// A link a listener pasted, as far as the link alone says what it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MusicLink {
    SpotifyPlaylist(String),
    SpotifyAlbum(String),
    SpotifyTrack(String),
    /// A `spotify.link` short link: what it is shows once it is followed ([`resolve_short`]).
    SpotifyShort(String),
    /// A playlist (`PL…`), an album's own playlist (`OLAK5uy_…`) or another list, by its id without "VL".
    YouTubePlaylist(String),
    /// An album page (`browse/MPREb_…`).
    YouTubeAlbum(String),
    /// One song; `list` is the playlist it was opened from, when that is one worth bringing in.
    YouTubeSong { video: String, list: Option<String> },
    /// A Tidal album (its digits); `track` is the song the link pointed at, when it named one.
    TidalAlbum { id: String, track: Option<String> },
    /// A Tidal song on its own (its digits): its album is asked of Tidal's add-on.
    TidalTrack(String),
    /// A Tidal playlist, artist, mix or video: read as such, but not opened yet (the word is what the link names).
    TidalOther(&'static str),
}

impl MusicLink {
    /// A link to Tidal.
    pub fn is_tidal(&self) -> bool {
        matches!(self, Self::TidalAlbum { .. } | Self::TidalTrack(_) | Self::TidalOther(_))
    }
}

/// A Tidal id: one to ten digits, none leading with a zero.
pub fn tidal_id(id: &str) -> bool {
    (1..=10).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit()) && !id.starts_with('0')
}

/// A Tidal add-on id (`td:` and a Tidal id's digits): the only id its album and song pages are asked for.
pub fn tidal_ref(id: &str) -> bool {
    id.strip_prefix("td:").is_some_and(tidal_id)
}

/// A locale segment of a Tidal address: `xx` or `xx-yy`.
fn tidal_locale(seg: &str) -> bool {
    let b = seg.as_bytes();
    let letters = |s: &[u8]| s.iter().all(u8::is_ascii_alphabetic);
    match b.len() {
        2 => letters(b),
        5 => letters(&b[..2]) && b[2] == b'-' && letters(&b[3..]),
        _ => false,
    }
}

/// What a Tidal address (its path's segments, the host already checked) is.
fn tidal(segments: &[&str]) -> Option<MusicLink> {
    let mut segs = segments;
    if let [first, rest @ ..] = segs
        && tidal_locale(first)
    {
        segs = rest;
    }
    if let ["browse", rest @ ..] = segs {
        segs = rest;
    }
    if let [rest @ .., "u"] = segs {
        segs = rest;
    }
    let (kind, rest) = segs.split_first()?;
    // The song a link names: the id after a `track` segment.
    let track_in = |rest: &[&str]| {
        rest.iter().position(|s| *s == "track").and_then(|at| rest.get(at + 1)).map(|t| t.to_string())
    };
    match *kind {
        "album" => {
            let before = rest.iter().position(|s| *s == "track").unwrap_or(rest.len());
            let digits = |s: &&&str| s.bytes().all(|b| b.is_ascii_digit());
            // The album is the LAST all-digit segment before any `track` (`album/1989/58990523` is 58990523).
            let album = rest[..before].iter().rfind(digits).copied();
            match (album, track_in(rest)) {
                (Some(id), track) if tidal_id(id) && track.as_deref().is_none_or(tidal_id) => {
                    Some(MusicLink::TidalAlbum { id: id.to_string(), track })
                }
                (None, Some(track)) if tidal_id(&track) => Some(MusicLink::TidalTrack(track)),
                _ => None,
            }
        }
        "track" => rest.first().filter(|t| tidal_id(t)).map(|t| MusicLink::TidalTrack(t.to_string())),
        "playlist" => Some(MusicLink::TidalOther("playlist")),
        "artist" => Some(MusicLink::TidalOther("artist")),
        "mix" => Some(MusicLink::TidalOther("mix")),
        "video" => Some(MusicLink::TidalOther("video")),
        _ => None,
    }
}

static URL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)https?://[^\s<>"']+"#).unwrap());
static SPOTIFY_URI: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"spotify:(playlist|album|track):([A-Za-z0-9]{22})").unwrap());
static NEXT_DATA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?s)<script id="__NEXT_DATA__"[^>]*>(.*?)</script>"#).unwrap());
static OPEN_LINK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"https://open\.spotify\.com/[A-Za-z0-9/_\-]+").unwrap());

fn made_of(id: &str, len: std::ops::RangeInclusive<usize>, extra: &str) -> bool {
    len.contains(&id.len()) && id.chars().all(|c| c.is_ascii_alphanumeric() || extra.contains(c))
}

fn spotify_id(id: &str) -> bool {
    made_of(id, 22..=22, "")
}

fn video_id(id: &str) -> bool {
    made_of(id, 11..=11, "_-")
}

fn list_id(id: &str) -> bool {
    made_of(id, 2..=64, "_-")
}

/// The first music link in `text` ("Check this out https://open.spotify.com/playlist/…?si=…"), or nothing.
pub fn find(text: &str) -> Option<MusicLink> {
    let text: String = text.chars().take(MAX_TEXT).collect();
    if let Some(m) = SPOTIFY_URI.captures(&text) {
        return spotify(&m[1], &m[2]);
    }
    URL.find_iter(&text)
        .map(|m| m.as_str().trim_end_matches(['.', ',', ')', '!', '?', ';', ':']))
        .find_map(parse)
}

/// Whether `text` looks like a link at all (so a search box can say "that link is not one Stash reads").
pub fn looks_like_link(text: &str) -> bool {
    let t = text.trim();
    t.starts_with("spotify:") || URL.is_match(t)
}

/// `url` (or a `spotify:` URI) as a music link, or nothing.
pub fn parse(url: &str) -> Option<MusicLink> {
    let url = url.trim();
    if let Some(m) = SPOTIFY_URI.captures(url) {
        return spotify(&m[1], &m[2]);
    }
    let parsed = url::Url::parse(url).ok()?;
    let host = parsed.host_str()?.to_ascii_lowercase();
    if matches!(host.as_str(), "tidal.com" | "www.tidal.com" | "listen.tidal.com") {
        if parsed.port().is_some() || !matches!(parsed.scheme(), "http" | "https") {
            return None;
        }
        let segments: Vec<&str> = parsed.path().split('/').filter(|s| !s.is_empty()).collect();
        return tidal(&segments);
    }
    let host = host.strip_prefix("www.").or_else(|| host.strip_prefix("m.")).unwrap_or(&host);
    let segments: Vec<&str> = parsed.path().split('/').filter(|s| !s.is_empty()).collect();
    let query = |key: &str| parsed.query_pairs().find(|(k, _)| k == key).map(|(_, v)| v.into_owned());
    match host {
        "open.spotify.com" | "play.spotify.com" => {
            // `intl-de/` and `embed/` sit in front of the kind on some links.
            let rest: Vec<&str> =
                segments.iter().copied().skip_while(|s| s.starts_with("intl-") || *s == "embed").collect();
            (rest.len() >= 2).then(|| spotify(rest[0], rest[1])).flatten()
        }
        "spotify.link" | "spotify.app.link" => {
            (!segments.is_empty()).then(|| MusicLink::SpotifyShort(format!("https://{host}{}", parsed.path())))
        }
        "youtube.com" | "music.youtube.com" => match segments.first().copied() {
            Some("playlist") => query("list").filter(|l| list_id(l)).map(MusicLink::YouTubePlaylist),
            Some("watch") => query("v")
                .filter(|v| video_id(v))
                .map(|video| MusicLink::YouTubeSong { video, list: importable(query("list")) }),
            Some("shorts") => segments
                .get(1)
                .filter(|v| video_id(v))
                .map(|v| MusicLink::YouTubeSong { video: v.to_string(), list: None }),
            Some("browse") => segments.get(1).and_then(|id| {
                if id.starts_with("MPREb_") && list_id(id) {
                    Some(MusicLink::YouTubeAlbum(id.to_string()))
                } else {
                    id.strip_prefix("VL").filter(|l| list_id(l)).map(|l| MusicLink::YouTubePlaylist(l.to_string()))
                }
            }),
            _ => None,
        },
        "youtu.be" => segments
            .first()
            .filter(|v| video_id(v))
            .map(|v| MusicLink::YouTubeSong { video: v.to_string(), list: importable(query("list")) }),
        _ => None,
    }
}

fn spotify(kind: &str, id: &str) -> Option<MusicLink> {
    if !spotify_id(id) {
        return None;
    }
    match kind {
        "playlist" => Some(MusicLink::SpotifyPlaylist(id.to_string())),
        "album" => Some(MusicLink::SpotifyAlbum(id.to_string())),
        "track" => Some(MusicLink::SpotifyTrack(id.to_string())),
        _ => None,
    }
}

/// The playlist a song link was opened from, when it is one to offer: a playlist or an album. A radio (`RD…`, the
/// endless "Mix" behind most watch links) or the listener's own queue or likes (`LL`, `WL`) is not.
fn importable(list: Option<String>) -> Option<String> {
    list.filter(|l| list_id(l) && (l.starts_with("PL") || l.starts_with("OLAK5uy_")))
}

/// A song of a Spotify embed page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmbedTrack {
    /// Its 22-character Spotify track id, when the page names one.
    pub id: Option<String>,
    pub title: String,
    /// Its artists, comma-separated ("Pitbull, Sensato").
    pub artist: String,
    pub duration_ms: Option<u64>,
}

/// What a Spotify embed page shows of a playlist, album or track.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmbedEntity {
    /// `playlist`, `album` or `track`.
    pub kind: String,
    pub name: String,
    /// A playlist's owner, an album's artist; nothing for a track.
    pub subtitle: Option<String>,
    pub cover: Option<String>,
    /// A track's own song for a track; at most [`EMBED_CAP`] for a playlist.
    pub tracks: Vec<EmbedTrack>,
}

/// The page joins artists with a no-break space ("Pitbull,\u{a0}Sensato").
fn clean(s: &str) -> String {
    s.replace('\u{a0}', " ").trim().to_string()
}

fn text_at(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(clean).filter(|s| !s.is_empty())
}

fn track_id(v: &Value) -> Option<String> {
    v.get("uri")
        .and_then(Value::as_str)
        .and_then(|u| u.strip_prefix("spotify:track:"))
        .filter(|id| spotify_id(id))
        .map(str::to_string)
}

/// The largest of a list of pictures, by the number under `width`.
fn largest(pictures: Option<&Value>, width: &str) -> Option<String> {
    pictures?
        .as_array()?
        .iter()
        .max_by_key(|p| p.get(width).and_then(Value::as_u64).unwrap_or(0))?
        .get("url")
        .and_then(Value::as_str)
        .map(str::to_string)
}

/// The entity of an embed page's `__NEXT_DATA__` (`props.pageProps.state.data.entity`), or nothing.
pub fn embed_entity(html: &str) -> Option<EmbedEntity> {
    let data = NEXT_DATA.captures(html)?.get(1)?.as_str();
    let root: Value = serde_json::from_str(data).ok()?;
    let e = root.pointer("/props/pageProps/state/data/entity")?;
    let kind = e.get("type").and_then(Value::as_str)?.to_string();
    let name = text_at(e, "name").or_else(|| text_at(e, "title"))?;
    let tracks = if kind == "track" {
        let artist = e
            .get("artists")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|x| x.get("name").and_then(Value::as_str)).collect::<Vec<_>>().join(", "))
            .map(|a| clean(&a))
            .unwrap_or_default();
        if artist.is_empty() {
            Vec::new()
        } else {
            vec![EmbedTrack {
                id: track_id(e),
                title: name.clone(),
                artist,
                duration_ms: e.get("duration").and_then(Value::as_u64),
            }]
        }
    } else {
        e.get("trackList")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(|t| {
                        // Episodes and other non-songs can sit in a playlist: songs only.
                        if t.get("entityType").and_then(Value::as_str).is_some_and(|k| k != "track") {
                            return None;
                        }
                        Some(EmbedTrack {
                            id: track_id(t),
                            title: text_at(t, "title")?,
                            artist: text_at(t, "subtitle")?,
                            duration_ms: t.get("duration").and_then(Value::as_u64),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    Some(EmbedEntity {
        subtitle: text_at(e, "subtitle").filter(|_| kind != "track"),
        cover: largest(e.pointer("/coverArt/sources"), "width")
            .or_else(|| largest(e.pointer("/visualIdentity/image"), "maxWidth")),
        kind,
        name,
        tracks,
    })
}

/// A browser's name: the embed page answers a browser, and a short link redirects one.
const USER_AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/132.0.0.0 Safari/537.36";

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(20)))
        .user_agent(USER_AGENT)
        .build()
        .into()
}

/// The page at `url` and the address it ended on after redirects; an error in words when it cannot be read.
fn page(url: &str) -> Result<(String, String), String> {
    let mut answer =
        agent().get(url).header("Accept-Language", "en").call().map_err(|e| format!("it could not be reached ({e})"))?;
    let status = answer.status().as_u16();
    if !(200..=299).contains(&status) {
        return Err(format!("it answered {status}"));
    }
    let landed = answer.get_uri().to_string();
    let body = answer
        .body_mut()
        .with_config()
        .limit(MAX_PAGE)
        .read_to_string()
        .map_err(|e| format!("its page could not be read ({e})"))?;
    Ok((body, landed))
}

/// Spotify's embed page of the `kind` (`playlist`, `album`, `track`) with `id`, read.
pub fn spotify_embed(kind: &str, id: &str) -> Result<EmbedEntity, String> {
    spotify_embed_at("https://open.spotify.com", kind, id)
}

/// [`spotify_embed`] against another address (a test's).
pub fn spotify_embed_at(base: &str, kind: &str, id: &str) -> Result<EmbedEntity, String> {
    let (html, _) = page(&format!("{base}/embed/{kind}/{id}"))?;
    embed_entity(&html).ok_or_else(|| "its page did not say what it is".to_string())
}

/// Where a `spotify.link` short link leads: the `open.spotify.com` link it redirects to, or the first one named in
/// the page it lands on.
pub fn resolve_short(url: &str) -> Option<MusicLink> {
    let (body, landed) = page(url).ok()?;
    match parse(&landed) {
        Some(MusicLink::SpotifyShort(_)) | None => {
            let head: String = body.chars().take(200_000).collect();
            OPEN_LINK.find(&head).and_then(|m| parse(m.as_str())).filter(|l| !matches!(l, MusicLink::SpotifyShort(_)))
        }
        found => found,
    }
}

/// The cover of the Spotify song `id`, from Spotify's public oEmbed answer (no login). A playlist's embed page lists
/// its songs without their covers, so each is asked for here. The larger size is named when the address is one of
/// Spotify's usual ones.
pub fn spotify_track_art(id: &str) -> Option<String> {
    if !spotify_id(id) {
        return None;
    }
    let (body, _) = page(&format!("https://open.spotify.com/oembed?url=spotify:track:{id}")).ok()?;
    let v: Value = serde_json::from_str(&body).ok()?;
    let art = v.get("thumbnail_url").and_then(Value::as_str).filter(|u| u.starts_with("https://"))?;
    // "ab67616d00001e02…" is the 300 px cover; "ab67616d0000b273…" is the same cover at 640 px.
    Some(art.replace("/image/ab67616d00001e02", "/image/ab67616d0000b273"))
}

/// What YouTube itself calls the video `video`: its title and the channel that posted it ("Rick Astley"; an
/// artist's auto-made channel loses its " - Topic"). From YouTube's public oEmbed answer, which needs no login.
pub fn youtube_named(video: &str) -> Option<(String, String)> {
    let url = format!("https://www.youtube.com/oembed?format=json&url=https://www.youtube.com/watch?v={video}");
    let (body, _) = page(&url).ok()?;
    let v: Value = serde_json::from_str(&body).ok()?;
    let title = text_at(&v, "title")?;
    let author = text_at(&v, "author_name").unwrap_or_default();
    Some((title, author.trim_end_matches(" - Topic").trim().to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PL: &str = "37i9dQZF1DXcBWIGoYBM5M";

    fn album(id: &str, track: Option<&str>) -> Option<MusicLink> {
        Some(MusicLink::TidalAlbum { id: id.into(), track: track.map(String::from) })
    }

    #[test]
    fn tidal_album_links_are_read_in_every_form() {
        for url in [
            "https://tidal.com/album/58990523",
            "https://tidal.com/album/58990523/u",
            "https://www.tidal.com/browse/album/58990523",
            "https://listen.tidal.com/album/58990523?play=true#x",
            "https://tidal.com/us/album/58990523",
            "https://tidal.com/en-gb/browse/album/58990523/u?utm=1",
            "https://tidal.com/album/some-slug/58990523",
            "HTTPS://TIDAL.COM/album/58990523/",
        ] {
            assert_eq!(parse(url), album("58990523", None), "{url}");
        }
        assert_eq!(find("Listen to this: https://tidal.com/browse/album/58990523/u."), album("58990523", None));
    }

    #[test]
    fn the_album_is_the_last_number_before_the_song() {
        for url in [
            "https://tidal.com/album/1989/58990523",
            "https://tidal.com/album/1989/58990523/u",
            "https://tidal.com/album/the-1975/2020/58990523",
        ] {
            assert_eq!(parse(url), album("58990523", None), "{url}");
        }
        assert_eq!(parse("https://tidal.com/album/1989/58990523/track/77"), album("58990523", Some("77")));
        assert_eq!(parse("https://tidal.com/album/58990523"), album("58990523", None));
        // The last number must itself be a Tidal id: no falling back to an earlier one.
        assert_eq!(parse("https://tidal.com/album/1989/012"), None);
        assert!(tidal_ref("td:58990523") && !tidal_ref("td:0") && !tidal_ref("td:..") && !tidal_ref("58990523") && !tidal_ref("td:123/4"));
    }

    #[test]
    fn only_tidal_s_own_hosts_are_tidal() {
        for url in [
            "https://tidal.com@evil.example/album/1",
            "https://tidal.com:pw@evil.example/album/1",
            "https://tidal.com./album/1",
            "https://www.tidal.com./album/1",
            "https://evil.example/https://tidal.com/album/1",
        ] {
            assert_eq!(parse(url), None, "{url}");
        }
    }

    #[test]
    fn tidal_song_links_open_their_album_or_ask_for_it() {
        assert_eq!(parse("https://tidal.com/album/58990523/track/58990524"), album("58990523", Some("58990524")));
        assert_eq!(parse("https://tidal.com/browse/album/58990523/track/58990524/u"), album("58990523", Some("58990524")));
        assert_eq!(parse("https://tidal.com/track/58990524"), Some(MusicLink::TidalTrack("58990524".into())));
        assert_eq!(parse("https://listen.tidal.com/browse/track/58990524"), Some(MusicLink::TidalTrack("58990524".into())));
        assert_eq!(parse("https://tidal.com/album/x/track/58990524"), Some(MusicLink::TidalTrack("58990524".into())));
    }

    #[test]
    fn tidal_links_of_other_kinds_are_known_but_not_opened() {
        for (url, kind) in [
            ("https://tidal.com/playlist/36ea71a8-445e-41a4-82ab-6628c581535d", "playlist"),
            ("https://tidal.com/browse/artist/3566", "artist"),
            ("https://tidal.com/mix/0123456789abcdef", "mix"),
            ("https://listen.tidal.com/video/12345", "video"),
        ] {
            assert_eq!(parse(url), Some(MusicLink::TidalOther(kind)), "{url}");
        }
        assert!(parse("https://tidal.com/playlist/x").unwrap().is_tidal());
    }

    #[test]
    fn junk_tidal_links_are_not_links_to_anything() {
        for url in [
            "https://tidal.com/",
            "https://tidal.com/album/",
            "https://tidal.com/album/abc",
            "https://tidal.com/album/0123",
            "https://tidal.com/album/12345678901",
            "https://tidal.com/album/-5",
            "https://tidal.com/album/58990523/track/abc",
            "https://tidal.com/track/",
            "https://tidal.com/track/0",
            "https://tidal.com/track/12345678901",
            "https://tidal.com/tracks/123",
            "https://tidal.com:8443/album/123",
            "https://evil.com/album/123",
            "https://tidal.com.evil.com/album/123",
            "https://m.tidal.com/album/123",
            "https://store.tidal.com/album/123",
            "ftp://tidal.com/album/123",
            "tidal.com/album/123",
        ] {
            assert_eq!(parse(url), None, "{url}");
        }
        assert!(looks_like_link("https://tidal.com/nope"));
        assert!(tidal_id("1") && tidal_id("1234567890") && !tidal_id("") && !tidal_id("01") && !tidal_id("12345678901"));
    }

    #[test]
    fn spotify_links_are_read_whatever_wraps_them() {
        let want = Some(MusicLink::SpotifyPlaylist(PL.into()));
        assert_eq!(parse(&format!("https://open.spotify.com/playlist/{PL}?si=abc")), want);
        assert_eq!(parse(&format!("https://open.spotify.com/intl-de/playlist/{PL}")), want);
        assert_eq!(parse(&format!("https://open.spotify.com/embed/playlist/{PL}")), want);
        assert_eq!(parse(&format!("spotify:playlist:{PL}")), want);
        assert_eq!(find(&format!("Check this out https://open.spotify.com/playlist/{PL}?si=x.")), want);
        assert_eq!(parse(&format!("https://open.spotify.com/album/{PL}")), Some(MusicLink::SpotifyAlbum(PL.into())));
        assert_eq!(parse(&format!("https://open.spotify.com/track/{PL}")), Some(MusicLink::SpotifyTrack(PL.into())));
        assert_eq!(parse("https://open.spotify.com/playlist/short"), None);
        assert_eq!(parse(&format!("https://open.spotify.com/show/{PL}")), None);
        assert_eq!(
            parse("https://spotify.link/AbCdEf"),
            Some(MusicLink::SpotifyShort("https://spotify.link/AbCdEf".into()))
        );
    }

    #[test]
    fn youtube_links_are_read() {
        assert_eq!(
            parse("https://music.youtube.com/playlist?list=PLabc_123-x"),
            Some(MusicLink::YouTubePlaylist("PLabc_123-x".into()))
        );
        assert_eq!(
            parse("https://music.youtube.com/browse/VLPLabc_123-x"),
            Some(MusicLink::YouTubePlaylist("PLabc_123-x".into()))
        );
        assert_eq!(
            parse("https://music.youtube.com/browse/MPREb_abcdefghijk"),
            Some(MusicLink::YouTubeAlbum("MPREb_abcdefghijk".into()))
        );
        assert_eq!(
            parse("https://www.youtube.com/watch?v=dQw4w9WgXcQ&list=PLabc"),
            Some(MusicLink::YouTubeSong { video: "dQw4w9WgXcQ".into(), list: Some("PLabc".into()) })
        );
        // The endless Mix behind a watch link is not a playlist to bring in.
        assert_eq!(
            parse("https://music.youtube.com/watch?v=dQw4w9WgXcQ&list=RDAMVMdQw4w9WgXcQ"),
            Some(MusicLink::YouTubeSong { video: "dQw4w9WgXcQ".into(), list: None })
        );
        assert_eq!(
            parse("https://youtu.be/dQw4w9WgXcQ?si=x"),
            Some(MusicLink::YouTubeSong { video: "dQw4w9WgXcQ".into(), list: None })
        );
        assert_eq!(parse("https://www.youtube.com/watch?v=tooshort"), None);
        assert_eq!(parse("https://example.com/playlist?list=PLabc"), None);
    }

    #[test]
    fn a_search_is_not_a_link() {
        assert!(!looks_like_link("fade into you"));
        assert!(looks_like_link("https://example.com/x"));
        assert!(looks_like_link(" spotify:track:abc "));
        assert_eq!(find("fade into you"), None);
    }

    fn embed(entity: &str) -> String {
        format!(
            r#"<html><script id="__NEXT_DATA__" type="application/json">{{"props":{{"pageProps":{{"state":{{"data":{{"entity":{entity}}}}}}}}}}}</script></html>"#
        )
    }

    #[test]
    fn an_embed_playlist_gives_its_songs_and_leaves_episodes_out() {
        let page = embed(
            r#"{"type":"playlist","name":"Road trip","subtitle":"Sam","coverArt":{"sources":[{"url":"small","width":64},{"url":"big","width":640}]},
               "trackList":[
                 {"uri":"spotify:track:37i9dQZF1DXcBWIGoYBM5M","title":"Fade Into You","subtitle":"Mazzy Star","duration":295000,"entityType":"track"},
                 {"uri":"spotify:episode:x","title":"A podcast","subtitle":"Someone","entityType":"episode"},
                 {"title":"No Artist"}
               ]}"#,
        );
        let e = embed_entity(&page).unwrap();
        assert_eq!((e.kind.as_str(), e.name.as_str(), e.subtitle.as_deref()), ("playlist", "Road trip", Some("Sam")));
        assert_eq!(e.cover.as_deref(), Some("big"));
        assert_eq!(
            e.tracks,
            vec![EmbedTrack {
                id: Some(PL.into()),
                title: "Fade Into You".into(),
                artist: "Mazzy Star".into(),
                duration_ms: Some(295_000),
            }]
        );
    }

    #[test]
    fn an_embed_track_is_its_own_song() {
        let page = embed(
            r#"{"type":"track","name":"Alison","uri":"spotify:track:37i9dQZF1DXcBWIGoYBM5M","duration":231000,
               "artists":[{"name":"Slowdive"}],"visualIdentity":{"image":[{"url":"a","maxWidth":300},{"url":"b","maxWidth":64}]}}"#,
        );
        let e = embed_entity(&page).unwrap();
        assert_eq!(e.subtitle, None);
        assert_eq!(e.cover.as_deref(), Some("a"));
        assert_eq!(e.tracks.len(), 1);
        assert_eq!((e.tracks[0].title.as_str(), e.tracks[0].artist.as_str()), ("Alison", "Slowdive"));
        assert_eq!(embed_entity("<html>nothing here</html>"), None);
    }
}
