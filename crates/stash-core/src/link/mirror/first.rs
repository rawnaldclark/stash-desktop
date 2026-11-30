//! The first merge of a kind (stash-player `docs/sync-v1.md` §7.4, §11.6), pure, as the web player's `first-merge.ts`: the
//! counts the likes question shows, which of this computer's playlists become the space's ("same songs = one"), the name
//! this computer's copy takes when two playlists with one name stay two, and whose `joined` mark a device waits for before
//! its first merge of likes.

use super::wire::Dir;
use crate::identity::{SongLike, fold, match_occurrences};

/// The counts the first-merge question shows; `both` pairs songs by occurrence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Counts {
    pub a: usize,
    pub b: usize,
    pub both: usize,
    pub combined: usize,
    pub only_a: usize,
    pub only_b: usize,
}

pub fn first_merge_counts<A: SongLike, B: SongLike>(a: &[A], b: &[B]) -> Counts {
    let both = match_occurrences(a, b).iter().filter(|i| i.is_some()).count();
    Counts { a: a.len(), b: b.len(), both, combined: a.len() + b.len() - both, only_a: a.len() - both, only_b: b.len() - both }
}

/// A playlist name's length at most, in UTF-16 units (sync-v1 §8).
pub const MAX_PLAYLIST_NAME: usize = 100;

/// The first `n` UTF-16 units of `s`, one fewer when the cut would split a surrogate pair.
pub fn cut_units(s: &str, n: usize) -> String {
    let mut out = String::new();
    let mut units = 0;
    for c in s.chars() {
        let w = c.len_utf16();
        if units + w > n {
            break;
        }
        units += w;
        out.push(c);
    }
    out
}

/// "Combine" keeps two playlists with one name as two: this device's copy becomes "Night drive (computer)", then
/// "(computer 2)", "(computer 3)"… (the web's rule, with its word for itself). Names compare folded; the name is cut so name and
/// suffix fit 100 UTF-16 units, never splitting a pair.
pub fn combined_name(name: &str, taken: &[String], word: &str) -> String {
    let t: std::collections::HashSet<String> = taken.iter().map(|n| fold(n)).collect();
    if !t.contains(&fold(name)) {
        return name.to_string();
    }
    let mut n = 1;
    loop {
        let suffix = if n == 1 { format!(" ({word})") } else { format!(" ({word} {n})") };
        let units = suffix.encode_utf16().count();
        let c = cut_units(name, MAX_PLAYLIST_NAME.saturating_sub(units)) + &suffix;
        if !t.contains(&fold(&c)) {
            return c;
        }
        n += 1;
    }
}

/// One of this computer's playlists, for [`adopt_playlists`]. `mirror_id`: it mirrors already (no candidate); `ro`: read-only.
#[derive(Debug, Clone, Copy)]
pub struct AdoptHere<'a, S> {
    pub name: &'a str,
    pub items: &'a [S],
    /// The followed mix's id, when it follows one.
    pub follow: Option<&'a str>,
    pub mirror_id: Option<&'a str>,
    pub ro: bool,
}

/// One of the space's (the account's) chosen playlists as this computer's view holds it. `items: None`: deleted.
#[derive(Debug, Clone, Copy)]
pub struct AdoptThere<'a, S> {
    pub id: &'a str,
    pub name: &'a str,
    pub items: Option<&'a [S]>,
    pub follow: Option<&'a str>,
    pub ro: bool,
}

/// "Same songs = one" (sync-v1 §7.4, the web's `adoptPlaylists`): at a first merge, which of this computer's playlists
/// *become* one of the space's instead of staying a second playlist beside it. Per playlist here (in the order given), the
/// mirror id it becomes, or None (both stay, and the naming rule applies as before).
///
/// - Candidates here: no mirror id, not read-only. There (in `playlists.ids` order): live, not read-only, and not some
///   playlist's here mirror id already.
/// - A match: the same folded name, the same follow (both none, or the same mix id), and every song here paired with a
///   distinct song there by [`match_occurrences`] (the first-merge counts' pairing): a sub-multiset, in any order. An empty
///   playlist matches.
/// - First fit wins: each playlist here in turn takes the first match there that no earlier one took.
pub fn adopt_playlists<A: SongLike, B: SongLike>(here: &[AdoptHere<'_, A>], there: &[AdoptThere<'_, B>]) -> Vec<Option<String>> {
    let mapped: std::collections::HashSet<&str> = here.iter().filter_map(|l| l.mirror_id).collect();
    let mut taken: std::collections::HashSet<&str> = std::collections::HashSet::new();
    here.iter()
        .map(|l| {
            if l.mirror_id.is_some() || l.ro {
                return None;
            }
            let name = fold(l.name);
            for t in there {
                let Some(items) = t.items else { continue };
                if t.ro || mapped.contains(t.id) || taken.contains(t.id) {
                    continue;
                }
                if fold(t.name) != name || t.follow != l.follow || l.items.len() > items.len() {
                    continue;
                }
                if match_occurrences(items, l.items).iter().any(Option::is_none) {
                    continue;
                }
                taken.insert(t.id);
                return Some(t.id.to_string());
            }
            None
        })
        .collect()
}

/// Whose `joined` mark to wait for before the first merge of likes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Wait {
    /// Join at once.
    No,
    /// That device's mark.
    For(String),
    /// The phone waits for the first browser's mark.
    AnyBrowser,
}

/// The §7.4 table of a space with no account. `web`: the asking side is a browser (else the phone); `phone`: the space's phone.
pub fn likes_join_wait(web: bool, me: &str, dir: Dir, by: Option<&str>, phone: Option<&str>, browsers: &[String]) -> Wait {
    let dev = |d: Option<&str>| d.map_or(Wait::No, |d| Wait::For(d.to_string()));
    if dir == Dir::Off {
        return Wait::No;
    }
    if web {
        return match dir {
            Dir::ToPhone => Wait::No, // it only sends
            Dir::ToWeb => dev(phone),
            _ if by == Some(me) => Wait::No,
            _ => dev(phone),
        };
    }
    if dir == Dir::ToWeb {
        return Wait::No; // the phone only sends
    }
    let by_browser = by.filter(|b| browsers.iter().any(|x| x == b));
    match (dir, by_browser) {
        (Dir::Both, b) => dev(b),
        (_, Some(b)) => Wait::For(b.to_string()),
        _ => Wait::AnyBrowser,
    }
}

/// The same question in an account's space (§11.6), where every device is equal: wait for the mark of the device that turned
/// likes on (`by`), unless it is this device, or `by` is unknown or no longer a member.
pub fn account_likes_wait(me: &str, by: Option<&str>, members: &[String]) -> Option<String> {
    by.filter(|b| *b != me && members.iter().any(|m| m == b)).map(str::to_string)
}
