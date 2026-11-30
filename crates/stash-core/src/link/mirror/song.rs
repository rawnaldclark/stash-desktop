//! A song on the mirror's wire (stash-player `docs/sync-v1.md` §2.1): the library file's Song plus `phoneOnly`, read with
//! exactly the web player's rules (`src/lib/library/backup.ts` `cleanItem`, `src/lib/sync/wire.ts` `songIn`) and written as
//! its `songOut` does with four covers at most (`mirror-wire.ts` `mSongOut`).
//!
//! Identity hangs on this: a title or an artist cleaned one character differently here than on the web is another key, and the
//! same song then shows twice on every device. So the text cleaning is the web's `cleanText` step for step (its unsafe
//! characters, JavaScript's `\s`, a cut by code points), not [`crate::identity::clean_text`], and the key is worked out again
//! from the cleaned words, never taken from the wire.

use serde_json::{Map, Value, json};

use crate::identity::{SongLike, descriptor_key, js_space};

/// Text fields' limits (the web's `LIMITS`).
const TEXT: usize = 300;
const ID: usize = 200;
const URL: usize = 2_048;
const ARTWORK: usize = 8;
const MAX_REFS: usize = 16;
const MAX_DURATION_MS: f64 = 24.0 * 3_600_000.0;
const MAX_SIDE: f64 = 20_000.0;
/// Covers a mirrored song carries at most (`mSongOut`).
pub const WIRE_ART: usize = 4;

/// One cover: an https address and, when given, its size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Art {
    pub url: String,
    pub width: Option<i64>,
    pub height: Option<i64>,
}

/// A song as the mirror keeps it (the web's `MSong`: a library item, its key worked out here).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MSong {
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub duration_ms: Option<i64>,
    /// Twelve letters and digits, upper case.
    pub isrc: Option<String>,
    /// Source → that source's id for it, at most 16.
    pub refs: Vec<(String, String)>,
    pub artwork: Vec<Art>,
    pub album_refs: Vec<(String, String)>,
    pub artist_refs: Vec<(String, String)>,
    /// Not on the mirror's wire; `now` when read.
    pub added_at: i64,
    /// `descriptorKey` of the cleaned words and ISRC.
    pub key: String,
    /// Only the phone can play it (a file there): kept in playlists, never played here.
    pub phone_only: bool,
}

impl SongLike for MSong {
    fn title(&self) -> &str {
        &self.title
    }
    fn artist(&self) -> &str {
        &self.artist
    }
    fn isrc(&self) -> Option<&str> {
        self.isrc.as_deref()
    }
    fn stored_key(&self) -> Option<&str> {
        Some(&self.key)
    }
}

impl MSong {
    /// A song made here (from a library row): words cleaned as a reader would clean them, the key worked out.
    pub fn new(title: &str, artist: &str, isrc: Option<&str>) -> Option<MSong> {
        let title = clean_text(title, TEXT);
        let artist = clean_text(artist, TEXT);
        if title.is_empty() || artist.is_empty() {
            return None;
        }
        let mut s = MSong {
            title,
            artist,
            isrc: isrc.and_then(isrc_of_text),
            ..MSong::default()
        };
        s.rekey();
        Some(s)
    }

    /// Works the key out again from the words and the ISRC.
    pub fn rekey(&mut self) {
        self.key = descriptor_key(&self.title, &self.artist, self.isrc.as_deref());
    }
}

/// The web's unsafe characters (`contract.ts` `UNSAFE_RANGES`): C0 and C1 controls, the Arabic letter mark, zero-width
/// characters and bidi marks, line and paragraph separators, embeddings and overrides, invisible operators and isolates, the
/// byte order mark.
fn unsafe_char(c: char) -> bool {
    matches!(c as u32, 0x00..=0x1f | 0x7f..=0x9f | 0x61c | 0x200b..=0x200f | 0x2028..=0x202e | 0x2060..=0x2069 | 0xfeff)
}

/// The web's `cleanText`: every unsafe character a space, every run of JavaScript white space one space, trimmed, cut at `max`
/// code points (and not trimmed again after the cut, as the web doesn't).
pub fn clean_text(s: &str, max: usize) -> String {
    let mut out = String::with_capacity(s.len());
    let mut gap = false;
    for c in s.chars() {
        if unsafe_char(c) || js_space(c) {
            gap = true;
            continue;
        }
        if gap && !out.is_empty() {
            out.push(' ');
        }
        gap = false;
        out.push(c);
    }
    match out.char_indices().nth(max) {
        Some((cut, _)) => out[..cut].to_string(),
        None => out,
    }
}

/// A JSON number that is a safe integer (JavaScript's `Number.isSafeInteger`: `1.0` and `1e3` are integers, `1.5` and
/// `"1"` are not).
pub fn safe_int(v: &Value) -> Option<i64> {
    const MAX_SAFE: i64 = 9_007_199_254_740_991;
    if let Some(i) = v.as_i64() {
        return (-MAX_SAFE..=MAX_SAFE).contains(&i).then_some(i);
    }
    let f = v.as_f64()?;
    (f.is_finite() && f.fract() == 0.0 && f.abs() <= MAX_SAFE as f64).then_some(f as i64)
}

/// A finite JSON number.
fn number(v: Option<&Value>) -> Option<f64> {
    v?.as_f64().filter(|f| f.is_finite())
}

/// JavaScript's `Math.round` for the positive values it is used on here.
fn round(f: f64) -> i64 {
    (f + 0.5).floor() as i64
}

fn text(v: Option<&Value>, max: usize) -> Option<String> {
    let t = clean_text(v?.as_str()?, max);
    (!t.is_empty()).then_some(t)
}

fn isrc_of_text(t: &str) -> Option<String> {
    (t.len() == 12 && t.bytes().all(|b| b.is_ascii_alphanumeric())).then(|| t.to_ascii_uppercase())
}

/// The web's `ids`: source names of 1–64 of `A–Z a–z 0–9 . _ -`, ids cleaned text, at most 16.
fn ids(v: Option<&Value>) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let Some(map) = v.and_then(Value::as_object) else {
        return out;
    };
    for (k, id) in map {
        let key_ok = (1..=64).contains(&k.len()) && k.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
        let Some(id) = id.as_str().filter(|_| key_ok) else {
            continue;
        };
        let c = clean_text(id, ID);
        if c.is_empty() || out.len() >= MAX_REFS {
            continue;
        }
        out.push((k.clone(), c));
    }
    out
}

/// The web's `isAllowedUrl` without local hosts: https with a host, no credentials, no controls, spaces or backslashes.
pub fn allowed_url(u: &str) -> bool {
    let units = u.encode_utf16().count();
    if units == 0 || units > URL {
        return false;
    }
    if u.chars().any(|c| (c as u32) <= 0x20 || (0x7f..=0x9f).contains(&(c as u32)) || c == '\\') {
        return false;
    }
    let Ok(url) = url::Url::parse(u) else {
        return false;
    };
    if !url.username().is_empty() || url.password().is_some() {
        return false;
    }
    url.scheme() == "https" && url.host_str().is_some_and(|h| !h.is_empty())
}

fn side(v: Option<&Value>) -> Option<i64> {
    number(v).filter(|f| *f > 0.0 && *f <= MAX_SIDE).map(round)
}

/// One Song from the wire, read with the library file's rules, or None (no title or no artist, not an object).
pub fn song_in(v: &Value, now: i64) -> Option<MSong> {
    let o = v.as_object()?;
    let title = text(o.get("title"), TEXT)?;
    let artist = text(o.get("artist"), TEXT)?;
    let added_at = number(o.get("addedAt")).filter(|f| *f > 0.0 && *f < 1e14).map(round).unwrap_or(now);
    let artwork = o
        .get("artwork")
        .and_then(Value::as_array)
        .map(|art| {
            art.iter()
                .take(ARTWORK)
                .filter_map(|a| {
                    let a = a.as_object()?;
                    let url = a.get("url")?.as_str().filter(|u| allowed_url(u))?;
                    Some(Art { url: url.to_string(), width: side(a.get("width")), height: side(a.get("height")) })
                })
                .collect()
        })
        .unwrap_or_default();
    let mut s = MSong {
        title,
        artist,
        album: text(o.get("album"), TEXT),
        duration_ms: number(o.get("durationMs")).filter(|f| *f > 0.0 && *f <= MAX_DURATION_MS).map(round),
        isrc: o.get("isrc").and_then(Value::as_str).and_then(isrc_of_text),
        refs: ids(o.get("refs")),
        artwork,
        album_refs: ids(o.get("albumRefs")),
        artist_refs: ids(o.get("artistRefs")),
        added_at,
        key: String::new(),
        phone_only: o.get("phoneOnly") == Some(&Value::Bool(true)),
    };
    s.rekey();
    Some(s)
}

fn refs_out(refs: &[(String, String)]) -> Value {
    Value::Object(refs.iter().map(|(k, v)| (k.clone(), Value::String(v.clone()))).collect())
}

/// A song as a Song (sync-v1 §2.1): what identifies it and where a source finds it, never a stream address, a path or a
/// download state; at most `max_art` https covers.
pub fn song_out_with(s: &MSong, max_art: usize) -> Value {
    let mut o = Map::new();
    o.insert("title".into(), json!(s.title));
    o.insert("artist".into(), json!(s.artist));
    if let Some(a) = s.album.as_deref().filter(|a| !a.is_empty()) {
        o.insert("album".into(), json!(a));
    }
    if let Some(d) = s.duration_ms.filter(|d| *d > 0) {
        o.insert("durationMs".into(), json!(d));
    }
    if let Some(i) = s.isrc.as_deref().filter(|i| !i.is_empty()) {
        o.insert("isrc".into(), json!(i));
    }
    if !s.refs.is_empty() {
        o.insert("refs".into(), refs_out(&s.refs));
    }
    let art: Vec<Value> = s
        .artwork
        .iter()
        .filter(|a| a.url.starts_with("https://"))
        .take(max_art)
        .map(|a| {
            let mut x = Map::new();
            x.insert("url".into(), json!(a.url));
            if let Some(w) = a.width.filter(|w| *w != 0) {
                x.insert("width".into(), json!(w));
            }
            if let Some(h) = a.height.filter(|h| *h != 0) {
                x.insert("height".into(), json!(h));
            }
            Value::Object(x)
        })
        .collect();
    if !art.is_empty() {
        o.insert("artwork".into(), Value::Array(art));
    }
    if !s.album_refs.is_empty() {
        o.insert("albumRefs".into(), refs_out(&s.album_refs));
    }
    if !s.artist_refs.is_empty() {
        o.insert("artistRefs".into(), refs_out(&s.artist_refs));
    }
    if s.phone_only {
        o.insert("phoneOnly".into(), Value::Bool(true));
    }
    Value::Object(o)
}

/// A mirrored song on the wire: four covers at most.
pub fn song_out(s: &MSong) -> Value {
    song_out_with(s, WIRE_ART)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_cleaned_as_the_web_cleans_it() {
        assert_eq!(clean_text("  Night \t\n drive  ", 100), "Night drive");
        // The web's invisible operators are unsafe too (identity::clean_text keeps them).
        assert_eq!(clean_text("a\u{2062}b", 100), "a b");
        // JavaScript's \s takes U+FEFF; U+0085 is a control: both a space.
        assert_eq!(clean_text("a\u{FEFF}\u{0085}b", 100), "a b");
        // The cut is by code points, and what it leaves is not trimmed again.
        assert_eq!(clean_text("ab cdef", 3), "ab ");
        assert_eq!(clean_text("😀😀😀", 2), "😀😀");
    }

    #[test]
    fn a_song_is_read_by_the_library_file_s_rules_and_keyed_from_its_cleaned_words() {
        let v = json!({
            "title": " Pink\u{2062}+ White ", "artist": "Frank Ocean", "isrc": "usum71607009", "key": "bogus",
            "refs": { "youtube": "uzS3WG6__G4", "bad key!": "x", "empty": "  " },
            "artwork": [{ "url": "http://x.example/a.jpg" }, { "url": "https://x.example/b.jpg", "width": 480.4, "height": 0 }],
            "durationMs": 0, "addedAt": "1", "phoneOnly": "true"
        });
        let s = song_in(&v, 7).unwrap();
        assert_eq!(s.title, "Pink + White");
        assert_eq!(s.isrc.as_deref(), Some("USUM71607009"));
        assert_eq!(s.key, "isrc:USUM71607009");
        assert_eq!(s.refs, vec![("youtube".into(), "uzS3WG6__G4".into())]);
        assert_eq!(s.artwork, vec![Art { url: "https://x.example/b.jpg".into(), width: Some(480), height: None }]);
        assert_eq!((s.duration_ms, s.added_at, s.phone_only), (None, 7, false));
        assert!(song_in(&json!({ "title": " \u{200B} ", "artist": "X" }), 1).is_none());
        assert!(song_in(&json!({ "title": "T" }), 1).is_none());
    }

    #[test]
    fn a_song_out_names_no_path_and_at_most_four_covers() {
        let mut s = MSong::new("Ivy", "Frank Ocean", None).unwrap();
        s.artwork = (0..6).map(|i| Art { url: format!("https://x.example/{i}.jpg"), width: None, height: None }).collect();
        let out = song_out(&s);
        assert_eq!(out["artwork"].as_array().unwrap().len(), 4);
        assert_eq!(out.as_object().unwrap().keys().filter(|k| !["title", "artist", "artwork"].contains(&k.as_str())).count(), 0);
    }

    #[test]
    fn safe_integers_are_javascript_s() {
        assert_eq!(safe_int(&json!(1)), Some(1));
        assert_eq!(safe_int(&serde_json::from_str::<Value>("1.0").unwrap()), Some(1));
        assert_eq!(safe_int(&serde_json::from_str::<Value>("1e3").unwrap()), Some(1000));
        assert_eq!(safe_int(&json!(1.5)), None);
        assert_eq!(safe_int(&json!("1")), None);
        assert_eq!(safe_int(&json!(9_007_199_254_740_992_i64)), None);
    }
}
