//! Which song is which. A library that takes songs from files, add-ons, a phone and a web page has to know when two
//! of them are one song, so a like made on the phone lands on the file already on this computer.
//!
//! The rule is the one the Stash web player and the Android app use, so a library moved between them stays one
//! library: a song's identity is its words (title and artist, folded), or its ISRC when it has one; the same words
//! with and without an ISRC are one song; the same words with two different ISRCs are two recordings.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;
use unicode_normalization::UnicodeNormalization;

/// A mark (`\p{M}`: what accents and other combining signs are).
static MARKS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\p{M}+").expect("a valid pattern"));
/// A run of anything that is neither a letter (`\p{L}`) nor a number (`\p{N}`).
static NOT_WORDS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^\p{L}\p{N}]+").expect("a valid pattern"));
/// One letter or number.
static WORD_CHAR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[\p{L}\p{N}]$").expect("a valid pattern"));

/// Text as identity compares it: accents and case gone, a bracketed "feat." credit gone, everything that is not a
/// letter or a digit a single space. "Beyoncé" is "beyonce"; "Song (feat. X) [Live]" is "song live".
///
/// Only a bracket that starts with "feat", "ft" or "featuring" as a whole word is dropped: "(Live)", "(Remastered
/// 2011)" and "(Acoustic)" are other recordings or other titles and stay.
///
/// Step for step the web player's `fold` (`src/lib/identity.ts`), which the phone ports too, so the three key a song
/// alike (`tests/fixtures/sync-identity-vectors.json`): NFKD, marks (`\p{M}`) dropped, lower-cased, each featuring
/// credit dropped with the white space before it (`\s*[(\[]\s*(?:featuring|feat|ft)(?![\p{L}\p{N}])\.?[^)\]]*[)\]]`,
/// where `\s` is JavaScript's), every run of what isn't `\p{L}` or `\p{N}` one space, trimmed.
pub fn fold(text: &str) -> String {
    let decomposed: String = text.nfkd().collect();
    let plain = MARKS.replace_all(&decomposed, "").to_lowercase();
    let chars: Vec<char> = plain.chars().collect();
    let mut kept = String::with_capacity(plain.len());
    let mut at = 0;
    while at < chars.len() {
        // A credit's match starts at the white space before its bracket, if any: the whole run goes with it.
        let mut bracket = at;
        while bracket < chars.len() && js_space(chars[bracket]) {
            bracket += 1;
        }
        if let Some(end) = feat_bracket(&chars, bracket) {
            at = end;
            continue;
        }
        kept.push(chars[at]);
        at += 1;
    }
    NOT_WORDS.replace_all(&kept, " ").trim_matches(' ').to_string()
}

/// JavaScript's `\s`: its WhiteSpace (tab, vertical tab, form feed, U+FEFF and every space separator) and its line
/// terminators. Not Rust's `char::is_whitespace`, which takes U+0085 and leaves U+FEFF.
pub(crate) fn js_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{0B}' | '\u{0C}' | '\r' | ' ' | '\u{A0}' | '\u{1680}' | '\u{2000}'..='\u{200A}'
            | '\u{2028}' | '\u{2029}' | '\u{202F}' | '\u{205F}' | '\u{3000}' | '\u{FEFF}'
    )
}

fn word_char(c: char) -> bool {
    let mut buf = [0u8; 4];
    WORD_CHAR.is_match(c.encode_utf8(&mut buf))
}

/// When a bracketed featuring credit opens at `at`: the place just after its closing bracket.
fn feat_bracket(chars: &[char], at: usize) -> Option<usize> {
    if !matches!(chars.get(at)?, '(' | '[') {
        return None;
    }
    let mut word = at + 1;
    while chars.get(word).is_some_and(|c| js_space(*c)) {
        word += 1;
    }
    let after = ["featuring", "feat", "ft"].iter().find_map(|marker| {
        let end = word + marker.chars().count();
        let same = chars.get(word..end)?.iter().copied().eq(marker.chars());
        // A whole word: "ft" in "(ftw)" or "feat" in "(feather)" is not a credit.
        let whole = !chars.get(end).is_some_and(|c| word_char(*c));
        (same && whole).then_some(end)
    })?;
    let close = chars[after..].iter().position(|c| matches!(c, ')' | ']'))?;
    Some(after + close + 1)
}

/// A song's words as one key: folded title, a bar, folded artist.
pub fn words_key(title: &str, artist: &str) -> String {
    format!("{}|{}", fold(title), fold(artist))
}

// ------------------------------------------------------------------------------------------------ sync identity

/// A song as sync-v1 names it (stash-player `docs/sync-v1.md` "Track identity", the web's `identity.ts`): its words, its ISRC
/// when it has one, and the key another device stored for it when it came with one.
pub trait SongLike {
    fn title(&self) -> &str;
    fn artist(&self) -> &str;
    /// As given, any case; an empty one is none.
    fn isrc(&self) -> Option<&str> {
        None
    }
    /// The key it was stored under (`isrc:…` or the words' key), when it came with one; an empty one is none.
    fn stored_key(&self) -> Option<&str> {
        None
    }
}

/// A song by its words, ISRC and stored key: the plain [`SongLike`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SongWords {
    pub title: String,
    pub artist: String,
    pub isrc: Option<String>,
    pub key: Option<String>,
}

impl SongLike for SongWords {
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
        self.key.as_deref()
    }
}

/// A song as an import describes it: its words and its ISRC.
impl SongLike for crate::import::Song {
    fn title(&self) -> &str {
        &self.title
    }
    fn artist(&self) -> &str {
        &self.artist
    }
    fn isrc(&self) -> Option<&str> {
        self.isrc.as_deref()
    }
}

/// A song's words alone, whatever its ISRC: folded "title|artist" (the web's `textKey`; the same as [`words_key`]).
pub fn text_key(title: &str, artist: &str) -> String {
    words_key(title, artist)
}

/// A song's key: `isrc:<ISRC upper-cased>` when it has an ISRC, else its words' key (the web's `descriptorKey`).
pub fn descriptor_key(title: &str, artist: &str, isrc: Option<&str>) -> String {
    match isrc.filter(|i| !i.is_empty()) {
        Some(i) => format!("isrc:{}", i.to_uppercase()),
        None => text_key(title, artist),
    }
}

/// The song's stored key, else its [`descriptor_key`].
pub fn key_of(s: &impl SongLike) -> String {
    match s.stored_key().filter(|k| !k.is_empty()) {
        Some(k) => k.to_string(),
        None => descriptor_key(s.title(), s.artist(), s.isrc()),
    }
}

/// The song's ISRC, upper-cased: its own, else the one its stored `isrc:` key names; None when it has none.
pub fn isrc_of(s: &impl SongLike) -> Option<String> {
    if let Some(i) = s.isrc().filter(|i| !i.is_empty()) {
        return Some(i.to_uppercase());
    }
    key_of(s).strip_prefix("isrc:").filter(|i| !i.is_empty()).map(str::to_string)
}

/// One song under two keys: the same key, or the same words with ISRCs that don't disagree (one of the two has none). Two
/// different ISRCs stay two recordings.
pub fn same_song(a: &impl SongLike, b: &impl SongLike) -> bool {
    if key_of(a) == key_of(b) {
        return true;
    }
    if text_key(a.title(), a.artist()) != text_key(b.title(), b.artist()) {
        return false;
    }
    isrc_of(a).is_none() || isrc_of(b).is_none()
}

/// A lookup by [`same_song`] that stays fast for a big library (the web's `songIndex`): its own key first, then the same
/// words with an ISRC that doesn't disagree, the first such entry added.
pub struct SongIndex<T> {
    by_key: HashMap<String, T>,
    by_text: HashMap<String, Vec<(Option<String>, T)>>,
}

impl<T: Clone> Default for SongIndex<T> {
    fn default() -> Self {
        SongIndex { by_key: HashMap::new(), by_text: HashMap::new() }
    }
}

impl<T: Clone> SongIndex<T> {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add(&mut self, s: &impl SongLike, v: T) {
        self.by_key.entry(key_of(s)).or_insert_with(|| v.clone());
        self.by_text.entry(text_key(s.title(), s.artist())).or_default().push((isrc_of(s), v));
    }

    /// The value of the song in the index that is the same song as `s`, or None.
    pub fn find(&self, s: &impl SongLike) -> Option<&T> {
        if let Some(hit) = self.by_key.get(&key_of(s)) {
            return Some(hit);
        }
        let isrc = isrc_of(s);
        self.by_text
            .get(&text_key(s.title(), s.artist()))?
            .iter()
            .find(|(theirs, _)| theirs.is_none() || isrc.is_none())
            .map(|(_, v)| v)
    }

    pub fn has(&self, s: &impl SongLike) -> bool {
        self.find(s).is_some()
    }
}

/// Pairs each of `ys` with an item of `xs` that is the same song, by occurrence (the web's `matchOccurrences`): in `ys`
/// order, each takes the first (lowest) item of `xs` not taken yet. Per `ys` item, its place in `xs`, or None. Repeats of
/// one song pair first with first.
pub fn match_occurrences<X: SongLike, Y: SongLike>(xs: &[X], ys: &[Y]) -> Vec<Option<usize>> {
    let mut by_key: HashMap<String, Vec<usize>> = HashMap::new();
    let mut by_text: HashMap<String, Vec<usize>> = HashMap::new();
    let isrcs: Vec<Option<String>> = xs.iter().map(isrc_of).collect();
    for (i, x) in xs.iter().enumerate() {
        by_key.entry(key_of(x)).or_default().push(i);
        by_text.entry(text_key(x.title(), x.artist())).or_default().push(i);
    }
    let mut taken = vec![false; xs.len()];
    ys.iter()
        .map(|y| {
            let y_isrc = isrc_of(y);
            let mut best = by_key.get(&key_of(y)).and_then(|is| is.iter().copied().find(|i| !taken[*i]));
            for &i in by_text.get(&text_key(y.title(), y.artist())).map(Vec::as_slice).unwrap_or_default() {
                if best.is_some_and(|b| i >= b) {
                    break;
                }
                if !taken[i] && (isrcs[i].is_none() || y_isrc.is_none()) {
                    best = Some(i);
                    break;
                }
            }
            if let Some(b) = best {
                taken[b] = true;
            }
            best
        })
        .collect()
}

/// An ISRC as kept: twelve letters and digits, upper case. Anything else is not an ISRC.
pub fn isrc(text: &str) -> Option<String> {
    (text.len() == 12 && text.bytes().all(|b| b.is_ascii_alphanumeric()))
        .then(|| text.to_ascii_uppercase())
}

/// Whether two songs with the same words are one song by their ISRCs: yes, unless both have one and they differ.
pub fn isrcs_agree(a: Option<&str>, b: Option<&str>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
        _ => true,
    }
}

/// Text from outside (a file someone hands over, an add-on's answer) made fit to keep and show: control characters
/// and the characters that turn text around are taken out, runs of white space become one space, and it is cut to
/// `max` characters.
pub fn clean_text(text: &str, max: usize) -> String {
    let safe: String = text
        .chars()
        .map(|c| {
            // Characters that turn text around or hide in it: bidi marks, embeddings, overrides and isolates,
            // zero-width characters, line and paragraph separators, the byte order mark.
            let turns_text = matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2028}' | '\u{2029}' | '\u{2060}' | '\u{2066}'..='\u{2069}' | '\u{061C}' | '\u{FEFF}');
            if c.is_control() || turns_text { ' ' } else { c }
        })
        .collect();
    let mut out = String::with_capacity(safe.len());
    for word in safe.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    match out.char_indices().nth(max) {
        Some((cut, _)) => out[..cut].trim_end().to_string(),
        None => out,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folding_keeps_what_makes_a_recording_and_drops_what_does_not() {
        assert_eq!(fold("Pink + White"), "pink white");
        assert_eq!(fold("Beyoncé"), "beyonce");
        assert_eq!(fold("  HALO!! "), "halo");
        // The ligature and the full-width letters are the same letters.
        assert_eq!(fold("ﬁre Ｗalk"), "fire walk");
        // A featuring credit in brackets is decoration, whatever the bracket and the spelling.
        assert_eq!(fold("Song (feat. Someone Else)"), "song");
        assert_eq!(fold("Song [ft Someone] (Live)"), "song live");
        assert_eq!(fold("Song (Featuring A & B)"), "song");
        assert_eq!(fold("Song ( FEAT. A )"), "song");
        // Everything else in brackets is part of what the song is.
        assert_eq!(fold("Dance (Without You)"), "dance without you");
        assert_eq!(fold("Song (Remastered 2011)"), "song remastered 2011");
        // The marker must be a whole word at the start of the bracket.
        assert_eq!(fold("Bird (Feather)"), "bird feather");
        assert_eq!(fold("Win (ftw)"), "win ftw");
        assert_eq!(fold("Song (with feat. inside)"), "song with feat inside");
        // A bracket that never closes is not a credit.
        assert_eq!(fold("Song (feat. Someone"), "song feat someone");
        // Other scripts are letters too.
        assert_eq!(fold("夜に駆ける"), "夜に駆ける");
        assert_eq!(fold(""), "");
    }

    #[test]
    fn a_song_is_its_words_and_isrcs_only_part_two_recordings() {
        assert_eq!(
            words_key("Pink + White", "Frank Ocean"),
            "pink white|frank ocean"
        );
        assert_eq!(
            words_key("Halo (feat. X)", "BEYONCÉ"),
            words_key("halo", "Beyonce")
        );
        assert_eq!(isrc("usum71607009").as_deref(), Some("USUM71607009"));
        assert_eq!(isrc("USUM7160700"), None);
        assert_eq!(isrc("USUM-1607009"), None);
        assert!(isrcs_agree(Some("USUM71607009"), None));
        assert!(isrcs_agree(None, None));
        assert!(isrcs_agree(Some("usum71607009"), Some("USUM71607009")));
        assert!(!isrcs_agree(Some("USUM71607009"), Some("GBAAA0000001")));
    }

    #[test]
    fn a_credit_goes_with_the_space_before_it_and_leaves_nothing_in_its_place() {
        // As the web's regular expression replaces it: with nothing, so what follows the bracket joins what came before.
        assert_eq!(fold("Song (feat. X)Remix"), "songremix");
        assert_eq!(fold("Song \t (feat. X) Remix"), "song remix");
        // A letter by its general category (`\p{L}`), not Rust's `is_alphabetic`: a negative circled letter is a symbol.
        assert_eq!(fold("A\u{1F150}B"), "a b");
    }

    #[test]
    fn occurrences_pair_first_with_first_and_keep_two_recordings_apart() {
        let s = |title: &str, isrc: Option<&str>| SongWords {
            title: title.into(),
            artist: "Frank Ocean".into(),
            isrc: isrc.map(str::to_string),
            key: None,
        };
        let xs = [s("Ivy", None), s("Pink + White", Some("USUM71607009")), s("Ivy", None)];
        let ys = [s("ivy", None), s("Pink + White", None), s("Ivy", None), s("Ivy", None), s("Pink + White", Some("GBAAA0000001"))];
        assert_eq!(match_occurrences(&xs, &ys), vec![Some(0), Some(1), Some(2), None, None]);
        // An ISRC match is taken before an earlier song with the same words only when nothing earlier fits.
        let xs = [s("Song", Some("USUM00000001")), s("Song", None)];
        let ys = [s("Song", Some("USUM00000002")), s("Song", Some("USUM00000001"))];
        assert_eq!(match_occurrences(&xs, &ys), vec![Some(1), Some(0)]);
    }

    #[test]
    fn text_from_outside_is_made_fit_to_keep() {
        assert_eq!(clean_text("  Night \t\n drive  ", 100), "Night drive");
        assert_eq!(
            clean_text("evil\u{202E}txt\u{0000}.mp3", 100),
            "evil txt .mp3"
        );
        assert_eq!(clean_text("abcdef", 3), "abc");
        assert_eq!(clean_text("ab cdef", 3), "ab");
        assert_eq!(clean_text("\u{0007}", 10), "");
    }
}
