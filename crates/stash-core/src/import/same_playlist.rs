//! Which of the library's playlists each playlist of a file is.
//!
//! One playlist goes by several ids. The phone's library file calls it by its number there (`app-12`), which another phone,
//! or the same one after Stash was installed again, gives to another playlist; by cable the phone sends it under an id of its
//! own (`custom_…`, `spotify-…`); and one that came through the listener's Stash account has an id made here (`desk-…`), which
//! the phone it was made on doesn't know. Told apart by those ids alone, every playlist of someone who signed in before bringing
//! the phone's library in would be there twice, on every device, and a second phone's file would pour its songs into whichever
//! playlists have its numbers.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};

use rusqlite::Connection;

use super::Playlist;
use crate::Result;
use crate::identity::{SongIndex, SongLike, clean_text, fold, key_of, match_occurrences, text_key};
use crate::link::mirror::engine::WORD;
use crate::link::mirror::library::{phone_list, playlist_songs};
use crate::link::mirror::record::{copies_of_lists, put_there_here};
use crate::link::mirror::song::MSong;

/// The phone's number (`app-12`) in an id that is one, with when the playlist was made ([`number_and_time`]) or without. Any
/// other id is one playlist's in every file.
pub(super) fn number(id: &str) -> Option<&str> {
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    let mut parts = id.strip_prefix("app-")?.split('-');
    let n = parts.next().filter(|n| digits(n))?;
    parts.all(digits).then(|| &id[.."app-".len() + n.len()])
}

/// The id a phone's playlist goes by when its number is another playlist's here: its number and when it was made. None when the
/// file doesn't say when.
pub(super) fn number_and_time(p: &Playlist) -> Option<String> {
    Some(format!("{}-{}", number(&p.external_id)?, p.created_at_ms?))
}

/// Whether `made_at_ms` is when a playlist's id says it was made: one given here (`desk-<ms>-12`), or in the web player, which ends in
/// the ms (in base 36). Any other time is one a phone gave it.
pub(super) fn made_with_its_id(id: &str, made_at_ms: i64) -> bool {
    let said = match id.strip_prefix("desk-") {
        Some(rest) => rest.split('-').next().and_then(|ms| ms.parse().ok()),
        None => id.len().checked_sub(8).and_then(|at| i64::from_str_radix(id.get(at..)?, 36).ok()),
    };
    said.is_some_and(|said: i64| said.abs_diff(made_at_ms) < 1_000)
}

/// Whether a list the phone keeps is one that nobody puts together: a service, or Stash on the phone, makes it and changes it by itself,
/// as its id says. All of Spotify's own lists begin with `37i9dQ` (Daily Mix, Discover Weekly, a chart, an artist's radio), which no
/// listener's playlist does; YouTube Music's mixes and radios with `RD`; SoundCloud's mixes with `mix_`, or with `h` when the phone had
/// to shorten it, which it never has to for a playlist; and there are the Stash Mixes.
///
/// A playlist with its name and its songs is what the listener kept of it, which it must not take for itself: next week all of its
/// songs are others. Of a phone's number nothing can be said.
pub(super) fn changes_by_itself(id: &str) -> bool {
    ["spotify-37i9dQ", "youtube-RD", "soundcloud-mix_", "soundcloud-h", "stash-mix-"].iter().any(|begins| id.starts_with(begins))
}

/// Whether the two are one playlist's id, which a number never is. By cable a phone puts `custom_web_` before the id of a playlist
/// it got from the web or from a computer's file, in its own file it doesn't.
fn one_id(a: &str, b: &str) -> bool {
    fn bare(id: &str) -> &str {
        id.strip_prefix("custom_web_").unwrap_or(id)
    }
    if a == b { number(a).is_none() } else { bare(a) == bare(b) && number(bare(a)).is_none() }
}

/// A playlist's name as two are compared: folded, or as a file's reader writes it when nothing of it is a letter or a digit ("🖤" is
/// not "🌙").
fn name_key(name: &str) -> String {
    let folded = fold(name);
    if folded.is_empty() { clean_text(name, 100) } else { folded }
}

/// The name a playlist had before the account made it the second of two: "Gym" of "Gym (computer)" and of "Gym (web 2)". None for any
/// other, which the listener gave it.
fn first_of_two(name: &str) -> Option<&str> {
    let (first, word) = name.strip_suffix(')')?.rsplit_once(" (")?;
    let (word, n) = word.split_once(' ').unwrap_or((word, "2"));
    (matches!(word, WORD | "web") && n.bytes().all(|b| b.is_ascii_digit())).then_some(first)
}

/// All that these songs go by: two playlists with none of it in both have no song in both.
fn keys(songs: &[impl SongLike]) -> HashSet<String> {
    songs.iter().flat_map(|s| [key_of(s), text_key(s.title(), s.artist())]).collect()
}

/// A playlist here.
struct Here {
    id: i64,
    /// Its name ([`name_key`]).
    name: String,
    /// The one it had before the account's ([`first_of_two`]).
    first_name: Option<String>,
    external_id: Option<String>,
    /// The account's id for it.
    mirror_id: Option<String>,
    /// It is in the account because another device put it there.
    from_another: bool,
    follow_id: Option<String>,
    created_at_ms: Option<i64>,
    updated_at_ms: Option<i64>,
    /// Whether it was changed here since the phone's file brought it in. None: no file of the phone's did, or it was before that was kept.
    changed: Option<bool>,
    /// Its songs are its own: no smart playlist, not a source's list.
    plain: bool,
    /// How many songs it has, with the files that have no tags ([`playlist_songs`] leaves them out).
    size: usize,
    /// The list of a phone's it is a copy of, made here or by another computer of the account's (sync-v1 §5.2 `from`).
    copy_of: Option<String>,
}

/// What says that a playlist of a file is one here, the surest last.
#[derive(Clone, Copy, PartialEq, PartialOrd)]
enum By {
    /// Its name and just its songs: a list the phone keeps, which another device had put in the account already.
    Same,
    /// When it was made, and its songs: renamed since.
    Time,
    /// Its name and its songs, or when it was made, with its number or alone then.
    Songs,
    /// Its name and when it was made: the phone writes the same time into its file and by cable.
    Date,
    /// The account's settings: this is another computer's copy of the list.
    Copy,
    /// Its id.
    Id,
    /// The account's id for it (`custom_sync_…`, as the phone calls a playlist it got from there), or the shared mix it follows.
    Account,
}

/// The songs of a playlist of the file and of one here.
struct Songs {
    /// How many are in both.
    both: usize,
    /// How many the two have, one in both counted once.
    either: usize,
    /// They have the same ones, but for files here that have no tags.
    same: bool,
}

impl Songs {
    fn of(held: &[MSong], here: &Here, theirs: &Playlist) -> Songs {
        let both = match_occurrences(held, &theirs.items).iter().flatten().count();
        let same = both == held.len() && both == theirs.items.len();
        Songs { both, either: here.size + theirs.items.len() - both, same }
    }
    /// How much of them is in both: 1 when they are all.
    fn alike(&self) -> f64 {
        if self.either == 0 { 1.0 } else { self.both as f64 / self.either as f64 }
    }
}

/// The songs of the playlists here, each read and its keys made when first asked for.
struct Held<'c> {
    conn: &'c Connection,
    songs: HashMap<i64, Vec<MSong>>,
    keys: HashMap<i64, HashSet<String>>,
}

impl Held<'_> {
    fn songs(&mut self, here: i64) -> Result<&[MSong]> {
        Ok(match self.songs.entry(here) {
            Entry::Occupied(read) => read.into_mut(),
            Entry::Vacant(unread) => unread.insert(playlist_songs(self.conn, here)?),
        })
    }
    fn keys(&mut self, here: i64) -> Result<&HashSet<String>> {
        if !self.keys.contains_key(&here) {
            let made = keys(self.songs(here)?);
            self.keys.insert(here, made);
        }
        Ok(&self.keys[&here])
    }
}

/// A playlist of the file (`theirs`) that may be the one here (`here`).
struct Pair<'p> {
    by: By,
    /// How much of all the songs of the two is in both: 1 when they are the same, 0 when it wasn't looked at.
    alike: f64,
    /// They have the same songs, as far as was looked at.
    same: bool,
    /// They have one name.
    named: bool,
    /// It is a list the phone keeps.
    kept: bool,
    theirs: &'p Playlist,
    here: &'p Here,
}

/// Which playlists here a file's are ([`playlists`]).
#[derive(Default)]
pub(super) struct Found {
    /// By the file's id for it, the playlist here that it is. One that is none of those here isn't in it.
    pub here: HashMap<String, i64>,
    /// Those that are there twice, by the ids of the copies: the other says what is in the playlist here.
    pub copies: HashSet<String>,
}

/// The playlists here that `theirs` are: all the file's playlists, with all their songs.
///
/// The surest go together first ([`By`]), then the closest, each once: of two with one name each finds its own, and a library that
/// has a playlist twice already ("Night drive" and "Night drive (computer)") gets no third.
///
/// - When it was made says so, whatever its songs are by now: with its number or its name. A whole second says it with its number
///   alone: when the app began to keep it (0.5.0), every playlist it had got one such time.
/// - One of its name is it when at least half of all the songs of the two are in both, or with its number half of the file's, or
///   when both have one such old time and a song in common.
/// - The account's of its name is it when one of the two has all songs of the other, too: either may be the newer. (Not when only
///   the account's lacks some and the file has a number for it: that may be a service's list.)
/// - Of those that leaves, one made then is it when at least half of all the songs of the two are in both (renamed since). With a
///   whole second only when one of the two has all songs of the other, too, and not when both have a number: a phone has many of
///   that time.
/// - A shared mix is the one that follows its link. When only one of the two is a mix (its owner stopped sharing), its id says so, or its
///   number with when it was made, and nothing else.
///
/// A phone's time for a playlist that is later than the one it has here is left out (the phone got it from the account), where the web
/// player writes that one down, too.
///
/// A list the phone keeps for a service (`kept_there`, [`phone_list`]) comes by cable, and its songs take the place of those here, but
/// for the listener's own ([`Library::import_mirroring`](crate::Library::import_mirroring)). So it is told otherwise:
///
/// - By its id, or as the account's settings say: another computer's copy of it.
/// - By when it was made, among the playlists that files brought, which don't say what the phone keeps: with its name, or alone when
///   no other was made then. With a whole second by its name, and half of all the songs or all of those here. Not when its songs or
///   its name were changed here since, unless it has just the list's songs and its name. (A new order is no change, nor is the
///   account's "Gym (computer)".) When nothing says whether it was changed, since another app's file or an earlier version brought
///   it: only when the list has all its songs, or was last changed when it was.
/// - Last, by its name and just its songs, among those that another device put in the account: the listener signed in first. Not when
///   it is a list that changes by itself ([`changes_by_itself`]).
///
/// Nor is a playlist of the listener's own the copy of such a list, but a file doesn't say which are the listener's own. One in the
/// phone's file is the copy of its name when half of the songs are in both, so an own one goes into it and is replaced with it by the
/// next cable; one in another player's file only when it has just the copy's songs.
pub(super) fn playlists(conn: &Connection, theirs: &[Playlist], kept_there: &HashSet<String>) -> Result<Found> {
    let (copies, mine) = (copies_of_lists(conn)?, put_there_here(conn)?);
    let all: Vec<Here> = conn
        .prepare(
            "SELECT id, name, external_id, mirror_id, follow_id, created_at_ms, updated_at_ms, rules IS NULL AND source_list IS NULL,
                    NULLIF(source_checked_ms, 0) <> updated_at_ms, (SELECT COUNT(*) FROM playlist_items WHERE playlist_id = playlists.id)
             FROM playlists ORDER BY position, id",
        )?
        .query_map([], |r| {
            let (name, external_id, mirror_id): (String, Option<String>, Option<String>) = (r.get(1)?, r.get(2)?, r.get(3)?);
            let another_s = mirror_id.as_ref().and_then(|mid| copies.get(mid));
            Ok(Here {
                id: r.get(0)?,
                name: name_key(&name),
                first_name: first_of_two(&name).map(name_key),
                copy_of: external_id.as_ref().filter(|id| phone_list(id)).or(another_s).cloned(),
                external_id,
                from_another: mirror_id.as_ref().is_some_and(|mid| !mine.contains(mid)),
                mirror_id,
                follow_id: r.get(4)?,
                created_at_ms: r.get(5)?,
                updated_at_ms: r.get(6)?,
                plain: r.get(7)?,
                changed: r.get(8)?,
                size: r.get::<_, i64>(9)? as usize,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;

    let mut times: HashMap<i64, (usize, usize)> = HashMap::new();
    theirs.iter().filter_map(|p| p.created_at_ms).for_each(|at| times.entry(at).or_default().0 += 1);
    all.iter().filter_map(|here| here.created_at_ms).for_each(|at| times.entry(at).or_default().1 += 1);

    let mut found = Found::default();
    let mut taken: HashMap<i64, &Playlist> = HashMap::new();
    let mut held = Held { conn, songs: HashMap::new(), keys: HashMap::new() };
    // By what they are called first; the songs only of those that leaves.
    for (from, to) in [(By::Copy, By::Account), (By::Songs, By::Date), (By::Same, By::Time)] {
        let mut pairs: Vec<Pair<'_>> = Vec::new();
        for p in theirs.iter().filter(|p| !found.here.contains_key(&p.external_id)) {
            let (id, name, its_number) = (p.external_id.as_str(), name_key(&p.name), number(&p.external_id));
            let kept = phone_list(id) || kept_there.contains(id);
            let mut its_keys: Option<HashSet<String>> = None;
            for here in &all {
                let named = here.name == name;
                // A list of the phone's still has its name when the account made it the second of two.
                let called = named || (kept && here.first_name.as_ref() == Some(&name));
                let number_here = here.external_id.as_deref().and_then(number);
                let numbered = its_number.is_some() && number_here == its_number;
                let made_then = p.created_at_ms.is_some() && here.created_at_ms == p.created_at_ms;
                let precise = made_then && p.created_at_ms.is_some_and(|at| at % 1000 != 0);
                let alone = kept && made_then && p.created_at_ms.is_some_and(|at| times[&at] == (1, 1));
                let dated = made_then && (numbered || (precise && (called || alone)));
                // A shared mix goes by its own id. When its owner stopped sharing it, one of the two may not know that yet.
                let plain = here.plain
                    && p.rules.is_none()
                    && match (&p.follow_id, &here.follow_id) {
                        (None, None) => true,
                        (Some(_), Some(_)) => false,
                        _ => numbered && made_then,
                    };
                let may_be = plain
                    && if kept {
                        made_then && here.copy_of.is_none() && (number_here.is_some() || (precise && called))
                    } else {
                        here.copy_of.is_none() || !id.starts_with("custom_")
                    };
                let by = if (p.follow_id.is_some() && here.follow_id == p.follow_id)
                    || (here.mirror_id.is_some() && here.mirror_id.as_deref() == id.strip_prefix("custom_sync_"))
                {
                    By::Account
                } else if here.external_id.as_deref().is_some_and(|has| one_id(has, id)) || (kept && numbered && made_then) {
                    By::Id
                } else if kept && here.copy_of.as_deref() == Some(id) {
                    By::Copy
                } else if may_be && called && dated {
                    By::Date
                } else if may_be && (called || dated) {
                    By::Songs
                } else if may_be && !kept && made_then && !taken.contains_key(&here.id) {
                    By::Time
                } else if plain && kept && named && here.from_another && here.copy_of.is_none() && !changes_by_itself(id) {
                    By::Same
                } else {
                    continue;
                };
                if by < from || by > to {
                    continue;
                }
                let mut pair = Pair { by, alike: 0.0, same: false, named, kept, theirs: p, here };
                if by <= By::Date {
                    // One with no song in common isn't it, which is seen fast: a phone has many of the one old time.
                    if by <= By::Time && its_keys.get_or_insert_with(|| keys(&p.items)).is_disjoint(held.keys(here.id)?) {
                        continue;
                    }
                    let songs = Songs::of(held.songs(here.id)?, here, p);
                    let Songs { both, either, .. } = songs;
                    let half = both > 0 && both * 2 >= either;
                    let (all_here, all_there) = (both > 0 && both == p.items.len(), both == here.size);
                    let account_s = here.mirror_id.is_some() && here.copy_of.is_none();
                    let is_it = if by == By::Same {
                        both == either
                    } else if kept {
                        match here.changed {
                            Some(false) => dated || half || all_there,
                            Some(true) => both == either && called,
                            None => (all_there && called) || (dated && here.updated_at_ms == p.updated_at_ms),
                        }
                    } else if its_number.is_none() && here.copy_of.is_some() {
                        both == either && both > 0
                    } else if by == By::Time {
                        half && (precise || ((all_here || all_there) && (its_number.is_none() || number_here.is_none())))
                    } else {
                        dated
                            || half
                            || either == 0
                            || (numbered && both > 0 && both * 2 >= p.items.len())
                            || (made_then && (both > 0 || all_there))
                            || (account_s && (all_here || (all_there && its_number.is_none())))
                    };
                    if !is_it {
                        continue;
                    }
                    (pair.alike, pair.same) = (songs.alike(), songs.same);
                }
                pairs.push(pair);
            }
        }
        // One told by its id is it whatever its songs are: they are looked at only when that fits two.
        if from == By::Copy {
            let (mut of_here, mut of_theirs) = (HashMap::new(), HashMap::new());
            for pair in &pairs {
                *of_here.entry(pair.here.id).or_insert(0) += 1;
                *of_theirs.entry(pair.theirs.external_id.as_str()).or_insert(0) += 1;
            }
            for pair in &mut pairs {
                if of_here[&pair.here.id] > 1 || of_theirs[pair.theirs.external_id.as_str()] > 1 {
                    let songs = Songs::of(held.songs(pair.here.id)?, pair.here, pair.theirs);
                    (pair.alike, pair.same) = (songs.alike(), songs.same);
                }
            }
        }
        // Stable: of equals, the file's first with the library's first.
        pairs.sort_by(|a, b| (b.by, b.alike, b.named).partial_cmp(&(a.by, a.alike, a.named)).expect("never NaN"));
        for pair in &pairs {
            if !found.here.contains_key(&pair.theirs.external_id)
                && let Entry::Vacant(free) = taken.entry(pair.here.id)
            {
                free.insert(pair.theirs);
                found.here.insert(pair.theirs.external_id.clone(), pair.here.id);
            }
        }
        // The phone can have one twice: its own, and a computer's copy of it that came back through the account. By its songs only
        // when the other brings none, so that the same file again finds the same.
        for pair in &pairs {
            // None of the file's is the one here when the only one that may be it is another.
            let Some(first) = taken.get(&pair.here.id) else { continue };
            let brings_none = |songs: &[MSong]| {
                let mut has = SongIndex::new();
                songs.iter().for_each(|song| has.add(song, ()));
                first.items.iter().all(|song| has.has(song))
            };
            let (twice, copy) = if pair.kept {
                let back = first.external_id.starts_with("custom_sync_");
                (back && (pair.by > By::Same || brings_none(held.songs(pair.here.id)?)), &first.external_id)
            } else {
                let same = pair.named && pair.same && brings_none(held.songs(pair.here.id)?);
                (same || pair.by == By::Account, &pair.theirs.external_id)
            };
            if twice && !found.here.contains_key(&pair.theirs.external_id) {
                found.here.insert(pair.theirs.external_id.clone(), pair.here.id);
                found.copies.insert(copy.clone());
            }
        }
    }
    Ok(found)
}
