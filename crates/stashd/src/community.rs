//! Community's posts, from the window's side: the share service's `/v1/community/*` routes passed on with this
//! computer's Community key (the key itself is made in `sessions.rs`: `GET /api/community`, `POST /api/community/join`,
//! which this module leaves alone), and the switch that turns Community off on this computer. Everything wrong is
//! refused here, before anything leaves the computer; the service's answer comes back as it is.

use std::io::Read;
use std::sync::atomic::{AtomicUsize, Ordering};

use anyhow::Result;
use serde_json::{Value, json};
use stash_core::Library;
use tiny_http::{Method, Request};
use url::Url;

use crate::serve::{Reply, State, header, reply_json};
use crate::sessions::{KEY_HEADER, MOST_AT_ONCE, fail, header_of, is_key, not_allowed, pass};

/// The library setting for the switch: anything but "0" is on.
pub(crate) const SETTING: &str = "community.on";
/// A post's body, as the share service takes it at most.
const POST_CAP: u64 = 256 * 1024;
/// How many posts the feed is asked for (the service's most; it has no paging).
const FEED_LIMIT: u32 = 100;
/// The most songs a post may hold (the service's own limit): what `/api/community/songs` is asked about at most.
const POST_SONGS: usize = 500;

/// Whether Community is switched on here (the setting is anything but "0").
pub(crate) fn switched_on(library: &Library) -> Result<bool> {
    Ok(library.setting(SETTING)?.as_deref() != Some("0"))
}

/// A post's id: the service's 8 letters or digits.
fn is_post_id(text: &str) -> bool {
    text.len() == 8 && text.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// A place among the calls Community has under way, given back when dropped.
struct Asking<'a>(&'a AtomicUsize);

impl Drop for Asking<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn asking(count: &AtomicUsize) -> Option<Asking<'_>> {
    if count.fetch_add(1, Ordering::SeqCst) >= MOST_AT_ONCE {
        count.fetch_sub(1, Ordering::SeqCst);
        return None;
    }
    Some(Asking(count))
}

/// One of the share service's routes, as the window asked for it (its id checked).
enum Asked {
    Feed,
    Mine,
    Me,
    Create,
    Post(String),
    Vote(String),
    Heard(String),
}

impl Asked {
    fn of(path: &str) -> Option<Asked> {
        let rest = path.strip_prefix("/api/community/")?;
        Some(match rest {
            "feed" => Asked::Feed,
            "mine" => Asked::Mine,
            "me" => Asked::Me,
            "posts" => Asked::Create,
            _ => {
                let mut parts = rest.strip_prefix("posts/")?.split('/');
                let id = parts.next().filter(|id| is_post_id(id))?.to_string();
                let asked = match parts.next() {
                    None => Asked::Post(id),
                    Some("vote") => Asked::Vote(id),
                    Some("heard") => Asked::Heard(id),
                    Some(_) => return None,
                };
                if parts.next().is_some() {
                    return None;
                }
                asked
            }
        })
    }

    fn methods(&self) -> &'static [&'static str] {
        match self {
            Asked::Feed | Asked::Mine | Asked::Me => &["GET", "HEAD"],
            Asked::Create => &["POST"],
            Asked::Post(_) => &["GET", "HEAD", "DELETE"],
            Asked::Vote(_) | Asked::Heard(_) => &["PUT"],
        }
    }

    /// Whether the route needs the window's key: the feed and a post may be read without one.
    fn keyed(&self, read: bool) -> bool {
        !(matches!(self, Asked::Feed) || (matches!(self, Asked::Post(_)) && read))
    }

    /// The service's path (and query).
    fn upstream(&self) -> String {
        match self {
            Asked::Feed => format!("/v1/community/feed?limit={FEED_LIMIT}"),
            Asked::Mine => "/v1/community/mine".into(),
            Asked::Me => "/v1/community/me".into(),
            Asked::Create => "/v1/community/posts".into(),
            Asked::Post(id) => format!("/v1/community/posts/{id}"),
            Asked::Vote(id) => format!("/v1/community/posts/{id}/vote"),
            Asked::Heard(id) => format!("/v1/community/posts/{id}/heard"),
        }
    }

    /// The body the service is sent: none for a read, a heard mark or a delete; a vote and a post rebuilt from their
    /// known fields. A refusal when the window's body is not one.
    fn body(&self, request: &mut Request, read: bool) -> std::result::Result<Option<Vec<u8>>, Reply> {
        if read || matches!(self, Asked::Heard(_)) || *request.method() == Method::Delete {
            return Ok(None);
        }
        let sent = written(request)?;
        let rebuilt = match self {
            // -1, 0 or 1 (a whole number: 1.0 is not a vote).
            Asked::Vote(_) => match sent.get("value").and_then(Value::as_i64) {
                Some(value @ -1..=1) => json!({ "value": value }),
                _ => return Err(fail(400, "bad_request")),
            },
            Asked::Create => post_of(&sent).ok_or_else(|| fail(400, "bad_request"))?,
            _ => return Err(fail(400, "bad_request")),
        };
        Ok(Some(rebuilt.to_string().into_bytes()))
    }
}

/// A post as the service takes it: `{ kind, name, title, body }`, the body holding only a song's `track`, or a
/// playlist's or mix's `covers` and `tracks`. Each track and cover is passed as it is: the service cleans them.
fn post_of(sent: &Value) -> Option<Value> {
    let kind = sent.get("kind")?.as_str().filter(|k| matches!(*k, "playlist" | "mix" | "song"))?;
    let name = sent.get("name")?.as_str()?;
    // A song is titled by itself, by the service: its title is not needed.
    let title = match sent.get("title") {
        Some(Value::String(title)) => title.as_str(),
        None | Some(Value::Null) if kind == "song" => "",
        _ => return None,
    };
    let held = sent.get("body")?.as_object()?;
    let body = if kind == "song" {
        let track = held.get("track").filter(|t| t.is_object())?;
        json!({ "track": track })
    } else {
        let tracks = held.get("tracks").filter(|t| t.is_array())?;
        match held.get("covers") {
            Some(covers) if covers.is_array() => json!({ "covers": covers, "tracks": tracks }),
            None | Some(Value::Null) => json!({ "tracks": tracks }),
            Some(_) => return None,
        }
    };
    Some(json!({ "kind": kind, "name": name, "title": title, "body": body }))
}

/// The window's JSON body of a write, at most [`POST_CAP`] bytes; or the refusal.
fn written(request: &mut Request) -> std::result::Result<Value, Reply> {
    let json = header_of(request, "Content-Type")
        .is_some_and(|t| t.trim().to_ascii_lowercase().starts_with("application/json"));
    if !json {
        return Err(fail(415, "bad_request"));
    }
    if request.body_length().is_some_and(|length| length as u64 > POST_CAP) {
        return Err(fail(413, "too_large"));
    }
    let mut bytes = Vec::new();
    if request.as_reader().take(POST_CAP + 1).read_to_end(&mut bytes).is_err() {
        return Err(fail(400, "bad_request"));
    }
    if bytes.len() as u64 > POST_CAP {
        return Err(fail(413, "too_large"));
    }
    serde_json::from_slice(&bytes).map_err(|_| fail(400, "bad_request"))
}

/// `POST /api/community/songs {ids}` → `{ songs }`: songs of the library as a post carries them (`t a al d isrc sp yt
/// art`, and the row's `id`). Answered from the library: nothing is asked of the share service.
fn songs(state: &State, request: &mut Request) -> Result<Reply> {
    if *request.method() != Method::Post {
        return Ok(not_allowed(&["POST"]));
    }
    let sent = match written(request) {
        Ok(sent) => sent,
        Err(refusal) => return Ok(refusal),
    };
    let ids: Option<Vec<i64>> = sent
        .get("ids")
        .and_then(Value::as_array)
        .filter(|ids| ids.len() <= POST_SONGS)
        .and_then(|ids| ids.iter().map(Value::as_i64).collect());
    let Some(ids) = ids else {
        return Ok(fail(400, "bad_request"));
    };
    let songs = state.library.lock().unwrap().songs_to_post(&ids)?;
    Ok(reply_json(200, json!({ "songs": songs })))
}

/// `/api/community/*` but the key's own two routes (`/api/community`, `/api/community/join`: Sessions'). `None`: the
/// path is not one of Community's.
pub(crate) fn route(state: &State, request: &mut Request, path: &str) -> Result<Option<Reply>> {
    if !path.starts_with("/api/community/") || path == "/api/community/join" {
        return Ok(None);
    }
    let method = request.method().clone();
    let read = matches!(method, Method::Get | Method::Head);
    if path == "/api/community/status" {
        if !read {
            return Ok(Some(not_allowed(&["GET", "HEAD"])));
        }
        let enabled = switched_on(&state.library.lock().unwrap())?;
        let offline = crate::serve::offline(state);
        let reachable = state.sessions.share.is_some() && !offline;
        return Ok(Some(reply_json(
            200,
            json!({ "on": enabled && reachable, "enabled": enabled, "offline": offline }),
        )));
    }
    if path == "/api/community/songs" {
        return songs(state, request).map(Some);
    }
    let Some(asked) = Asked::of(path) else {
        return Ok(Some(fail(404, "not_found")));
    };
    let allowed = asked.methods();
    if !allowed.contains(&method.as_str()) {
        return Ok(Some(not_allowed(allowed)));
    }
    let enabled = switched_on(&state.library.lock().unwrap())?;
    let base: Option<&Url> = state.sessions.share.as_ref().filter(|_| enabled);
    let Some(base) = base else {
        return Ok(Some(fail(503, "off")));
    };
    // Stash set to work offline asks nothing of the network.
    if crate::serve::offline(state) {
        return Ok(Some(fail(503, "offline")));
    }
    // No query but the window's own key for this core (`k`): the service's queries are set here.
    let url = Url::parse(&format!("http://local{}", request.url()))?;
    if url.query_pairs().any(|(name, _)| name != "k") {
        return Ok(Some(fail(400, "bad_request")));
    }
    let key = header_of(request, KEY_HEADER);
    if key.as_deref().is_some_and(|k| !is_key(k)) || (asked.keyed(read) && key.is_none()) {
        return Ok(Some(fail(401, "bad_key")));
    }
    let body = match asked.body(request, read) {
        Ok(body) => body,
        Err(refusal) => return Ok(Some(refusal)),
    };
    // A share service that hangs holds a few of the core's request workers, never all of them.
    let Some(_asking) = asking(&state.sessions.community_asking) else {
        return Ok(Some(fail(503, "busy").with_header(header("Retry-After", "1"))));
    };
    let method = if read { "GET" } else { method.as_str() };
    Ok(Some(pass(base, method, &asked.upstream(), key.as_deref(), body)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_post_is_rebuilt_from_its_known_fields() {
        let track = json!({ "t": "Song", "a": "Artist" });
        let song = post_of(&json!({ "kind": "song", "name": "Me", "body": { "track": track, "tracks": [1] }, "x": 1 }));
        assert_eq!(song, Some(json!({ "kind": "song", "name": "Me", "title": "", "body": { "track": track } })));
        let list = post_of(&json!({
            "kind": "mix", "name": "Me", "title": "T", "body": { "covers": ["c"], "tracks": [track], "track": track }
        }));
        assert_eq!(
            list,
            Some(json!({ "kind": "mix", "name": "Me", "title": "T", "body": { "covers": ["c"], "tracks": [track] } }))
        );
        for bad in [
            json!({ "kind": "album", "name": "n", "title": "t", "body": { "tracks": [] } }),
            json!({ "kind": "playlist", "name": 1, "title": "t", "body": { "tracks": [] } }),
            json!({ "kind": "playlist", "name": "n", "body": { "tracks": [] } }),
            json!({ "kind": "playlist", "name": "n", "title": "t", "body": { "covers": "c", "tracks": [] } }),
            json!({ "kind": "playlist", "name": "n", "title": "t", "body": { "track": {} } }),
            json!({ "kind": "song", "name": "n", "body": { "tracks": [] } }),
            json!({ "kind": "song", "name": "n", "body": [] }),
        ] {
            assert_eq!(post_of(&bad), None, "{bad}");
        }
    }

    #[test]
    fn ids_are_eight_letters_or_digits() {
        assert!(is_post_id("abcD1234"));
        assert!(!is_post_id("abc"));
        assert!(!is_post_id("abcd-123"));
    }

    #[test]
    fn routes_are_told_apart() {
        assert!(matches!(Asked::of("/api/community/feed"), Some(Asked::Feed)));
        assert!(matches!(Asked::of("/api/community/posts/abcd1234/vote"), Some(Asked::Vote(_))));
        for wrong in [
            "/api/community/posts/abc",
            "/api/community/posts/abcd1234/vote/x",
            "/api/community/posts/abcd1234/other",
            "/api/community/nothing",
        ] {
            assert!(Asked::of(wrong).is_none(), "{wrong}");
        }
    }

    #[test]
    fn five_calls_at_once_are_not_allowed() {
        let count = AtomicUsize::new(0);
        let held: Vec<_> = (0..MOST_AT_ONCE).map(|_| asking(&count).expect("a place")).collect();
        assert!(asking(&count).is_none());
        drop(held);
        assert!(asking(&count).is_some());
    }
}
