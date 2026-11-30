//! Playlists of pieces (HLS, DASH), rewritten so the engine reaches every piece through the relay. The engine fetches
//! a playlist's pieces by itself, following redirects and looking names up on its own: given an add-on's playlist as
//! it is, it would go wherever the playlist (or a redirect, or a name's answer) says, the listener's network and
//! this computer too. So the relay fetches the playlist (held to the add-on's reach, as every connection for it is)
//! and hands the engine a copy in which every address names the relay: the pieces are then fetched by the relay too,
//! held the same way.
//!
//! - HLS: every address is made whole (against where the playlist came from) and named through the relay: the lines
//!   that name a playlist or a piece, and the `URI="…"` of the tags (keys, maps, other renditions).
//! - DASH: the addresses written whole (`https://…`, `//…`) or from the server's root (`/…`) are named through the
//!   relay: `BaseURL` and `Location`, and the `media`, `initialization`, `sourceURL`, `index` and `href` attributes.
//!   Addresses relative to where the playlist is need nothing: the playlist's own address is the relay's, path and
//!   all, so they resolve to the relay as they are. (A root address under a `BaseURL` of another server is taken
//!   from the playlist's server: rare, and the engine then asks the wrong server, never another place.)
//!
//! An address of another kind than http, https or data (a file, a key system's) refuses the whole playlist.

use url::Url;

/// What kind of playlist a stream is, from what its server says it is, its address, and how it starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Hls,
    Dash,
}

/// The content types a playlist of pieces comes with.
pub(crate) const PLAYLISTS: [&str; 5] = [
    "application/vnd.apple.mpegurl",
    "application/x-mpegurl",
    "audio/mpegurl",
    "audio/x-mpegurl",
    "application/dash+xml",
];

/// Whether a stream is a playlist, by its content type (as the server said it, parameters left out) or its address's
/// ending. Its text then tells which kind.
pub(crate) fn is_playlist(content_type: &str, path: &str) -> bool {
    let path = path.to_ascii_lowercase();
    PLAYLISTS.contains(&content_type) || [".m3u8", ".m3u", ".mpd"].iter().any(|e| path.ends_with(e))
}

/// Which kind of playlist `text` is; none when it is neither.
pub(crate) fn kind_of(text: &str) -> Option<Kind> {
    let text = text.trim_start_matches('\u{feff}').trim_start();
    if text.starts_with("#EXTM3U") {
        return Some(Kind::Hls);
    }
    let head: String = text.chars().take(2048).collect();
    (head.starts_with('<') && head.contains("<MPD")).then_some(Kind::Dash)
}

/// The most servers one playlist may name: a playlist naming more is refused.
pub(crate) const MOST_SERVERS: usize = 32;

/// `text`, a playlist of `kind` that came from `at` (after any redirects), with every address it names that the
/// engine would otherwise fetch from where it is named through the relay: `relay(address)` gives the relay's address
/// for a whole http or https address. Refused, in words, when it names an address of another kind.
pub(crate) fn rewrite(
    kind: Kind,
    text: &str,
    at: &Url,
    relay: &mut dyn FnMut(&Url) -> String,
) -> Result<String, String> {
    match kind {
        Kind::Hls => hls(text, at, relay),
        Kind::Dash => dash(text, at, relay),
    }
}

fn scheme_of(text: &str) -> Option<&str> {
    let end = text.find(':')?;
    let scheme = &text[..end];
    let mut chars = scheme.chars();
    let first = chars.next()?;
    (first.is_ascii_alphabetic() && chars.all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)))
        .then_some(scheme)
}

/// One address the playlist names, made whole against `at` and named through the relay; a `data:` address is kept.
fn named(address: &str, at: &Url, relay: &mut dyn FnMut(&Url) -> String) -> Result<String, String> {
    let address = address.trim();
    if scheme_of(address).is_some_and(|s| s.eq_ignore_ascii_case("data")) {
        return Ok(address.to_string());
    }
    let mut whole = at
        .join(address)
        .map_err(|e| format!("the playlist names an address that is not one ({e})"))?;
    match whole.scheme() {
        "http" | "https" => {
            whole.set_fragment(None);
            Ok(relay(&whole))
        }
        other => Err(format!(
            "the playlist names a {other} address, which Stash does not fetch"
        )),
    }
}

fn hls(text: &str, at: &Url, relay: &mut dyn FnMut(&Url) -> String) -> Result<String, String> {
    let mut out = String::with_capacity(text.len() + 256);
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
        } else if trimmed.starts_with('#') {
            out.push_str(&hls_tag(line, at, relay)?);
        } else {
            out.push_str(&named(trimmed, at, relay)?);
        }
        out.push('\n');
    }
    Ok(out)
}

/// A tag line, its `URI="…"` attributes named through the relay.
fn hls_tag(line: &str, at: &Url, relay: &mut dyn FnMut(&Url) -> String) -> Result<String, String> {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(found) = rest.find("URI=\"") {
        // An attribute's name starts the line's attributes or follows a comma (not "XURI=").
        let before = &rest[..found];
        let starts = before
            .chars()
            .last()
            .is_none_or(|c| c == ',' || c == ':' || c.is_whitespace());
        let open = found + "URI=\"".len();
        out.push_str(&rest[..open]);
        rest = &rest[open..];
        let Some(close) = rest.find('"') else {
            return Err("the playlist has a tag whose address is not closed".into());
        };
        if starts {
            out.push_str(&named(&rest[..close], at, relay)?);
        } else {
            out.push_str(&rest[..close]);
        }
        rest = &rest[close..];
    }
    out.push_str(rest);
    Ok(out)
}

/// The DASH attributes that hold an address.
const DASH_ATTRIBUTES: [&str; 5] = ["media", "initialization", "sourceURL", "index", "href"];
/// The DASH elements whose text is an address.
const DASH_ELEMENTS: [&str; 2] = ["BaseURL", "Location"];

fn dash(text: &str, at: &Url, relay: &mut dyn FnMut(&Url) -> String) -> Result<String, String> {
    let mut out = String::with_capacity(text.len() + 512);
    let mut rest = text;
    while let Some(open) = rest.find('<') {
        out.push_str(&rest[..open]);
        rest = &rest[open..];
        // Comments, declarations and processing instructions pass as they are.
        if rest.starts_with("<!--") {
            let end = rest.find("-->").map(|e| e + 3).unwrap_or(rest.len());
            out.push_str(&rest[..end]);
            rest = &rest[end..];
            continue;
        }
        let Some(close) = rest.find('>') else {
            out.push_str(rest);
            rest = "";
            break;
        };
        let tag = &rest[..=close];
        out.push_str(&dash_tag(tag, at, relay)?);
        rest = &rest[close + 1..];
        // An element whose text is an address: that text, up to the next tag.
        let name = tag_name(tag);
        if !tag.starts_with("</") && !tag.ends_with("/>") && DASH_ELEMENTS.contains(&name) {
            let end = rest.find('<').unwrap_or(rest.len());
            out.push_str(&dash_address(&rest[..end], at, relay)?);
            rest = &rest[end..];
        }
    }
    out.push_str(rest);
    Ok(out)
}

/// An element's name without its namespace's prefix ("mpd:BaseURL" is "BaseURL").
fn tag_name(tag: &str) -> &str {
    let inner = tag.trim_start_matches('<').trim_start_matches('/');
    let end = inner
        .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
        .unwrap_or(inner.len());
    let name = &inner[..end];
    name.rsplit(':').next().unwrap_or(name)
}

/// A tag, its address attributes named through the relay.
fn dash_tag(tag: &str, at: &Url, relay: &mut dyn FnMut(&Url) -> String) -> Result<String, String> {
    let mut out = String::with_capacity(tag.len());
    let mut rest = tag;
    // The next attribute: a name after whitespace, "=", and a quoted value.
    while let Some(eq) = rest.find('=') {
        let before = &rest[..eq];
        let name_start = before
            .rfind(|c: char| c.is_whitespace())
            .map(|i| i + 1)
            .unwrap_or(before.len());
        let name = before[name_start..].trim();
        let name = name.rsplit(':').next().unwrap_or(name);
        let after = &rest[eq + 1..];
        let quote = after.chars().next();
        let (Some(q @ ('"' | '\'')), true) = (quote, name_start < before.len()) else {
            out.push_str(&rest[..eq + 1]);
            rest = after;
            continue;
        };
        let value_start = eq + 2;
        let Some(len) = rest[value_start..].find(q) else {
            break;
        };
        out.push_str(&rest[..value_start]);
        let value = &rest[value_start..value_start + len];
        if DASH_ATTRIBUTES.contains(&name) {
            out.push_str(&dash_address(value, at, relay)?);
        } else {
            out.push_str(value);
        }
        rest = &rest[value_start + len..];
    }
    out.push_str(rest);
    Ok(out)
}

/// An address in a DASH playlist (as written in XML): named through the relay when it is whole or from the server's
/// root, kept when it is relative to where the playlist is.
fn dash_address(
    written: &str,
    at: &Url,
    relay: &mut dyn FnMut(&Url) -> String,
) -> Result<String, String> {
    let address = unescape(written);
    let trimmed = address.trim();
    let whole = scheme_of(trimmed).is_some() || trimmed.starts_with('/');
    if trimmed.is_empty() || !whole {
        return Ok(written.to_string());
    }
    Ok(escape(&named(trimmed, at, relay)?))
}

fn unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// The first `most` pieces a DASH playlist names, as whole addresses made against `at`: the song's first piece (its
/// `init`) and then its first audio pieces, in the order the engine asks for them. Read as the engine reads a
/// playlist's first representation (a template with or without a timeline, or a list of pieces); a playlist that
/// names its pieces otherwise (one file with byte ranges, say) gives none, and so is not fetched ahead. What is given
/// is only a guess of what the engine will ask for: one that is not asked for is a wasted fetch, never a wrong answer.
pub(crate) fn first_pieces(text: &str, at: &Url, most: usize) -> Vec<Url> {
    let mut base = None;
    let mut id = String::new();
    let mut bandwidth = String::new();
    let mut template: Option<Vec<(String, String)>> = None;
    let mut timeline: Vec<(Option<u64>, u64, i64)> = Vec::new();
    let mut in_timeline = false;
    let mut list_init: Option<String> = None;
    let mut list_media: Vec<String> = Vec::new();
    let mut seen_representation = false;
    let mut rest = text;
    while let Some(open) = rest.find('<') {
        rest = &rest[open..];
        if rest.starts_with("<!--") {
            rest = &rest[rest.find("-->").map(|e| e + 3).unwrap_or(rest.len())..];
            continue;
        }
        let Some(close) = rest.find('>') else {
            break;
        };
        let tag = &rest[..=close];
        rest = &rest[close + 1..];
        let closing = tag.starts_with("</");
        match (tag_name(tag), closing) {
            ("BaseURL", false) if base.is_none() && template.is_none() => {
                let end = rest.find('<').unwrap_or(rest.len());
                base = Some(unescape(rest[..end].trim()));
            }
            ("Representation", false) if !seen_representation => {
                seen_representation = true;
                id = attribute(tag, "id").unwrap_or_default();
                bandwidth = attribute(tag, "bandwidth").unwrap_or_default();
            }
            ("SegmentTemplate", false) if template.is_none() => {
                template = Some(attributes(tag));
            }
            ("SegmentTimeline", false) if template.is_some() && timeline.is_empty() => {
                in_timeline = true;
            }
            ("SegmentTimeline", true) => in_timeline = false,
            ("S", false) if in_timeline => {
                let number = |name: &str| attribute(tag, name).and_then(|v| v.trim().parse::<i64>().ok());
                if let Some(d) = number("d").and_then(|d| u64::try_from(d).ok()) {
                    timeline.push((number("t").and_then(|t| u64::try_from(t).ok()), d, number("r").unwrap_or(0)));
                }
            }
            ("Initialization", false) if list_init.is_none() => {
                list_init = attribute(tag, "sourceURL");
            }
            ("SegmentURL", false) => {
                if let Some(media) = attribute(tag, "media") {
                    list_media.push(media);
                }
            }
            _ => {}
        }
    }
    // The playlist's own base, or where it is.
    let from = match base {
        Some(base) => at.join(&base).unwrap_or_else(|_| at.clone()),
        None => at.clone(),
    };
    let mut written: Vec<String> = Vec::new();
    if let Some(template) = template {
        let get = |name: &str| template.iter().find(|(n, _)| n == name).map(|(_, v)| v.clone());
        if let Some(init) = get("initialization") {
            written.push(fill(&init, &id, &bandwidth, 0, 0));
        }
        if let Some(media) = get("media") {
            let start = get("startNumber").and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(1);
            // The time of each piece: from the timeline, or one duration after another.
            let mut times: Vec<(u64, u64)> = Vec::new();
            if timeline.is_empty() {
                let duration = get("duration").and_then(|v| v.trim().parse::<u64>().ok());
                if let Some(d) = duration.filter(|d| *d > 0) {
                    times.extend((0..most as u64).map(|i| (start.saturating_add(i), i.saturating_mul(d))));
                }
            } else {
                let mut time = 0u64;
                let mut number = start;
                'timeline: for (t, d, r) in &timeline {
                    time = t.unwrap_or(time);
                    for _ in 0..=(*r).max(0) {
                        times.push((number, time));
                        number = number.saturating_add(1);
                        time = time.saturating_add(*d);
                        if times.len() >= most {
                            break 'timeline;
                        }
                    }
                }
            }
            for (number, time) in times {
                written.push(fill(&media, &id, &bandwidth, number, time));
            }
        }
    } else {
        if let Some(init) = list_init {
            written.push(init);
        }
        written.extend(list_media);
    }
    let mut out = Vec::new();
    for address in written {
        let address = unescape(&address);
        let Ok(mut whole) = from.join(address.trim()) else {
            continue;
        };
        if !matches!(whole.scheme(), "http" | "https") {
            continue;
        }
        whole.set_fragment(None);
        if !out.contains(&whole) {
            out.push(whole);
        }
        if out.len() >= most {
            break;
        }
    }
    out
}

/// The value of attribute `name` in `tag` (a namespace's prefix aside), unescaped.
fn attribute(tag: &str, name: &str) -> Option<String> {
    attributes(tag).into_iter().find(|(n, _)| n == name).map(|(_, v)| v)
}

/// The attributes of `tag`, names without a namespace's prefix and values unescaped.
fn attributes(tag: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = tag;
    while let Some(eq) = rest.find('=') {
        let before = &rest[..eq];
        let start = before.rfind(char::is_whitespace).map(|i| i + 1).unwrap_or(before.len());
        let name = before[start..].trim();
        let name = name.rsplit(':').next().unwrap_or(name).to_string();
        let after = &rest[eq + 1..];
        let Some(q @ ('"' | '\'')) = after.chars().next() else {
            rest = after;
            continue;
        };
        let Some(len) = after[1..].find(q) else {
            break;
        };
        if start < before.len() {
            out.push((name, unescape(&after[1..1 + len])));
        }
        rest = &after[1 + len + 1..];
    }
    out
}

/// The widest a number in a template is padded to.
const MOST_WIDTH: usize = 20;

/// A template with what it names filled in: `$RepresentationID$`, `$Bandwidth$`, `$Number$` and `$Time$` (each with
/// an optional `%0Nd` width), and `$$` for a dollar sign.
fn fill(template: &str, id: &str, bandwidth: &str, number: u64, time: u64) -> String {
    let mut out = String::new();
    let mut rest = template;
    while let Some(open) = rest.find('$') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let Some(close) = after.find('$') else {
            out.push_str(&rest[open..]);
            return out;
        };
        let word = &after[..close];
        let (name, width) = match word.split_once('%') {
            Some((name, format)) => (
                name,
                format
                    .strip_prefix('0')
                    .and_then(|f| f.strip_suffix('d'))
                    .and_then(|w| w.parse::<usize>().ok())
                    // A hostile playlist must not make a number a terabyte wide.
                    .map(|w| w.min(MOST_WIDTH))
                    .unwrap_or(0),
            ),
            None => (word, 0),
        };
        match name {
            "" => out.push('$'),
            "RepresentationID" => out.push_str(id),
            "Bandwidth" => out.push_str(bandwidth),
            "Number" => out.push_str(&format!("{number:0width$}")),
            "Time" => out.push_str(&format!("{time:0width$}")),
            _ => out.push_str(&rest[open..open + close + 2]),
        }
        rest = &after[close + 1..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn relayed(url: &Url) -> String {
        format!(
            "http://127.0.0.1:9/relay/o/[{}]{}",
            url.origin().ascii_serialization(),
            &url[url::Position::BeforePath..]
        )
    }

    #[test]
    fn every_address_of_an_hls_playlist_goes_through_the_relay() {
        let at = Url::parse("https://cdn.example.org/a/b/master.m3u8?t=1").unwrap();
        let text = "#EXTM3U\n#EXT-X-VERSION:6\n#EXT-X-KEY:METHOD=AES-128,URI=\"key.bin\",IV=0x1\n#EXT-X-MAP:URI=\"/init.mp4\"\n#EXTINF:4.0,\nseg1.m4s\n#EXTINF:4.0,\nhttps://other.example.net/x/seg2.m4s?sig=a&b=c\n\n#EXTINF:4,\nhttp://192.168.1.1/admin\n#EXT-X-SESSION-DATA:DATA-ID=\"x\",URI=\"data:text/plain,hi\"\n";
        let out = rewrite(Kind::Hls, text, &at, &mut relayed).unwrap();
        assert_eq!(
            out,
            "#EXTM3U\n#EXT-X-VERSION:6\n#EXT-X-KEY:METHOD=AES-128,URI=\"http://127.0.0.1:9/relay/o/[https://cdn.example.org]/a/b/key.bin\",IV=0x1\n#EXT-X-MAP:URI=\"http://127.0.0.1:9/relay/o/[https://cdn.example.org]/init.mp4\"\n#EXTINF:4.0,\nhttp://127.0.0.1:9/relay/o/[https://cdn.example.org]/a/b/seg1.m4s\n#EXTINF:4.0,\nhttp://127.0.0.1:9/relay/o/[https://other.example.net]/x/seg2.m4s?sig=a&b=c\n\n#EXTINF:4,\nhttp://127.0.0.1:9/relay/o/[http://192.168.1.1]/admin\n#EXT-X-SESSION-DATA:DATA-ID=\"x\",URI=\"data:text/plain,hi\"\n"
        );
        // An address of another kind refuses the playlist.
        for other in [
            "file:///C:/secret.m4s",
            "#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"skd://key\"",
        ] {
            let text = format!("#EXTM3U\n{other}\n");
            assert!(
                rewrite(Kind::Hls, &text, &at, &mut relayed).is_err(),
                "{other}"
            );
        }
    }

    #[test]
    fn a_dash_playlist_s_whole_and_root_addresses_go_through_the_relay() {
        let at = Url::parse("https://cdn.example.org/m/song.mpd").unwrap();
        let text = r#"<?xml version="1.0"?>
<!-- <BaseURL>http://ignored.example/</BaseURL> -->
<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" xmlns:xlink="http://www.w3.org/1999/xlink" type="static">
  <BaseURL>https://media.example.net/a/</BaseURL>
  <Location>/m/song.mpd</Location>
  <Period xlink:href="https://other.example/period.xml">
    <AdaptationSet>
      <Representation id="flac" bandwidth="1">
        <BaseURL>rel/</BaseURL>
        <SegmentTemplate media="http://10.0.0.2/seg-$Number%05d$.mp4?a=1&amp;b=2" initialization='init-$RepresentationID$.mp4' startNumber="1"/>
        <SegmentList><SegmentURL media="/abs/1.mp4"/></SegmentList>
      </Representation>
    </AdaptationSet>
  </Period>
</MPD>"#;
        let out = rewrite(Kind::Dash, text, &at, &mut relayed).unwrap();
        for expected in [
            "<BaseURL>http://127.0.0.1:9/relay/o/[https://media.example.net]/a/</BaseURL>",
            "<Location>http://127.0.0.1:9/relay/o/[https://cdn.example.org]/m/song.mpd</Location>",
            r#"xlink:href="http://127.0.0.1:9/relay/o/[https://other.example]/period.xml""#,
            "<BaseURL>rel/</BaseURL>",
            r#"media="http://127.0.0.1:9/relay/o/[http://10.0.0.2]/seg-$Number%05d$.mp4?a=1&amp;b=2""#,
            "initialization='init-$RepresentationID$.mp4'",
            r#"<SegmentURL media="http://127.0.0.1:9/relay/o/[https://cdn.example.org]/abs/1.mp4"/>"#,
            // What is not an address is left as it is: the namespaces, comments, the rest.
            r#"xmlns:xlink="http://www.w3.org/1999/xlink""#,
            "<!-- <BaseURL>http://ignored.example/</BaseURL> -->",
            r#"startNumber="1""#,
        ] {
            assert!(out.contains(expected), "{expected}\n{out}");
        }
        assert!(
            rewrite(
                Kind::Dash,
                r#"<MPD><BaseURL>file:///etc/</BaseURL></MPD>"#,
                &at,
                &mut relayed
            )
            .is_err()
        );
    }

    #[test]
    fn a_playlist_is_told_by_its_type_its_address_and_its_start() {
        assert!(is_playlist("application/vnd.apple.mpegurl", "/x"));
        assert!(is_playlist("application/octet-stream", "/x/master.M3U8"));
        assert!(is_playlist("", "/song.mpd"));
        assert!(!is_playlist("audio/flac", "/song.flac"));
        assert_eq!(kind_of("\u{feff}#EXTM3U\n"), Some(Kind::Hls));
        assert_eq!(kind_of("<?xml version=\"1.0\"?>\n<MPD>"), Some(Kind::Dash));
        assert_eq!(kind_of("fLaC"), None);
    }

    #[test]
    fn the_first_pieces_of_a_timeline_template_are_named_in_the_order_they_are_asked() {
        let at = Url::parse("https://addon.example/m/song.mpd?x=1").unwrap();
        let text = r#"<?xml version="1.0"?>
<MPD><Period><AdaptationSet><Representation id="FLAC" bandwidth="900000" codecs="flac">
<SegmentTemplate timescale="44100" initialization="https://cdn.example/a/0.mp4?t=k&amp;u=2" media="https://cdn.example/a/$Number$.mp4?t=k&amp;u=2" startNumber="1">
<SegmentTimeline><S d="176400" r="1"/><S d="100000"/></SegmentTimeline></SegmentTemplate>
</Representation></AdaptationSet></Period></MPD>"#;
        let got: Vec<String> = first_pieces(text, &at, 3).iter().map(Url::to_string).collect();
        assert_eq!(
            got,
            [
                "https://cdn.example/a/0.mp4?t=k&u=2",
                "https://cdn.example/a/1.mp4?t=k&u=2",
                "https://cdn.example/a/2.mp4?t=k&u=2",
            ]
        );
    }

    #[test]
    fn relative_pieces_are_named_from_the_playlist_or_its_base_and_times_and_widths_are_filled() {
        let at = Url::parse("https://addon.example/m/song.mpd").unwrap();
        let text = r#"<MPD><BaseURL>seg/</BaseURL><Period><AdaptationSet>
<SegmentTemplate initialization="init-$RepresentationID$.mp4" media="$RepresentationID$/$Time$-$Number%05d$.m4s" duration="4" startNumber="7"/>
<Representation id="a1" bandwidth="1"/></AdaptationSet></Period></MPD>"#;
        let got: Vec<String> = first_pieces(text, &at, 3).iter().map(Url::to_string).collect();
        assert_eq!(
            got,
            [
                "https://addon.example/m/seg/init-a1.mp4",
                "https://addon.example/m/seg/a1/0-00007.m4s",
                "https://addon.example/m/seg/a1/4-00008.m4s",
            ]
        );
    }

    #[test]
    fn a_list_of_pieces_and_what_cannot_be_guessed() {
        let at = Url::parse("https://addon.example/m/song.mpd").unwrap();
        let list = r#"<MPD><SegmentList><Initialization sourceURL="i.mp4"/><SegmentURL media="1.m4s"/><SegmentURL media="file:///etc/passwd"/><SegmentURL media="2.m4s"/></SegmentList></MPD>"#;
        let got: Vec<String> = first_pieces(list, &at, 3).iter().map(Url::to_string).collect();
        assert_eq!(
            got,
            ["https://addon.example/m/i.mp4", "https://addon.example/m/1.m4s", "https://addon.example/m/2.m4s"]
        );
        // One file with byte ranges, and nonsense: nothing is guessed.
        assert!(first_pieces("<MPD><BaseURL>a.flac</BaseURL><SegmentBase indexRange=\"0-9\"/></MPD>", &at, 3).is_empty());
        assert!(first_pieces("not a playlist", &at, 3).is_empty());
    }

    #[test]
    fn a_hostile_width_does_not_make_a_number_enormous() {
        let at = Url::parse("https://addon.example/m/song.mpd").unwrap();
        let text = r#"<MPD><SegmentTemplate initialization="i-$Number%0999999999999d$.mp4" media="m-$Number%0999999999999d$.m4s" duration="4"/></MPD>"#;
        let got = first_pieces(text, &at, 3);
        assert_eq!(got.len(), 3);
        assert!(got.iter().all(|u| u.as_str().len() < 120), "{got:?}");
        assert_eq!(fill("$Number%0999999999999d$", "", "", 7, 0).len(), MOST_WIDTH);
        assert_eq!(fill("$Time%05d$", "", "", 0, 42), "00042");
    }
}
