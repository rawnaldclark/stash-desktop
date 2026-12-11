//! An add-on's album and track pages (`GET /album/{id}`, `GET /track/{id}`), as Stash's Tidal serves them: a whole album
//! with its numbered songs (up to 200; `complete` says when there are more), and one song with the album it is on.
//!
//! What an add-on sends is read leniently and cut to size: a song without a usable id is left out, a missing ISRC or
//! cover is no trouble, and the numbers are put right (disc and song numbers start at 1, a disc count is at least 1).

use serde::Deserialize;
use serde_json::Value;
use url::Url;

use super::{Addon, AddonError, Artwork, Code, Dialect, Result, Track, get_json, reach};

/// The most songs of one album read.
pub const ALBUM_TRACKS_CAP: usize = 200;
const TEXT_CAP: usize = 300;

/// A song of an album page: the add-on's track, and where it sits.
#[derive(Debug, Clone, PartialEq)]
pub struct AlbumTrack {
    pub track: Track,
    /// The album it is on, when the add-on says.
    pub album_id: Option<String>,
    /// Its number on its disc (from 1).
    pub number: Option<u32>,
    /// Its disc (from 1).
    pub volume: Option<u32>,
}

/// An album as an add-on gives it, checked.
#[derive(Debug, Clone, PartialEq)]
pub struct AlbumPage {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub year: Option<u32>,
    pub release_date: Option<String>,
    /// Its cover (https, kept to the add-on's reach).
    pub art: Option<String>,
    pub explicit: bool,
    /// How many songs the album has, as the add-on counts them.
    pub track_count: Option<u32>,
    /// How many discs: 1 or more.
    pub volume_count: u32,
    /// Every song of the album is in `tracks` (else only the first ones are).
    pub complete: bool,
    pub tracks: Vec<AlbumTrack>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawTrack {
    #[serde(flatten)]
    track: Track,
    #[serde(default)]
    album_id: Option<String>,
    #[serde(default)]
    track_number: Option<i64>,
    #[serde(default)]
    volume_number: Option<i64>,
}

fn text(v: &Value, key: &str) -> Option<String> {
    let s = v
        .get(key)?
        .as_str()?
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    (!s.is_empty()).then(|| s.chars().take(TEXT_CAP).collect())
}

fn count(v: &Value, key: &str) -> Option<u32> {
    v.get(key)?.as_u64().and_then(|n| u32::try_from(n).ok())
}

/// A number from 1, or nothing (0 and negatives are no number).
fn from_one(n: Option<i64>) -> Option<u32> {
    n.filter(|n| *n >= 1).and_then(|n| u32::try_from(n).ok())
}

/// The first cover address of what an add-on calls its `artwork`: a list of `{url}`, one `{url}`, or the address.
fn first_art(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Object(o) => o.get("url").and_then(Value::as_str).map(str::to_string),
        Value::Array(items) => items.iter().find_map(first_art),
        _ => None,
    }
}

impl AlbumTrack {
    fn read(v: &Value) -> Option<Self> {
        let raw: RawTrack = serde_json::from_value(v.clone()).ok()?;
        if raw.track.id.is_empty() || raw.track.id.len() > 512 {
            return None;
        }
        Some(Self {
            track: raw.track,
            album_id: raw.album_id.filter(|a| !a.is_empty() && a.len() <= 512),
            number: from_one(raw.track_number),
            volume: from_one(raw.volume_number),
        })
    }
}

/// The album in `body` (an add-on's answer), as a page. `art_ok` says whether a cover address may be kept.
pub fn album_from(body: &Value, art_ok: &dyn Fn(&str) -> bool) -> Result<AlbumPage> {
    let id = text(body, "id").ok_or_else(|| AddonError::invalid("the album has no id"))?;
    let art_of = |v: Option<&Value>| {
        v.and_then(first_art)
            .filter(|u| u.len() <= 2_048 && art_ok(u))
    };
    let art = art_of(body.get("artwork"));
    let mut tracks: Vec<AlbumTrack> = body
        .get("tracks")
        .and_then(Value::as_array)
        .map(|list| list.iter().filter_map(AlbumTrack::read).collect())
        .unwrap_or_default();
    let received = tracks.len();
    tracks.truncate(ALBUM_TRACKS_CAP);
    for t in &mut tracks {
        t.track.artwork.retain(|a| art_ok(&a.url));
        // A song without a cover of its own has the album's.
        if t.track.art().is_none()
            && let Some(url) = &art
        {
            t.track.artwork = vec![Artwork { url: url.clone() }];
        }
    }
    // In the album's order: by disc, then number; songs without numbers keep the add-on's order after the numbered.
    let numbered = tracks.iter().any(|t| t.number.is_some());
    if numbered {
        tracks.sort_by_key(|t| (t.volume.unwrap_or(1), t.number.unwrap_or(u32::MAX)));
    }
    let discs = tracks.iter().filter_map(|t| t.volume).max().unwrap_or(1);
    let track_count = count(body, "trackCount");
    // Whole only when the add-on says so AND nothing was cut here AND the count (when given) is met: a missing flag,
    // more than the cap, or a count above what is shown all mean only the first songs are here.
    let complete = body.get("complete").and_then(Value::as_bool) == Some(true)
        && received <= ALBUM_TRACKS_CAP
        && track_count.is_none_or(|n| n as usize <= tracks.len());
    Ok(AlbumPage {
        id,
        title: text(body, "title").unwrap_or_else(|| "Album".to_string()),
        artist: text(body, "artist").unwrap_or_default(),
        year: count(body, "year").filter(|y| (1000..=9999).contains(y)),
        release_date: text(body, "releaseDate"),
        art,
        explicit: body
            .get("explicit")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        track_count,
        volume_count: count(body, "volumeCount").unwrap_or(1).max(discs).max(1),
        complete,
        tracks,
    })
}

/// An id fit to be asked for: Tidal's own (`td:` and 1 to 10 digits, no leading zero). Nothing else is put in an address.
fn askable(id: &str) -> Result<()> {
    if !crate::links::tidal_ref(id) {
        return Err(AddonError::host(Code::BadRequest, "that is not an id"));
    }
    Ok(())
}

impl Addon {
    fn page_url(&self, what: &str, id: &str) -> Result<Url> {
        askable(id)?;
        if self.built_in.is_some() || self.manifest.dialect != Dialect::V1 {
            return Err(AddonError::host(
                Code::NotFound,
                format!("{} has no {what} pages", self.manifest.name),
            ));
        }
        let mut url = Url::parse(&format!("{}/{what}/", self.base))
            .map_err(|e| AddonError::invalid(e.to_string()))?;
        url.path_segments_mut()
            .map_err(|_| AddonError::invalid("the add-on's address has no path"))?
            .pop_if_empty()
            .push(id);
        Ok(url)
    }

    /// An album of the add-on's by its id (`td:58990523`), with its songs. The add-on is asked whether or not its
    /// manifest lists `album`: one that does not have it answers not found.
    pub fn album(&self, id: &str) -> Result<AlbumPage> {
        let url = self.page_url("album", id)?;
        let body: Value = get_json(&self.agent, url.as_str()).map_err(|e| self.hinted(e))?;
        let near = self.reach;
        let art_ok = |u: &str| {
            Url::parse(u)
                .is_ok_and(|u| u.scheme() == "https" && reach::as_written(&u, near).is_ok())
        };
        album_from(&body, &art_ok)
    }

    /// One song of the add-on's by its id, with the album it is on (`album_id`).
    pub fn track_page(&self, id: &str) -> Result<AlbumTrack> {
        let url = self.page_url("track", id)?;
        let body: Value = get_json(&self.agent, url.as_str()).map_err(|e| self.hinted(e))?;
        body.get("item")
            .and_then(AlbumTrack::read)
            .ok_or_else(|| AddonError::invalid("the answer has no song"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn any(_: &str) -> bool {
        true
    }

    fn track(n: u32, vol: u32) -> Value {
        json!({ "id": format!("td:{n}{vol}"), "title": format!("Song {n}"), "artist": "A", "album": "Alb",
                "durationMs": 1000, "isrc": "GBAAA0000001", "maxTier": "lossless",
                "albumId": "td:9", "trackNumber": n, "volumeNumber": vol,
                "artwork": [{ "url": "https://img.example/t.jpg" }] })
    }

    #[test]
    fn a_two_disc_album_is_in_disc_order_with_its_discs_counted() {
        let body = json!({ "id": "td:9", "title": "Double", "artist": "A", "year": 2001, "releaseDate": "2001-05-04",
            "artwork": "https://img.example/a.jpg", "explicit": true, "trackCount": 4, "volumeCount": 2, "complete": true,
            "tracks": [track(2, 2), track(1, 2), track(2, 1), track(1, 1)] });
        let page = album_from(&body, &any).unwrap();
        assert_eq!(
            (page.volume_count, page.complete, page.year),
            (2, true, Some(2001))
        );
        assert!(page.explicit);
        assert_eq!(page.art.as_deref(), Some("https://img.example/a.jpg"));
        let order: Vec<(u32, u32)> = page
            .tracks
            .iter()
            .map(|t| (t.volume.unwrap(), t.number.unwrap()))
            .collect();
        assert_eq!(order, vec![(1, 1), (1, 2), (2, 1), (2, 2)]);
        assert_eq!(page.tracks[0].track.isrc.as_deref(), Some("GBAAA0000001"));
        assert_eq!(page.tracks[0].album_id.as_deref(), Some("td:9"));
    }

    #[test]
    fn an_album_cut_at_the_cap_says_it_is_not_complete() {
        let body = json!({ "id": "td:9", "title": "Box", "artist": "A", "trackCount": 250, "volumeCount": 1,
            "complete": false, "tracks": [track(1, 1), track(2, 1)] });
        let page = album_from(&body, &any).unwrap();
        assert!(!page.complete);
        assert_eq!(page.track_count, Some(250));
        // Without the flag it is partial too, even when the count is met; and a flag that says whole does not outvote the count.
        let mut body = body;
        body.as_object_mut().unwrap().remove("complete");
        body["trackCount"] = json!(2);
        assert!(!album_from(&body, &any).unwrap().complete);
        body["complete"] = json!(true);
        assert!(album_from(&body, &any).unwrap().complete);
        body["trackCount"] = json!(9);
        assert!(!album_from(&body, &any).unwrap().complete);
    }

    #[test]
    fn more_than_the_cap_is_cut_and_not_complete() {
        let tracks: Vec<Value> = (0..ALBUM_TRACKS_CAP + 5)
            .map(|n| json!({ "id": format!("td:{}", n + 1), "title": "S", "artist": "A" }))
            .collect();
        let body = json!({ "id": "td:9", "title": "Long", "artist": "A", "complete": true, "tracks": tracks });
        let page = album_from(&body, &any).unwrap();
        assert_eq!((page.tracks.len(), page.complete), (ALBUM_TRACKS_CAP, false));
    }

    #[test]
    fn a_song_without_an_isrc_or_a_cover_is_kept_and_takes_the_albums_cover() {
        let body = json!({ "id": "td:9", "title": "Bare", "artist": "A", "artwork": [{ "url": "https://img.example/a.jpg" }],
            "tracks": [ { "id": "td:1", "title": "One", "artist": "A" }, { "title": "no id", "artist": "A" }, "junk" ] });
        let page = album_from(&body, &any).unwrap();
        assert_eq!(page.tracks.len(), 1);
        assert_eq!(page.tracks[0].track.isrc, None);
        assert_eq!(
            page.tracks[0].track.art(),
            Some("https://img.example/a.jpg")
        );
        // No `complete` in the answer: only the first songs are taken to be here.
        assert_eq!((page.volume_count, page.complete), (1, false));
        assert_eq!(page.tracks[0].number, None);
    }

    #[test]
    fn numbers_are_put_right_and_a_cover_off_the_reach_is_dropped() {
        let body = json!({ "id": "td:9", "title": "X", "artist": "A", "volumeCount": 0, "year": 12,
            "artwork": "http://plain.example/a.jpg",
            "tracks": [ { "id": "td:1", "title": "One", "artist": "A", "trackNumber": 0, "volumeNumber": -3 } ] });
        let page = album_from(&body, &|u: &str| u.starts_with("https://")).unwrap();
        assert_eq!((page.volume_count, page.year, page.art), (1, None, None));
        assert_eq!((page.tracks[0].number, page.tracks[0].volume), (None, None));
        assert!(album_from(&json!({ "title": "no id" }), &any).is_err());
    }

    #[test]
    fn only_plain_ids_are_asked_for() {
        assert!(askable("td:58990523").is_ok());
        assert!(askable("td:1").is_ok() && askable("td:1234567890").is_ok());
        for bad in [
            "", "td/1", "td:1?x=2", "../x", "td 1", "..", ".", "td:..", "td:0", "td:01", "td:", "td:12345678901",
            "1", "tx:1", "td:1/../2", "td:1%2f", &"1".repeat(65),
        ] {
            assert!(askable(bad).is_err(), "{bad}");
        }
    }
}
