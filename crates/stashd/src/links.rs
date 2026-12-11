//! Pasted links: a Spotify or YouTube Music link, read into what it is and its songs, then brought into the library
//! and (when asked) put on the downloads list.
//!
//! - `POST /api/links/read {text}`: what the link in `text` is: `{kind, name, byline, cover, service, songs, partial}`.
//!   Nothing is changed.
//! - `POST /api/links/add {text, download}`: reads it again and brings it in. A playlist or an album becomes a
//!   playlist of the listener's own (a YouTube Music playlist is followed, as from its page, so pasting it again
//!   brings it up to date); a song is added on its own. With `download`, its songs go on the downloads list. The answer carries the
//!   library's lists, like any change to them, with `playlist`, `songs` and `queued`.
//!
//! A Tidal link is not read into songs: it opens Tidal's album page (`kind: "open"`, with the album's id in Stash's
//! Tidal, and the song the link named). A link to a Tidal playlist, artist, mix or video is
//! answered in words, as is Tidal not being added or Stash being offline.
//!
//! A link names nothing private, but reading one asks Spotify or YouTube Music for it: only when the listener
//! pastes one, and never while Stash is offline.

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use anyhow::Result;
use serde_json::{Value, json};
use stash_core::import::Song;
use stash_core::links::{self, MusicLink};
use tiny_http::{Method, Request};

use crate::serve::{Reply, State, body_json, now_ms, offline, refuse, reply_json};

/// The source of a Spotify song's id among a song's refs, as Android's and the web's libraries write it.
const SPOTIFY: &str = "spotify";
/// The prefix of a YouTube Music list in `playlists.source_list` (the same as a followed list's).
const YOUTUBE_LIST: &str = "youtube:VL";

/// A link, read.
struct Read {
    /// `playlist`, `album` or `song`.
    kind: &'static str,
    name: String,
    byline: Option<String>,
    cover: Option<String>,
    /// "Spotify" or "YouTube Music".
    service: &'static str,
    songs: Vec<Song>,
    /// Only the first songs could be read (a Spotify playlist longer than its public page lists).
    partial: bool,
    /// A YouTube Music playlist: the list the playlist it becomes follows ("youtube:VL…").
    follows: Option<String>,
}

/// Why a link could not be read: the status and the words for the window.
type Trouble = (u16, String);

fn trouble(status: u16, words: &str) -> Trouble {
    (status, words.to_string())
}

fn read(state: &State, text: &str) -> std::result::Result<Read, Trouble> {
    let Some(link) = links::find(text) else {
        return Err(trouble(
            400,
            if links::looks_like_link(text) {
                "Stash reads Spotify and YouTube Music links (a playlist, an album or a song) and Tidal album and song links"
            } else {
                "that is not a link"
            },
        ));
    };
    if offline(state) {
        return Err(trouble(409, "Stash is offline: links are not read"));
    }
    read_link(state, link)
}

fn read_link(state: &State, link: MusicLink) -> std::result::Result<Read, Trouble> {
    let now = now_ms();
    match link {
        MusicLink::SpotifyShort(url) => match links::resolve_short(&url) {
            Some(target) => read_link(state, target),
            None => Err(trouble(404, "that short link does not lead to a playlist, an album or a song")),
        },
        MusicLink::SpotifyPlaylist(id) => spotify(state, "playlist", &id, now),
        MusicLink::SpotifyAlbum(id) => spotify(state, "album", &id, now),
        MusicLink::SpotifyTrack(id) => spotify(state, "track", &id, now),
        MusicLink::YouTubePlaylist(id) => {
            let youtube = youtube(state)?;
            let page = youtube.playlist(&format!("VL{id}")).map_err(|e| trouble(502, &e.in_words()))?;
            let songs = tube_songs(&page.songs, None, now);
            none_is_trouble(Read {
                kind: "playlist",
                name: named(&page.title, "YouTube Music playlist"),
                byline: Some(page.author).filter(|a| !a.trim().is_empty()),
                cover: page.art,
                service: "YouTube Music",
                songs,
                partial: false,
                follows: Some(format!("{YOUTUBE_LIST}{id}")),
            })
        }
        MusicLink::YouTubeAlbum(id) => {
            let youtube = youtube(state)?;
            let page = youtube.album(&id).map_err(|e| trouble(502, &e.in_words()))?;
            let songs = tube_songs(&page.songs, Some(&page.title), now);
            none_is_trouble(Read {
                kind: "album",
                name: named(&page.title, "Album"),
                byline: Some(page.artist).filter(|a| !a.trim().is_empty()),
                cover: page.art,
                service: "YouTube Music",
                songs,
                partial: false,
                follows: None,
            })
        }
        // A Tidal link opens an album page instead of being read into songs (see `route`).
        MusicLink::TidalAlbum { .. } | MusicLink::TidalTrack(_) | MusicLink::TidalOther(_) => {
            Err(trouble(400, "a Tidal link opens an album page"))
        }
        MusicLink::YouTubeSong { video, .. } => {
            let youtube = youtube(state)?;
            // YouTube Music has no "song by its id": the video's own title and channel are searched for, and the
            // song with that id is taken; when the link is the video and not the song (a music video), the first
            // song found under that name is the one meant.
            let Some((title, author)) = links::youtube_named(&video) else {
                return Err(trouble(404, "YouTube does not know that video"));
            };
            let plain = plain_title(&title, &author);
            let found = youtube.songs(&format!("{author} {plain}")).map_err(|e| trouble(502, &e.in_words()))?;
            let same = |t: &str| stash_core::identity::fold(t) == stash_core::identity::fold(&plain);
            let at = found
                .iter()
                .position(|s| s.id == video)
                .or_else(|| found.iter().position(|s| same(&s.title)))
                .unwrap_or(0);
            let Some(song) = found.into_iter().nth(at) else {
                return Err(trouble(404, "YouTube Music does not know that as a song"));
            };
            let cover = song.art.clone();
            none_is_trouble(Read {
                kind: "song",
                name: song.title.clone(),
                byline: Some(song.artist.clone()).filter(|a| !a.is_empty()),
                cover,
                service: "YouTube Music",
                songs: tube_songs(std::slice::from_ref(&song), None, now),
                partial: false,
                follows: None,
            })
        }
    }
}

/// A Tidal id as the add-on writes it.
fn tidal_ref(digits: &str) -> String {
    format!("td:{digits}")
}

/// What a Tidal link opens: `{kind: "open", source, album, track}` (`track`: the song the link named, which the album's
/// page marks), or the words for why it does not.
fn open_tidal(state: &State, link: MusicLink) -> std::result::Result<Value, Trouble> {
    if let MusicLink::TidalOther(what) = link {
        return Err(trouble(
            400,
            &format!("Tidal {what} links are not supported yet: open an album or a song link."),
        ));
    }
    // Stash's Tidal has to be there (added, on, and Stash online) before anything is opened.
    let loaded = crate::tidal::asked(state)?;
    let (album, track) = match link {
        MusicLink::TidalAlbum { id, track } => (tidal_ref(&id), track.map(|t| tidal_ref(&t))),
        MusicLink::TidalTrack(id) => {
            let Some(source) = loaded.usable() else {
                return Err(trouble(503, crate::tidal::NOT_AT_HAND));
            };
            let song = source
                .track_page(&tidal_ref(&id))
                .map_err(|e| crate::tidal::page_trouble(&e, "song"))?;
            let album = song
                .album_id
                .filter(|a| stash_core::links::tidal_ref(a))
                .ok_or_else(|| trouble(404, "Tidal gives no album for that song."))?;
            (album, Some(tidal_ref(&id)))
        }
        _ => return Err(trouble(400, "that is not a Tidal link")),
    };
    Ok(json!({ "kind": "open", "source": crate::tidal::ID, "album": album, "track": track }))
}

fn youtube(state: &State) -> std::result::Result<std::sync::Arc<stash_core::youtube::YouTube>, Trouble> {
    state.youtube_on().ok_or_else(|| trouble(404, "YouTube Music is switched off: switch it on in Settings to read its links"))
}

/// A video's title as a song's: without what brackets add ("(Official Video)", "[4K Remaster]") and without the
/// artist in front ("Rick Astley - Never Gonna Give You Up" is "Never Gonna Give You Up").
fn plain_title(title: &str, author: &str) -> String {
    let mut out = String::new();
    let mut depth = 0u32;
    for c in title.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let lead = author.trim().to_lowercase();
    let rest = if !lead.is_empty() && out.to_lowercase().starts_with(&lead) && out.is_char_boundary(lead.len()) {
        out[lead.len()..].trim_start_matches([' ', '-', '–', '—', ':']).to_string()
    } else {
        out.clone()
    };
    if rest.is_empty() { out } else { rest }
}

#[cfg(test)]
mod tests {
    use super::plain_title;

    #[test]
    fn a_video_title_becomes_the_song_title() {
        assert_eq!(
            plain_title("Rick Astley - Never Gonna Give You Up (Official Video) [4K Remaster]", "Rick Astley"),
            "Never Gonna Give You Up"
        );
        assert_eq!(plain_title("Fade Into You", "Mazzy Star"), "Fade Into You");
        assert_eq!(plain_title("Slowdive", "Slowdive"), "Slowdive");
    }
}

fn named(title: &str, otherwise: &str) -> String {
    let t = title.trim();
    if t.is_empty() { otherwise.to_string() } else { t.to_string() }
}

fn none_is_trouble(read: Read) -> std::result::Result<Read, Trouble> {
    if read.songs.is_empty() {
        return Err(trouble(404, "that link has no songs Stash can read"));
    }
    Ok(read)
}

fn tube_songs(songs: &[stash_core::youtube::parse::Song], album: Option<&str>, now: i64) -> Vec<Song> {
    songs
        .iter()
        .filter(|s| !s.artist.is_empty() && !s.title.is_empty())
        .map(|s| Song {
            title: s.title.clone(),
            artist: s.artist.clone(),
            album: s.album.clone().or_else(|| album.map(str::to_string)),
            duration_ms: s.duration_ms,
            refs: vec![(stash_core::youtube::ID.to_string(), s.id.clone())],
            art_url: s.art.clone(),
            added_at_ms: Some(now),
            ..Song::default()
        })
        .collect()
}

fn spotify(_state: &State, kind: &'static str, id: &str, now: i64) -> std::result::Result<Read, Trouble> {
    let e = links::spotify_embed(kind, id).map_err(|why| trouble(502, &format!("Spotify's page for that link: {why}")))?;
    let album = (kind == "album").then(|| e.name.clone());
    // An album's and a song's rows carry no picture of their own: the page's cover is theirs.
    let cover_for_songs = (kind != "playlist").then(|| e.cover.clone()).flatten();
    let songs: Vec<Song> = e
        .tracks
        .iter()
        .map(|t| Song {
            title: t.title.clone(),
            artist: t.artist.clone(),
            album: album.clone(),
            duration_ms: t.duration_ms,
            refs: t.id.iter().map(|id| (SPOTIFY.to_string(), id.clone())).collect(),
            art_url: cover_for_songs.clone(),
            added_at_ms: Some(now),
            ..Song::default()
        })
        .collect();
    let partial = kind == "playlist" && songs.len() >= links::EMBED_CAP;
    none_is_trouble(Read {
        kind: if kind == "track" { "song" } else { kind },
        byline: if kind == "track" { songs.first().map(|s| s.artist.clone()) } else { e.subtitle.clone() },
        name: e.name,
        cover: e.cover,
        service: "Spotify",
        songs,
        partial,
        follows: None,
    })
}

/// How many covers are asked for at once, and how long the whole of it may take: a song whose cover did not come in
/// that time is added without one.
const ART_AT_ONCE: usize = 8;
const ART_WITHIN: Duration = Duration::from_secs(20);

/// Gives each Spotify song that has no cover its own (a playlist's page lists songs without them): asked of Spotify
/// a few at a time, so a hundred songs take a couple of seconds.
fn fill_spotify_art(songs: &mut [Song]) {
    let wanted: Vec<(usize, String)> = songs
        .iter()
        .enumerate()
        .filter(|(_, s)| s.art_url.is_none())
        .filter_map(|(i, s)| s.refs.iter().find(|(source, _)| source == SPOTIFY).map(|(_, id)| (i, id.clone())))
        .collect();
    if wanted.is_empty() {
        return;
    }
    let until = Instant::now() + ART_WITHIN;
    let next = AtomicUsize::new(0);
    let found: Mutex<Vec<(usize, String)>> = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..ART_AT_ONCE.min(wanted.len()) {
            scope.spawn(|| {
                loop {
                    let n = next.fetch_add(1, Ordering::Relaxed);
                    let Some((i, id)) = wanted.get(n) else { break };
                    if Instant::now() >= until {
                        break;
                    }
                    if let Some(art) = links::spotify_track_art(id) {
                        found.lock().unwrap().push((*i, art));
                    }
                }
            });
        }
    });
    for (i, art) in found.into_inner().unwrap() {
        songs[i].art_url = Some(art);
    }
}

/// Songs brought in from Spotify links before their covers were asked for (or whose cover did not come in time)
/// get them here: a little after the core starts and then every few minutes, a batch at a time, while Stash is
/// online. A song Spotify gives no cover for is asked again only on a later start.
pub(crate) fn run_art_fill(state: &State, stop: &std::sync::atomic::AtomicBool) {
    const BATCH: usize = 200;
    let wait = |for_: Duration| {
        let until = Instant::now() + for_;
        while Instant::now() < until {
            if stop.load(Ordering::Relaxed) {
                return false;
            }
            std::thread::sleep(Duration::from_secs(1));
        }
        true
    };
    let mut none_for: std::collections::HashSet<i64> = std::collections::HashSet::new();
    let mut rest = Duration::from_secs(20);
    while wait(rest) {
        rest = Duration::from_secs(5 * 60);
        if offline(state) {
            continue;
        }
        let Ok(wanted) = state.library.lock().unwrap().songs_without_art(SPOTIFY, BATCH + none_for.len()) else {
            continue;
        };
        let wanted: Vec<(i64, String)> = wanted.into_iter().filter(|(id, _)| !none_for.contains(id)).take(BATCH).collect();
        if wanted.is_empty() {
            continue;
        }
        let next = AtomicUsize::new(0);
        let found: Mutex<Vec<(i64, Option<String>)>> = Mutex::new(Vec::new());
        std::thread::scope(|scope| {
            for _ in 0..ART_AT_ONCE.min(wanted.len()) {
                scope.spawn(|| {
                    loop {
                        let n = next.fetch_add(1, Ordering::Relaxed);
                        let Some((id, theirs)) = wanted.get(n) else { break };
                        if stop.load(Ordering::Relaxed) {
                            break;
                        }
                        found.lock().unwrap().push((*id, links::spotify_track_art(theirs)));
                    }
                });
            }
        });
        let found = found.into_inner().unwrap();
        let mut filled = 0;
        {
            let mut library = state.library.lock().unwrap();
            for (id, art) in &found {
                match art {
                    Some(url) => filled += usize::from(library.set_art_if_none(*id, url).unwrap_or(false)),
                    None => {
                        none_for.insert(*id);
                    }
                }
            }
        }
        if filled > 0 {
            state.edited();
            // More may be waiting: the next batch comes soon.
            rest = Duration::from_secs(5);
        }
    }
}

fn told(read: &Read) -> Value {
    json!({
        "kind": read.kind,
        "name": read.name,
        "byline": read.byline,
        "cover": read.cover,
        "service": read.service,
        "partial": read.partial,
        "songs": read.songs.iter().map(|s| json!({
            "title": s.title,
            "artist": s.artist,
            "album": s.album,
            "duration_ms": s.duration_ms,
            "art": s.art_url,
        })).collect::<Vec<_>>(),
    })
}

pub(crate) fn route(state: &State, request: &mut Request, path: &str) -> Result<Option<Reply>> {
    if !path.starts_with("/api/links/") || *request.method() != Method::Post {
        return Ok(None);
    }
    let body = body_json(request)?;
    let text = body.get("text").and_then(Value::as_str).unwrap_or_default().trim().to_string();
    // A Tidal link opens an album page; there is nothing to add from it.
    if let Some(link) = links::find(&text).filter(MusicLink::is_tidal) {
        if path != "/api/links/read" {
            return Ok(Some(refuse(400, "A Tidal link opens its album: add it to your library from there.")));
        }
        return Ok(Some(match open_tidal(state, link) {
            Ok(opened) => reply_json(200, opened),
            Err((status, words)) => refuse(status, &words),
        }));
    }
    let read = match read(state, &text) {
        Ok(read) => read,
        Err((status, words)) => return Ok(Some(refuse(status, &words))),
    };
    match path {
        "/api/links/read" => Ok(Some(reply_json(200, told(&read)))),
        "/api/links/add" => {
            let download = body.get("download").and_then(Value::as_bool) == Some(true);
            let now = now_ms();
            let mut read = read;
            fill_spotify_art(&mut read.songs);
            let mut library = state.library.lock().unwrap();
            let rows = library.adopt_songs(&read.songs)?;
            let playlist = match (&read.follows, read.kind) {
                (Some(list), _) => Some(library.follow_list(list, &read.name, &rows, now)?.0),
                (None, "song") => None,
                // A Spotify playlist, or an album: a playlist of the listener's own, as it is now.
                (None, _) => {
                    let id = library.create_playlist(&read.name, now)?;
                    library.add_to_playlist(id, &rows, now)?;
                    Some(id)
                }
            };
            let queued = if download { library.ask_downloads(&rows, now)? } else { 0 };
            let mut answer = json!({
                "playlist": playlist,
                "kind": read.kind,
                "name": read.name,
                "songs": rows.len(),
                "queued": queued,
                "playlists": library.playlists()?,
                "folders": library.playlist_folders()?,
                "counts": library.counts()?,
            });
            drop(library);
            if download {
                state.saving.ring();
            }
            state.edited();
            answer["edits"] = json!(state.edits.load(Ordering::Relaxed));
            Ok(Some(reply_json(200, answer)))
        }
        _ => Ok(None),
    }
}
