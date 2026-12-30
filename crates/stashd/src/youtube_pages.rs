//! YouTube Music's own pages, for the window: everything a search finds beside the songs (albums, artists,
//! playlists, and what it puts first), the pages of an album, an artist and a playlist, the home page, and the
//! library of a listener who signed in (see `youtube_account`).
//!
//! `GET /api/youtube/search?q=`, `/api/youtube/albums?q=` (what its "Albums" filter finds, the first ten),
//! `/api/youtube/album?id=`, `/api/youtube/artist?id=`, `/api/youtube/playlist?id=`,
//! `/api/youtube/home`, `/api/youtube/moods` (the tiles of its moods and genres), `/api/youtube/mood?params=` (the page
//! a tile opens), `/api/youtube/library?kind=playlists|albums|artists`, and
//! `/api/youtube/discography?id=&kind=albums|singles` (all of an artist's albums, or singles and EPs).
//! Each asks YouTube once (a long playlist: once for every hundred songs; a discography: the artist's page, then the
//! list). Not found when this core has no YouTube Music or the listener switched it off; refused while Stash is
//! offline.

use anyhow::Result;
use serde_json::{Value, json};
use stash_core::addons::{AddonError, Code};
use stash_core::youtube::Saved;
use stash_core::youtube::home::{Card, Shelf, Tile};
use stash_core::youtube::pages::{AlbumCard, ArtistCard, PlaylistCard, Top};
use stash_core::youtube::parse::Song;
use tiny_http::{Method, Request};

use crate::serve::{Reply, State, offline, refuse, reply_json};

fn song(song: &Song) -> Value {
    json!({
        "id": song.id,
        "title": song.title,
        "artist": song.artist,
        "album": song.album,
        "duration_ms": song.duration_ms,
        "art": song.art,
        "explicit": song.explicit,
        "artist_id": song.artist_id,
        "album_id": song.album_id,
    })
}

fn album(album: &AlbumCard) -> Value {
    json!({
        "id": album.id,
        "title": album.title,
        "artist": album.artist,
        "artist_id": album.artist_id,
        "year": album.year,
        "single": album.single,
        "art": album.art,
    })
}

fn artist(artist: &ArtistCard) -> Value {
    json!({ "id": artist.id, "name": artist.name, "art": artist.art, "audience": artist.audience })
}

fn playlist(playlist: &PlaylistCard) -> Value {
    json!({ "id": playlist.id, "title": playlist.title, "author": playlist.author, "art": playlist.art })
}

/// A card of the home page or the library: what it is, and it.
fn card(card: &Card) -> Value {
    match card {
        Card::Song(s) => json!({ "kind": "song", "song": song(s) }),
        Card::Album(a) => json!({ "kind": "album", "album": album(a) }),
        Card::Artist(a) => json!({ "kind": "artist", "artist": artist(a) }),
        Card::Playlist(p) => json!({ "kind": "playlist", "playlist": playlist(p) }),
    }
}

fn cards(list: &[Card]) -> Vec<Value> {
    list.iter()
        .filter(|c| !matches!(c, Card::Song(s) if s.artist.is_empty()))
        .map(card)
        .collect()
}

fn shelves(list: &[Shelf]) -> Vec<Value> {
    list.iter()
        .map(|shelf| {
            json!({
                "title": shelf.title,
                "over": shelf.over,
                "cards": cards(&shelf.cards),
            })
        })
        .collect()
}

/// A tile of the moods and genres; its colour as the window writes colours.
fn tile(tile: &Tile) -> Value {
    json!({
        "title": tile.title,
        "params": tile.params,
        "color": tile.color.map(|rgb| format!("#{rgb:06x}")),
    })
}

fn songs(list: &[Song]) -> Vec<Value> {
    list.iter()
        .filter(|s| !s.artist.is_empty())
        .map(song)
        .collect()
}

/// Why YouTube gave no answer, as the window is told.
fn failed(e: &AddonError) -> Reply {
    let status = match e.code {
        Code::NotFound => 404,
        Code::Unauthorized => 401,
        Code::RateLimited => 429,
        _ => 502,
    };
    refuse(status, &e.in_words())
}

pub(crate) fn route(
    state: &State,
    request: &mut Request,
    path: &str,
    param: &dyn Fn(&str) -> Option<String>,
) -> Result<Option<Reply>> {
    if !path.starts_with("/api/youtube/") || *request.method() != Method::Get {
        return Ok(None);
    }
    let Some(youtube) = state.youtube_on() else {
        return Ok(Some(refuse(404, "YouTube Music is switched off")));
    };
    if offline(state) {
        return Ok(Some(refuse(
            409,
            "Stash is offline: YouTube Music is not asked",
        )));
    }
    let id = param("id").unwrap_or_default();
    let answer = match path {
        "/api/youtube/search" => youtube.found(&param("q").unwrap_or_default()).map(|found| {
            let top = found.top.as_ref().map(|top| match top {
                Top::Artist(card) => json!({ "kind": "artist", "artist": artist(card) }),
                Top::Album(card) => json!({ "kind": "album", "album": album(card) }),
                Top::Song(card) => json!({ "kind": "song", "song": song(card) }),
            });
            json!({
                "top": top,
                "albums": found.albums.iter().map(album).collect::<Vec<_>>(),
                "artists": found.artists.iter().map(artist).collect::<Vec<_>>(),
                "playlists": found.playlists.iter().map(playlist).collect::<Vec<_>>(),
            })
        }),
        "/api/youtube/albums" => youtube
            .albums(&param("q").unwrap_or_default())
            .map(|albums| json!({ "albums": albums.iter().map(album).collect::<Vec<_>>() })),
        "/api/youtube/album" => youtube.album(&id).map(|page| {
            json!({
                "id": id,
                "title": page.title,
                "artist": page.artist,
                "artist_id": page.artist_id,
                "year": page.year,
                "single": page.single,
                "art": page.art,
                "songs": songs(&page.songs),
            })
        }),
        "/api/youtube/artist" => youtube.artist(&id).map(|page| {
            json!({
                "id": id,
                "name": page.name,
                "art": page.art,
                // The header's wide picture, their monthly audience and their biography, when the page has them.
                "banner": page.banner,
                "audience": page.audience,
                "bio": page.bio.as_ref().map(|bio| json!({ "text": bio.text, "credit": bio.credit, "credit_url": bio.credit_url })),
                "songs": songs(&page.songs),
                "albums": page.albums.iter().map(album).collect::<Vec<_>>(),
                "singles": page.singles.iter().map(album).collect::<Vec<_>>(),
                "related": page.related.iter().map(artist).collect::<Vec<_>>(),
                // Whether their albums, their singles, are more than the page shows (see /api/youtube/discography),
                // and the playlist of all their songs.
                "albums_more": page.albums_more.is_some(),
                "singles_more": page.singles_more.is_some(),
                "songs_all": page.songs_all,
            })
        }),
        "/api/youtube/discography" => {
            let singles = match param("kind").as_deref() {
                Some("albums") => false,
                Some("singles") => true,
                _ => return Ok(Some(refuse(400, "kind is albums or singles"))),
            };
            youtube.discography(&id, singles).map(|list| {
                json!({
                    "id": id,
                    "name": list.artist,
                    "albums": list.albums.iter().map(album).collect::<Vec<_>>(),
                    // False when YouTube Music gave only part of the list (what the artist's page shows, or the
                    // first thousand).
                    "whole": list.whole,
                })
            })
        }
        "/api/youtube/playlist" => youtube.playlist(&id).map(|page| {
            json!({
                "id": id,
                "title": page.title,
                "author": page.author,
                "art": page.art,
                "songs": songs(&page.songs),
                // More than was read: the list is longer than Stash reads through.
                "more": page.more.is_some(),
            })
        }),
        "/api/youtube/home" => youtube
            .home()
            .map(|list| json!({ "shelves": shelves(&list) })),
        "/api/youtube/moods" => youtube.moods().map(|found| {
            json!({
                "moods": found.moods.iter().map(tile).collect::<Vec<_>>(),
                "genres": found.genres.iter().map(tile).collect::<Vec<_>>(),
            })
        }),
        "/api/youtube/mood" => youtube
            .mood(&param("params").unwrap_or_default())
            .map(|(title, list)| json!({ "title": title, "shelves": shelves(&list) })),
        "/api/youtube/library" => {
            let which = match param("kind").as_deref() {
                Some("playlists") => Saved::Playlists,
                Some("albums") => Saved::Albums,
                Some("artists") => Saved::Artists,
                _ => return Ok(Some(refuse(400, "kind is playlists, albums or artists"))),
            };
            youtube
                .library(which)
                .map(|found| json!({ "cards": cards(&found) }))
        }
        _ => return Ok(None),
    };
    Ok(Some(match answer {
        Ok(value) => reply_json(200, value),
        Err(e) => failed(&e),
    }))
}
