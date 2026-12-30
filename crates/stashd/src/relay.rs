//! The relay: the engine reads an add-on's stream of a library song through the core (`/relay/{token}`), and the
//! core keeps a copy of what passes. The next time the song is played it comes from that copy: no connection is
//! needed and the add-on is not asked (its allowance is the listener's). Nothing is fetched twice: a copy is written
//! only from the engine's own reading of the stream, from its start to its end; a stream the engine seeks in before
//! it has read it all is relayed and not kept.
//!
//! A stream that breaks off (a dropped connection, a reset server) is picked up again where it stopped, so the song
//! does not end early; one whose length is known goes to the engine with that length, so an end that comes too soon
//! is never taken for the song's end.
//!
//! The relay is also the only way the engine reaches an add-on's server: every add-on stream is handed to the engine
//! as a relay address, and every connection the relay makes is held to the add-on's reach. A playlist of pieces
//! (HLS, DASH) comes through `/relay/o/{token}/{path}`, a token standing for one server: the playlist is rewritten so
//! that every address in it names the relay too ([`crate::pieces`]), and its pieces come the same way. What starts as
//! text (a playlist, whatever its server calls it) is never passed to the engine as it is.
//!
//! Also the routes for the copies: `GET /api/played` (how many, how much room), `POST /api/played` (`cap_mb`: how
//! much room they may take, 0 for none) and `POST /api/played/clear`.

use std::collections::HashMap;
use std::collections::hash_map::RandomState;
use std::fs::File;
use std::hash::{BuildHasher, Hasher};
use std::io::{BufWriter, ErrorKind, Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Result;
use serde_json::{Value, json};
use stash_core::Library;
use stash_core::downloads;
use stash_core::played::{self, PlayedCopy};
use stash_core::player::Located;
use stash_core::reach::Reach;
use tiny_http::{Header, Method, Request, Response, StatusCode};
use url::Url;

use crate::early::Early;
use crate::pieces;
use crate::serve::{Reply, State, body_json, now_ms, reply_json};

/// How long a relay link is answered: the engine opens it again to seek, until the song is over.
const ANSWERED_FOR: Duration = Duration::from_secs(12 * 3600);
/// How many links are kept at most (the oldest go first).
const MOST_LINKS: usize = 64;
/// How many times a stream that broke off is picked up again.
const PICK_UPS: u32 = 3;
/// How much more of it has to come for a stream picked up again to count as going on: it may break off as often again.
const GOES_ON: u64 = 256 * 1024;
/// How long YouTube may send nothing of a stream that is being read before it counts as broken off. It cuts some files
/// after their first megabyte and leaves the connection open: the song stood still at 1:04, without end.
const YOUTUBE_SILENT: Duration = Duration::from_secs(12);
/// How many servers the engine may be reaching through the relay at once (the oldest go first).
const MOST_ORIGINS: usize = 256;
/// The largest playlist the relay reads and rewrites.
const PLAYLIST_MOST: u64 = 4 * 1024 * 1024;

/// What lets go of the add-on's answer a link came from (its link failed: the add-on is asked afresh next time).
pub(crate) type Forget = Arc<dyn Fn() + Send + Sync>;

/// The streams being relayed, and the folder the copies go to.
pub(crate) struct Relays {
    links: Mutex<HashMap<String, Arc<Link>>>,
    folder: PathBuf,
    keys: RandomState,
    made: AtomicU64,
    /// Counts the times every copy was cleared: a copy that was coming in then is not kept.
    cleared: Arc<AtomicU64>,
    /// Copies' files that could not be deleted (the engine had one open): deleted later.
    undeleted: Arc<Mutex<Vec<String>>>,
    /// The songs whose copy was the last thing handed to the engine for them: one the engine fails on is let go.
    handed: Mutex<HashMap<i64, Instant>>,
    /// The servers the engine reaches through the relay (the playlists of pieces and their pieces), by token.
    origins: Mutex<HashMap<String, Arc<Origin>>>,
    /// The first pieces of songs, fetched before the engine asks for them.
    early: Arc<Early>,
}

/// A server whose playlists and pieces the engine asks of the relay: its scheme, host and port, and the reach of the
/// add-on that named it.
struct Origin {
    origin: String,
    reach: Reach,
    at: Instant,
    /// Lets go of the add-on's answer that named this server, when a piece of it fails.
    forget: Option<Forget>,
}

/// Whether two answers' forgets are the same one (or neither is): a server is shared only by the pieces of one
/// add-on answer, so a failing song lets go of its own answer and no other song's.
fn same_forget(a: &Option<Forget>, b: &Option<Forget>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => std::ptr::eq(Arc::as_ptr(a) as *const (), Arc::as_ptr(b) as *const ()),
        _ => false,
    }
}

/// A stream the engine may ask for: where it is, which song it is, and where it came from.
struct Link {
    url: String,
    id: i64,
    /// A song of the library, of which a copy may be kept (one an add-on found that is not in the library is relayed
    /// and never kept).
    keep: bool,
    /// As near as the add-on that named it may send Stash: every connection for it is held to this, redirects too.
    reach: Reach,
    tier: Option<String>,
    addon: Option<String>,
    at: Instant,
    /// Lets go of the add-on's answer this link came from, when it fails.
    forget: Option<Forget>,
    /// A copy is being written from one of the link's answers (one at a time).
    copying: Arc<AtomicBool>,
    /// From which byte on its server gives nothing more ([`YOUTUBE_SILENT`]): the engine, asking again from there, is
    /// told so at once, and the song ends there. `u64::MAX` while nothing is known of it.
    cut_at: Arc<AtomicU64>,
}

impl Relays {
    /// The relays, keeping copies in `folder`. What a run before left half written there is deleted (unless the
    /// library cannot say which copies it keeps: then nothing is).
    pub(crate) fn new(folder: PathBuf, library: &Library) -> Self {
        if let Ok(kept) = library.played_files() {
            played::tidy(&folder, &kept);
        }
        Self {
            links: Mutex::new(HashMap::new()),
            folder,
            keys: RandomState::new(),
            made: AtomicU64::new(0),
            cleared: Arc::new(AtomicU64::new(0)),
            undeleted: Arc::new(Mutex::new(Vec::new())),
            handed: Mutex::new(HashMap::new()),
            origins: Mutex::new(HashMap::new()),
            early: Arc::new(Early::new()),
        }
    }

    /// Starts fetching the first pieces of the song whose playlist is at `url` (named by an add-on of `reach`), so the
    /// engine finds them ready when it asks. Only what the engine would ask for anyway, held to `reach`.
    pub(crate) fn warm(&self, url: &Url, reach: Reach) {
        self.early.warm(url, reach);
    }

    /// A token hard to guess (the hasher's keys are random for each run), and never the same twice.
    fn token(&self, salt: i64) -> String {
        let mut hasher = self.keys.build_hasher();
        hasher.write_u64(self.made.fetch_add(1, Ordering::Relaxed));
        hasher.write_i64(salt);
        let first = hasher.finish();
        hasher.write_i64(now_ms());
        format!("{first:016x}{:016x}", hasher.finish())
    }

    /// The relay's address for `url` (http or https), an address an add-on of `reach` named that the engine is to
    /// fetch: the same path and query, asked of the relay, which fetches it from `url`'s server held to `reach`.
    /// Where the add-on's answer came from is `forget`, which lets go of it when a piece from the server fails. A server
    /// named by another answer (another `forget`) has an address of its own, though it is the same server.
    pub(crate) fn origin_address_for(
        &self,
        port: u16,
        url: &Url,
        reach: Reach,
        forget: Option<Forget>,
    ) -> String {
        let origin = url.origin().ascii_serialization();
        let mut origins = self.origins.lock().unwrap();
        let known = origins
            .iter()
            .find(|(_, o)| {
                o.origin == origin
                    && o.reach == reach
                    && o.at.elapsed() < ANSWERED_FOR
                    && same_forget(&o.forget, &forget)
            })
            .map(|(token, _)| token.clone());
        let token = match known {
            Some(token) => token,
            None => {
                origins.retain(|_, o| o.at.elapsed() < ANSWERED_FOR);
                while origins.len() >= MOST_ORIGINS {
                    let Some(oldest) = origins
                        .iter()
                        .min_by_key(|(_, o)| o.at)
                        .map(|(token, _)| token.clone())
                    else {
                        break;
                    };
                    origins.remove(&oldest);
                }
                let token = self.token(origins.len() as i64);
                origins.insert(
                    token.clone(),
                    Arc::new(Origin {
                        origin,
                        reach,
                        at: Instant::now(),
                        forget,
                    }),
                );
                token
            }
        };
        format!(
            "http://127.0.0.1:{port}/relay/o/{token}{}",
            &url[url::Position::BeforePath..url::Position::AfterQuery]
        )
    }

    /// The song `id`'s copy and its file: `None` when none is kept. One whose file is gone, or is not the size it
    /// was kept at, is let go.
    pub(crate) fn copy(&self, library: &Mutex<Library>, id: i64) -> Option<(PathBuf, PlayedCopy)> {
        let mut library = library.lock().unwrap();
        let copy = library.played_copy(id, now_ms()).ok().flatten()?;
        let path = self.folder.join(&copy.file);
        if std::fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() == copy.bytes) {
            return Some((path, copy));
        }
        if let Ok(Some(file)) = library.drop_played_copy(id) {
            self.delete(vec![file]);
        }
        None
    }

    /// The song `id`'s copy, to be played.
    pub(crate) fn copy_of(&self, library: &Mutex<Library>, id: i64) -> Option<Located> {
        let (path, copy) = self.copy(library, id)?;
        self.handed.lock().unwrap().insert(id, Instant::now());
        Some(Located {
            locator: path.to_string_lossy().into_owned(),
            tier: copy.tier,
            addon: None,
        })
    }

    /// The song `id` was given to the engine from somewhere other than its copy.
    pub(crate) fn not_handed(&self, id: i64) {
        self.handed.lock().unwrap().remove(&id);
    }

    /// The engine could not play the song `id`: when what it was given was the song's copy, the copy is let go (the
    /// player asks for the song once more, and it comes from an add-on).
    pub(crate) fn failed(&self, library: &Mutex<Library>, id: i64) {
        if self.handed.lock().unwrap().remove(&id).is_none() {
            return;
        }
        let dropped = library.lock().unwrap().drop_played_copy(id);
        if let Ok(Some(file)) = dropped {
            self.delete(vec![file]);
        }
    }

    /// Deletes copies' files; one that cannot be deleted now (the engine has it open) is tried again later.
    pub(crate) fn delete(&self, files: Vec<String>) {
        let left = played::delete_files(&self.folder, &files);
        self.undeleted.lock().unwrap().extend(left);
    }

    /// Tries again to delete the files that could not be deleted, unless one is a kept copy again.
    fn delete_left(&self, library: &Mutex<Library>) {
        let left = std::mem::take(&mut *self.undeleted.lock().unwrap());
        if left.is_empty() {
            return;
        }
        let Ok(kept) = library.lock().unwrap().played_files() else {
            self.undeleted.lock().unwrap().extend(left);
            return;
        };
        let gone: Vec<String> = left.into_iter().filter(|f| !kept.contains(f)).collect();
        self.delete(gone);
    }

    /// Every copy is let go.
    pub(crate) fn clear(&self, library: &Mutex<Library>) -> Result<()> {
        // Counted first: a copy that comes in from now on sees it, and is not kept.
        self.cleared.fetch_add(1, Ordering::AcqRel);
        let gone = library.lock().unwrap().clear_played_copies()?;
        self.handed.lock().unwrap().clear();
        self.delete(gone);
        Ok(())
    }

    /// The address the engine is given for `located`, the stream of the library's song `song` (none for a song an
    /// add-on found that is not in the library), named by an add-on of `reach`: the relay's, on this computer.
    pub(crate) fn link(
        &self,
        port: u16,
        song: Option<i64>,
        located: Located,
        reach: Reach,
        forget: Option<Forget>,
    ) -> Located {
        let id = song.unwrap_or(0);
        let token = self.token(id);
        let mut links = self.links.lock().unwrap();
        links.retain(|_, link| link.at.elapsed() < ANSWERED_FOR);
        while links.len() >= MOST_LINKS {
            let Some(oldest) = links
                .iter()
                .min_by_key(|(_, link)| link.at)
                .map(|(token, _)| token.clone())
            else {
                break;
            };
            links.remove(&oldest);
        }
        links.insert(
            token.clone(),
            Arc::new(Link {
                url: located.locator,
                id,
                keep: song.is_some(),
                reach,
                tier: located.tier.clone(),
                addon: located.addon.clone(),
                at: Instant::now(),
                forget,
                copying: Arc::new(AtomicBool::new(false)),
                cut_at: Arc::new(AtomicU64::new(u64::MAX)),
            }),
        );
        Located {
            locator: format!("http://127.0.0.1:{port}/relay/{token}"),
            ..located
        }
    }

    /// Answers the engine's request for a relay link, on a thread of its own (a stream stays open while it plays).
    /// `port` is the core's, for the relay addresses a playlist is rewritten to.
    pub(crate) fn answer(
        self: &Arc<Self>,
        library: Arc<Mutex<Library>>,
        request: Request,
        port: u16,
    ) {
        let relays = Arc::clone(self);
        let spawned = std::thread::Builder::new()
            .name("stash-relay".into())
            .spawn(move || relays.relay(&library, request, port));
        if let Err(e) = spawned {
            eprintln!("the relay could not start: {e}");
        }
    }

    fn relay(&self, library: &Arc<Mutex<Library>>, request: Request, port: u16) {
        let plain = |status: u16, text: &str| {
            Response::from_string(text).with_status_code(StatusCode(status))
        };
        self.delete_left(library);
        if *request.method() != Method::Get {
            let _ = request.respond(plain(405, "only GET"));
            return;
        }
        // The engine sends none of these; a web page does.
        let from_a_page = request.headers().iter().any(|h| {
            let name = h.field.as_str().as_str().to_ascii_lowercase();
            name == "origin" || name == "referer" || name.starts_with("sec-fetch-")
        });
        if from_a_page {
            let _ = request.respond(plain(403, "for the player only"));
            return;
        }
        if let Some(rest) = request.url().strip_prefix("/relay/o/").map(str::to_string) {
            self.piece(&rest, request, port);
            return;
        }
        let link = request
            .url()
            .strip_prefix("/relay/")
            .and_then(|token| self.links.lock().unwrap().get(token).cloned());
        let Some(link) = link else {
            let _ = request.respond(plain(404, "no such stream"));
            return;
        };
        let range = request
            .headers()
            .iter()
            .find(|h| h.field.equiv("Range"))
            .map(|h| h.value.as_str().to_string());
        let from = range.as_deref().and_then(asked_from).unwrap_or(0);
        eprintln!("{:?} the engine asks for {range:?}, cut at {}", link.at.elapsed(), link.cut_at.load(Ordering::Acquire));
        if from >= link.cut_at.load(Ordering::Acquire) {
            let _ = request.respond(plain(410, "the stream gives nothing from there on"));
            return;
        }
        let silence = (link.addon.as_deref() == Some(stash_core::youtube::ID)).then_some(YOUTUBE_SILENT);
        let opened = downloads::open_stream_watched(&link.url, link.reach, range.as_deref(), silence);
        let mut upstream = match opened {
            Ok(upstream) => upstream,
            Err(trouble) => {
                if let Some(forget) = &link.forget {
                    forget();
                }
                let _ = request.respond(plain(502, &said(trouble)));
                return;
            }
        };
        if gone_for_good(upstream.status)
            && let Some(forget) = &link.forget
        {
            forget();
        }
        // A playlist of pieces (whatever its server calls it: what starts as text is one) is not passed on as it is:
        // the engine is sent to the relay's own address for it, where it is rewritten and its pieces come through
        // the relay too.
        let from_start = upstream.status != 206
            || upstream
                .range
                .as_deref()
                .and_then(span)
                .is_some_and(|(start, _, _)| start == 0);
        let head = if from_start {
            let (head, body) = peek(upstream.body);
            upstream.body = body;
            head
        } else {
            Vec::new()
        };
        if pieces::is_playlist(&content_type(&upstream), "") || is_text(&head) {
            let to = Url::parse(&upstream.url)
                .map(|landed| {
                    self.origin_address_for(port, &landed, link.reach, link.forget.clone())
                })
                .ok()
                .and_then(|to| Header::from_bytes(&b"Location"[..], to.as_bytes()).ok());
            match to {
                Some(to) => {
                    let _ = request.respond(Response::empty(StatusCode(302)).with_header(to));
                }
                None => {
                    let _ = request.respond(plain(502, "the stream's address cannot be given"));
                }
            }
            return;
        }
        let mut headers = Vec::new();
        let mut add = |name: &str, value: &str| {
            if let Ok(h) = Header::from_bytes(name.as_bytes(), value.as_bytes()) {
                headers.push(h);
            }
        };
        if let Some(kind) = &upstream.content_type {
            add("Content-Type", kind);
        }
        if let Some(range) = &upstream.range {
            add("Content-Range", range);
        }
        if upstream.ranges {
            add("Accept-Ranges", "bytes");
        }
        // Where this answer is in the whole stream: a part ("bytes 100-999/1000"), or all of it.
        let span = upstream.range.as_deref().and_then(span);
        let (at, end) = match (upstream.status, span) {
            (206, Some((start, end, _))) => (start, Some(end)),
            (206, None) => (0, None),
            _ => (0, upstream.length),
        };
        // Its length: as told, or, for a part told without one, from where the part is.
        let told = upstream.length.or(match (upstream.status, span) {
            (206, Some((start, end, _))) => Some(end - start),
            _ => None,
        });
        // A copy is written from an answer that holds the whole stream from its start, when there is room for it. A
        // part whose length is told otherwise than its range is not trusted to be whole.
        let from_start = range.as_deref().is_none_or(|r| r.trim() == "bytes=0-");
        let whole = upstream.status == 200
            || (upstream.status == 206
                && span.is_some_and(|(start, end, total)| {
                    start == 0 && total == Some(end) && upstream.length.is_none_or(|n| n == end)
                }));
        let cap = library.lock().unwrap().played_cap_bytes().unwrap_or(0);
        let copying = link.keep
            && from_start
            && whole
            && !upstream.encoded
            && cap > 0
            && told.is_none_or(|n| n <= cap)
            && !link.copying.swap(true, Ordering::AcqRel);
        let length = told.and_then(|n| usize::try_from(n).ok());
        let status = StatusCode(upstream.status);
        let body = Resume {
            url: link.url.clone(),
            reach: link.reach,
            silence,
            body: upstream.body,
            at,
            end,
            tries: 0,
            picked_up_at: at,
            cut_at: Arc::clone(&link.cut_at),
        };
        let respond = |body: Box<dyn Read + Send>| {
            let response = Response::new(status, headers, body, length, None);
            // A known length is sent as it is, so an end that comes too soon is not taken for the end.
            let response = match length {
                Some(_) => response.with_chunked_threshold(usize::MAX),
                None => response,
            };
            let _ = request.respond(response);
        };
        if copying {
            let part = self.folder.join(format!(
                "{}-{:x}.part",
                link.id,
                self.made.fetch_add(1, Ordering::Relaxed)
            ));
            respond(Box::new(Tee::new(
                Box::new(body),
                part,
                told,
                Keep {
                    library: Arc::clone(library),
                    folder: self.folder.clone(),
                    link: Arc::clone(&link),
                    cleared: Arc::clone(&self.cleared),
                    generation: self.cleared.load(Ordering::Acquire),
                    undeleted: Arc::clone(&self.undeleted),
                },
            )));
        } else {
            respond(Box::new(body));
        }
    }
}

impl Relays {
    /// The engine asks for a playlist or a piece of one: `rest` is "{token}/{path}". A playlist (by its type, its
    /// address, or because it starts as text) is read whole, rewritten, and given as text; a piece is passed on.
    fn piece(&self, rest: &str, request: Request, port: u16) {
        let plain = |status: u16, text: &str| {
            Response::from_string(text).with_status_code(StatusCode(status))
        };
        let (token, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
        let origin = self.origins.lock().unwrap().get(token).cloned();
        let Some(origin) = origin.filter(|o| o.at.elapsed() < ANSWERED_FOR) else {
            let _ = request.respond(plain(404, "no such server"));
            return;
        };
        let asked = format!(
            "{}{}",
            origin.origin,
            if path.is_empty() { "/" } else { path }
        );
        let range = request
            .headers()
            .iter()
            .find(|h| h.field.equiv("Range"))
            .map(|h| h.value.as_str().to_string());
        let forget = origin.forget.clone();
        let began = Instant::now();
        // What was fetched ahead (or is on its way) is given as it is; the rest is asked of its server.
        let early = self.early.get(&asked, range.as_deref(), origin.reach);
        let mut upstream = match early {
            Some(piece) => {
                stash_core::timing::note("relay piece (from memory)", began.elapsed());
                piece.upstream(crate::early::from_start(range.as_deref()))
            }
            None => match downloads::open_stream(&asked, origin.reach, range.as_deref()) {
                Ok(upstream) => upstream,
                Err(trouble) => {
                    if let Some(forget) = &forget {
                        forget();
                    }
                    let _ = request.respond(plain(502, &said(trouble)));
                    return;
                }
            },
        };
        if gone_for_good(upstream.status)
            && let Some(forget) = &forget
        {
            forget();
        }
        let (head, body) = peek(upstream.body);
        upstream.body = body;
        let landed_path = Url::parse(&upstream.url)
            .map(|u| u.path().to_string())
            .unwrap_or_default();
        if !(pieces::is_playlist(&content_type(&upstream), &landed_path) || is_text(&head)) {
            upstream.body = Box::new(Timed::new(upstream.body, "relay piece body"));
            pass_on(request, upstream);
            return;
        }
        // A playlist: read whole, and rewritten.
        let Ok(landed) = Url::parse(&upstream.url) else {
            let _ = request.respond(plain(502, "the playlist's address cannot be read"));
            return;
        };
        let mut bytes = Vec::new();
        let read = upstream
            .body
            .take(PLAYLIST_MOST + 1)
            .read_to_end(&mut bytes);
        if read.is_err() || bytes.len() as u64 > PLAYLIST_MOST {
            let _ = request.respond(plain(502, "the playlist could not be read whole"));
            return;
        }
        let Some((text, kind)) = String::from_utf8(bytes)
            .ok()
            .and_then(|text| pieces::kind_of(&text).map(|kind| (text, kind)))
        else {
            let _ = request.respond(plain(
                502,
                "the stream is text, and not a playlist Stash knows",
            ));
            return;
        };
        // A DASH playlist names its pieces from where it is: one that came from elsewhere (a redirect) is asked of
        // the relay at its own address, so they are named from there.
        if kind == pieces::Kind::Dash && landed.as_str() != asked {
            let to = self.origin_address_for(port, &landed, origin.reach, forget.clone());
            if let Ok(to) = Header::from_bytes(&b"Location"[..], to.as_bytes()) {
                let _ = request.respond(Response::empty(StatusCode(302)).with_header(to));
                return;
            }
        }
        let mut servers = std::collections::HashSet::new();
        let rewritten = pieces::rewrite(kind, &text, &landed, &mut |url: &Url| {
            servers.insert(url.origin().ascii_serialization());
            self.origin_address_for(port, url, origin.reach, forget.clone())
        });
        let rewritten = match rewritten {
            Ok(_) if servers.len() > pieces::MOST_SERVERS => Err(format!(
                "the playlist names more than {} servers",
                pieces::MOST_SERVERS
            )),
            other => other,
        };
        match rewritten {
            Ok(text) => {
                let kind = match kind {
                    pieces::Kind::Hls => "application/vnd.apple.mpegurl",
                    pieces::Kind::Dash => "application/dash+xml",
                };
                let mut response = Response::from_string(text);
                if let Ok(h) = Header::from_bytes(&b"Content-Type"[..], kind.as_bytes()) {
                    response = response.with_header(h);
                }
                let _ = request.respond(response);
            }
            Err(why) => {
                let _ = request.respond(plain(502, &why));
            }
        }
    }
}

/// The first byte a `Range` header asks for ("bytes=100-", "bytes=100-199").
fn asked_from(range: &str) -> Option<u64> {
    range.trim().strip_prefix("bytes=")?.split('-').next()?.trim().parse().ok()
}

/// Whether a server's `status` says the link it was asked at is no good any more (expired, refused, gone).
fn gone_for_good(status: u16) -> bool {
    matches!(status, 401 | 403 | 404 | 410)
}

/// A body read through, its time noted when it ends (see [`stash_core::timing`]).
struct Timed {
    body: Box<dyn Read + Send>,
    what: &'static str,
    began: Instant,
    noted: bool,
}

impl Timed {
    fn new(body: Box<dyn Read + Send>, what: &'static str) -> Self {
        Self {
            body,
            what,
            began: Instant::now(),
            noted: false,
        }
    }
}

impl Read for Timed {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.body.read(buf)?;
        if n == 0 && !self.noted {
            self.noted = true;
            stash_core::timing::note(self.what, self.began.elapsed());
        }
        Ok(n)
    }
}

/// A piece, passed on as it came: its status, type, length and range.
fn pass_on(request: Request, upstream: downloads::Upstream) {
    let mut headers = Vec::new();
    let mut add = |name: &str, value: &str| {
        if let Ok(h) = Header::from_bytes(name.as_bytes(), value.as_bytes()) {
            headers.push(h);
        }
    };
    if let Some(kind) = &upstream.content_type {
        add("Content-Type", kind);
    }
    if let Some(range) = &upstream.range {
        add("Content-Range", range);
    }
    if upstream.ranges {
        add("Accept-Ranges", "bytes");
    }
    let length = upstream.length.and_then(|n| usize::try_from(n).ok());
    let response = Response::new(
        StatusCode(upstream.status),
        headers,
        upstream.body,
        length,
        None,
    );
    let response = match length {
        Some(_) => response.with_chunked_threshold(usize::MAX),
        None => response,
    };
    let _ = request.respond(response);
}

/// The type the server gave, without its parameters, in lower case.
fn content_type(upstream: &downloads::Upstream) -> String {
    upstream
        .content_type
        .as_deref()
        .unwrap_or_default()
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
}

/// How many bytes are looked at to tell sound from text.
const HEAD: usize = 64;

/// The first bytes of `body`, and `body` whole again.
fn peek(mut body: Box<dyn Read + Send>) -> (Vec<u8>, Box<dyn Read + Send>) {
    let mut head = Vec::with_capacity(HEAD);
    let _ = (&mut body).take(HEAD as u64).read_to_end(&mut head);
    let whole = std::io::Cursor::new(head.clone()).chain(body);
    (head, Box::new(whole))
}

/// Whether the first bytes of an answer are text (a playlist, whatever its server called it), not sound: UTF-8 (a
/// character cut off at the end aside), with no control characters but tabs and line ends. Every sound file Stash
/// plays starts with bytes that are not.
fn is_text(head: &[u8]) -> bool {
    if head.is_empty() {
        return false;
    }
    let text = match std::str::from_utf8(head) {
        Ok(text) => text,
        Err(e) if e.error_len().is_none() => {
            std::str::from_utf8(&head[..e.valid_up_to()]).unwrap_or_default()
        }
        Err(_) => return false,
    };
    !text.is_empty()
        && text
            .chars()
            .all(|c| !c.is_control() || matches!(c, '\t' | '\n' | '\r'))
}

/// Why a stream could not be opened, in words.
fn said(trouble: downloads::Trouble) -> String {
    match trouble {
        downloads::Trouble::Failed(why)
        | downloads::Trouble::Held(why, _)
        | downloads::Trouble::Away(why)
        | downloads::Trouble::Busy(why, _)
        | downloads::Trouble::Later(why, _)
        | downloads::Trouble::Refused(why, _) => why,
        downloads::Trouble::Cancelled => "cancelled".into(),
    }
}

/// Where a `Content-Range` answer ("bytes 100-999/1000") is in the whole stream: its start, its end (after its last
/// byte), and the whole length when it is told.
fn span(range: &str) -> Option<(u64, u64, Option<u64>)> {
    let rest = range.trim().strip_prefix("bytes ")?;
    let (part, total) = rest.split_once('/')?;
    let (start, last) = part.split_once('-')?;
    let (start, last) = (
        start.trim().parse::<u64>().ok()?,
        last.trim().parse::<u64>().ok()?,
    );
    let end = last.checked_add(1).filter(|end| *end > start)?;
    let total = match total.trim() {
        "*" => None,
        n => Some(n.parse::<u64>().ok()?),
    };
    Some((start, end, total))
}

/// The stream from the add-on's server, picked up again where it broke off (a dropped connection, a reset) a few
/// times, so the engine reading through the relay is not told of it. Only a stream whose end is known can be.
struct Resume {
    url: String,
    reach: Reach,
    /// How long its server may send nothing before that counts as broken off.
    silence: Option<Duration>,
    body: Box<dyn Read + Send>,
    /// Where the stream is in the whole of it.
    at: u64,
    /// Where it ends (after its last byte).
    end: Option<u64>,
    /// How many times it was picked up again since it last went on, and where it was then.
    tries: u32,
    picked_up_at: u64,
    /// The link's: told where a watched stream ended for good.
    cut_at: Arc<AtomicU64>,
}

impl Resume {
    /// Whether the server still gives the stream's first byte: it is the rest that is kept back then, and not this
    /// computer's line that is down (the engine asks again, and the song goes on once the line is back).
    fn gives_its_start(&self) -> bool {
        downloads::open_stream_watched(&self.url, self.reach, Some("bytes=0-0"), Some(Duration::from_secs(4)))
            .is_ok_and(|answer| (200..300).contains(&answer.status))
    }

    fn pick_up(&mut self) -> bool {
        let Some(end) = self.end else {
            return false;
        };
        if self.at >= self.picked_up_at + GOES_ON {
            self.tries = 0;
        }
        if self.tries >= PICK_UPS || self.at >= end {
            return false;
        }
        self.tries += 1;
        self.picked_up_at = self.at;
        std::thread::sleep(Duration::from_millis(400 * u64::from(self.tries)));
        let asked = format!("bytes={}-{}", self.at, end - 1);
        match downloads::open_stream_watched(&self.url, self.reach, Some(&asked), self.silence) {
            Ok(upstream)
                if upstream.status == 206
                    && !upstream.encoded
                    && upstream
                        .range
                        .as_deref()
                        .and_then(span)
                        .map(|(start, _, _)| start)
                        == Some(self.at) =>
            {
                self.body = upstream.body;
                true
            }
            _ => false,
        }
    }
}

impl Read for Resume {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        loop {
            let broke = match self.body.read(buf) {
                Ok(0) if self.end.is_some_and(|end| self.at < end) => {
                    std::io::Error::new(ErrorKind::UnexpectedEof, "the stream ended too soon")
                }
                Ok(n) => {
                    self.at += n as u64;
                    return Ok(n);
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => e,
            };
            let going_on = self.pick_up();
            eprintln!("broke at {}: {broke}; goes on: {going_on}", self.at);
            if !going_on {
                if self.silence.is_some() && self.gives_its_start() {
                    self.cut_at.fetch_min(self.at, Ordering::AcqRel);
                }
                return Err(broke);
            }
        }
    }
}

/// What keeping a finished copy needs.
struct Keep {
    library: Arc<Mutex<Library>>,
    folder: PathBuf,
    link: Arc<Link>,
    /// The relays' count of clears, and what it was when the copy began: cleared since, it is not kept.
    cleared: Arc<AtomicU64>,
    generation: u64,
    undeleted: Arc<Mutex<Vec<String>>>,
}

/// The stream as the engine reads it, written to a file as it passes. Whole, the file is kept as the song's copy;
/// cut short (the engine stopped reading, or the server stopped answering), it is deleted.
struct Tee {
    body: Box<dyn Read + Send>,
    out: Option<BufWriter<File>>,
    part: PathBuf,
    head: Vec<u8>,
    got: u64,
    expected: Option<u64>,
    keep: Keep,
}

impl Tee {
    fn new(body: Box<dyn Read + Send>, part: PathBuf, expected: Option<u64>, keep: Keep) -> Self {
        let out = std::fs::create_dir_all(&keep.folder)
            .and_then(|_| File::create(&part))
            .ok()
            .map(|file| BufWriter::with_capacity(256 * 1024, file));
        if out.is_none() {
            keep.link.copying.store(false, Ordering::Release);
        }
        Self {
            body,
            out,
            part,
            head: Vec::with_capacity(64),
            got: 0,
            expected,
            keep,
        }
    }

    /// Stops writing and deletes what was written.
    fn abandon(&mut self) {
        if self.out.take().is_some() {
            let _ = std::fs::remove_file(&self.part);
            self.keep.link.copying.store(false, Ordering::Release);
        }
    }

    /// The stream ended: a whole audio file is kept as the song's copy, room is made, and anything else is deleted.
    fn finish(&mut self) {
        let Some(out) = self.out.take() else {
            return;
        };
        self.keep.link.copying.store(false, Ordering::Release);
        // On the disk before it is named: a power cut never leaves a copy kept that is not all there.
        let written = out.into_inner().is_ok_and(|file| file.sync_all().is_ok());
        let kind = downloads::kind_of(&self.head);
        let whole = self.expected.is_none_or(|n| n == self.got) && self.got > 0;
        let (Some(kind), true, true) = (kind, whole, written) else {
            let _ = std::fs::remove_file(&self.part);
            return;
        };
        let link = &self.keep.link;
        let name = format!("{}.{kind}", link.id);
        let file = self.keep.folder.join(&name);
        if std::fs::rename(&self.part, &file).is_err() {
            let _ = std::fs::remove_file(&self.part);
            return;
        }
        let kept = {
            let mut library = self.keep.library.lock().unwrap();
            // Every copy was cleared while this one came in: it goes too.
            if self.keep.cleared.load(Ordering::Acquire) != self.keep.generation {
                drop(library);
                let _ = std::fs::remove_file(&file);
                return;
            }
            library.keep_played_copy(
                link.id,
                &name,
                self.got,
                link.tier.as_deref(),
                link.addon.as_deref(),
                now_ms(),
            )
        };
        match kept {
            Ok((_, gone)) => {
                let left = played::delete_files(&self.keep.folder, &gone);
                self.keep.undeleted.lock().unwrap().extend(left);
            }
            Err(_) => {
                let _ = std::fs::remove_file(&file);
            }
        }
    }
}

impl Read for Tee {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = match self.body.read(buf) {
            Ok(n) => n,
            Err(e) => {
                self.abandon();
                return Err(e);
            }
        };
        if n == 0 {
            self.finish();
            return Ok(0);
        }
        if let Some(out) = self.out.as_mut() {
            if self.head.len() < 64 {
                let take = (64 - self.head.len()).min(n);
                self.head.extend_from_slice(&buf[..take]);
            }
            // Not audio (a web page, an error): passed on to the engine, not kept.
            let not_audio = self.head.len() >= 12 && downloads::kind_of(&self.head).is_none();
            if not_audio || out.write_all(&buf[..n]).is_err() {
                self.abandon();
            } else {
                self.got += n as u64;
                if self.expected == Some(self.got) {
                    self.finish();
                }
            }
        }
        Ok(n)
    }
}

impl Drop for Tee {
    fn drop(&mut self) {
        // The engine stopped reading before the end: what was written is not a whole song.
        self.abandon();
    }
}

/// The copies' routes. `None`: the path is not one of them.
pub(crate) fn route(state: &State, request: &mut Request, path: &str) -> Result<Option<Reply>> {
    if path != "/api/played" && path != "/api/played/clear" {
        return Ok(None);
    }
    let room = |state: &State| -> Result<Value> {
        Ok(json!(state.library.lock().unwrap().played_room()?))
    };
    match (request.method(), path) {
        (Method::Get, "/api/played") => Ok(Some(reply_json(200, room(state)?))),
        (Method::Post, "/api/played") => {
            let body = body_json(request)?;
            let Some(cap_mb) = body.get("cap_mb").and_then(Value::as_u64) else {
                return Ok(Some(crate::serve::refuse(400, "cap_mb is needed")));
            };
            let gone = state
                .library
                .lock()
                .unwrap()
                .set_played_cap(cap_mb.min(1 << 20))?;
            state.relays.delete(gone);
            Ok(Some(reply_json(200, room(state)?)))
        }
        (Method::Post, "/api/played/clear") => {
            state.relays.clear(&state.library)?;
            Ok(Some(reply_json(200, room(state)?)))
        }
        _ => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_range_is_read_whole_or_not_at_all() {
        assert_eq!(span("bytes 0-999/1000"), Some((0, 1000, Some(1000))));
        assert_eq!(span("bytes 100-199/*"), Some((100, 200, None)));
        assert_eq!(span(" bytes 5-5/6 "), Some((5, 6, Some(6))));
        // An end past what a number holds, an end before the start, and words.
        assert_eq!(span(&format!("bytes 0-{}/1", u64::MAX)), None);
        assert_eq!(span("bytes 9-3/10"), None);
        assert_eq!(span("bytes */1000"), None);
        assert_eq!(span("items 0-9/10"), None);
    }

    /// A body that gives `first` and then breaks off.
    struct Breaks(Vec<u8>);

    impl Read for Breaks {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.0.is_empty() {
                return Err(std::io::Error::new(ErrorKind::ConnectionReset, "reset"));
            }
            let n = buf.len().min(self.0.len());
            buf[..n].copy_from_slice(&self.0[..n]);
            self.0.drain(..n);
            Ok(n)
        }
    }

    #[test]
    fn a_stream_that_breaks_off_is_picked_up_where_it_stopped() {
        let data: Vec<u8> = (0..100_000u32).map(|i| (i % 251) as u8).collect();
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let port = server.server_addr().to_ip().unwrap().port();
        let served = data.clone();
        // A server that answers ranges ("bytes=S-E") with that part of the data.
        std::thread::spawn(move || {
            for request in server.incoming_requests() {
                let asked = request
                    .headers()
                    .iter()
                    .find(|h| h.field.equiv("Range"))
                    .map(|h| h.value.as_str().to_string())
                    .unwrap_or_default();
                let (start, last) = asked
                    .trim_start_matches("bytes=")
                    .split_once('-')
                    .map(|(s, e)| (s.parse::<usize>().unwrap(), e.parse::<usize>().unwrap()))
                    .unwrap();
                let range = format!("bytes {start}-{last}/{}", served.len());
                let response = Response::from_data(served[start..=last].to_vec())
                    .with_status_code(StatusCode(206))
                    .with_header(
                        Header::from_bytes(&b"Content-Range"[..], range.as_bytes()).unwrap(),
                    );
                let _ = request.respond(response);
            }
        });
        let mut stream = Resume {
            reach: Reach::Here,
            url: format!("http://127.0.0.1:{port}/song"),
            body: Box::new(Breaks(data[..40_000].to_vec())),
            at: 0,
            end: Some(data.len() as u64),
            tries: 0,
            picked_up_at: 0,
            cut_at: Arc::new(AtomicU64::new(u64::MAX)),
            silence: None,
        };
        let mut got = Vec::new();
        stream.read_to_end(&mut got).unwrap();
        assert!(
            got == data,
            "{} bytes, not the {} sent",
            got.len(),
            data.len()
        );
        assert_eq!(stream.tries, 1);
    }

    #[test]
    fn a_stream_that_cannot_be_picked_up_says_so_and_does_not_end_quietly() {
        // Its end is known and it stops short: an error, never an end. (The address cannot be reached, so it is not
        // picked up.)
        let mut stream = Resume {
            reach: Reach::Here,
            url: "https://127.0.0.1:9/never".into(),
            body: Box::new(Breaks(vec![1, 2, 3])),
            at: 0,
            end: Some(10),
            tries: PICK_UPS,
            picked_up_at: 0,
            cut_at: Arc::new(AtomicU64::new(u64::MAX)),
            silence: None,
        };
        let mut got = Vec::new();
        let said = stream.read_to_end(&mut got);
        assert_eq!(got, [1, 2, 3]);
        assert_eq!(said.unwrap_err().kind(), ErrorKind::ConnectionReset);

        // A body that ends quietly before its known end is an error too.
        let mut short = Resume {
            reach: Reach::Here,
            url: "https://127.0.0.1:9/never".into(),
            body: Box::new(&[1u8, 2][..]),
            at: 0,
            end: Some(4),
            tries: PICK_UPS,
            picked_up_at: 0,
            cut_at: Arc::new(AtomicU64::new(u64::MAX)),
            silence: None,
        };
        let mut got = Vec::new();
        assert_eq!(
            short.read_to_end(&mut got).unwrap_err().kind(),
            ErrorKind::UnexpectedEof
        );
        assert_eq!(got, [1, 2]);
    }

    /// A GET on this computer, read whole: the status and the body.
    fn get(port: u16, path: &str) -> (u16, String) {
        let (status, _, body) = get_asking(port, path, None);
        (status, body)
    }

    /// A GET with the `Range` the player sends, read whole: the status, the headers and the body.
    fn get_asking(port: u16, path: &str, range: Option<&str>) -> (u16, String, String) {
        use std::io::Write;
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        let range = range.map(|r| format!("Range: {r}\r\n")).unwrap_or_default();
        write!(stream, "GET {path} HTTP/1.1\r\nHost: x\r\n{range}Connection: close\r\n\r\n").unwrap();
        let mut text = Vec::new();
        stream.read_to_end(&mut text).unwrap();
        let text = String::from_utf8_lossy(&text).into_owned();
        let status = text.split_whitespace().nth(1).unwrap().parse().unwrap();
        let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
        (status, head.to_string(), body.to_string())
    }

    #[test]
    fn a_link_the_server_refuses_lets_go_of_the_add_on_s_answer() {
        let origin = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let origin_port = origin.server_addr().to_ip().unwrap().port();
        std::thread::spawn(move || {
            for request in origin.incoming_requests() {
                let refused = Response::from_string("\0\0expired").with_status_code(StatusCode(403));
                let _ = request.respond(refused);
            }
        });
        let folder = std::env::temp_dir().join(format!("stash-relay-forget-{}", std::process::id()));
        let library = Arc::new(Mutex::new(Library::open_in_memory().unwrap()));
        let relays = Arc::new(Relays::new(folder, &library.lock().unwrap()));
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let port = server.server_addr().to_ip().unwrap().port();
        let (served, shared) = (Arc::clone(&relays), Arc::clone(&library));
        std::thread::spawn(move || {
            for request in server.incoming_requests() {
                served.answer(Arc::clone(&shared), request, port);
            }
        });
        let forgotten = Arc::new(AtomicU64::new(0));
        let counted = Arc::clone(&forgotten);
        let forget: Forget = Arc::new(move || {
            counted.fetch_add(1, Ordering::SeqCst);
        });
        let located = Located {
            locator: format!("http://127.0.0.1:{origin_port}/song.flac"),
            tier: None,
            addon: None,
        };
        let handed = relays.link(port, None, located, Reach::Here, Some(forget));
        let path = handed
            .locator
            .strip_prefix(&format!("http://127.0.0.1:{port}"))
            .unwrap()
            .to_string();
        assert_eq!(get(port, &path).0, 403);
        assert_eq!(forgotten.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_dash_song_s_playlist_and_first_pieces_come_from_what_was_fetched_ahead() {
        const MPD: &str = r#"<MPD><Period><AdaptationSet><Representation id="F" bandwidth="1"><SegmentTemplate timescale="1" initialization="i/0.mp4" media="i/$Number$.mp4" startNumber="1"><SegmentTimeline><S d="4" r="9"/></SegmentTimeline></SegmentTemplate></Representation></AdaptationSet></Period></MPD>"#;
        let hits: Arc<Mutex<HashMap<String, usize>>> = Arc::default();
        let origin = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let origin_port = origin.server_addr().to_ip().unwrap().port();
        let counted = Arc::clone(&hits);
        std::thread::spawn(move || {
            for request in origin.incoming_requests() {
                let path = request.url().to_string();
                *counted.lock().unwrap().entry(path.clone()).or_insert(0) += 1;
                let (kind, body) = if path == "/m/song.mpd" {
                    ("application/dash+xml", MPD.to_string())
                } else {
                    // Sound starts with bytes that are not text.
                    ("audio/mp4", format!("\0\0PIECE{path}"))
                };
                let header = Header::from_bytes(&b"Content-Type"[..], kind.as_bytes()).unwrap();
                let _ = request.respond(Response::from_string(body).with_header(header));
            }
        });
        let folder = std::env::temp_dir().join(format!("stash-relay-early-{}", std::process::id()));
        let library = Arc::new(Mutex::new(Library::open_in_memory().unwrap()));
        let relays = Arc::new(Relays::new(folder, &library.lock().unwrap()));
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let port = server.server_addr().to_ip().unwrap().port();
        let (served, shared) = (Arc::clone(&relays), Arc::clone(&library));
        std::thread::spawn(move || {
            for request in server.incoming_requests() {
                served.answer(Arc::clone(&shared), request, port);
            }
        });
        let playlist = Url::parse(&format!("http://127.0.0.1:{origin_port}/m/song.mpd")).unwrap();
        relays.warm(&playlist, Reach::Here);
        let address = relays.origin_address_for(port, &playlist, Reach::Here, None);
        let path = address.strip_prefix(&format!("http://127.0.0.1:{port}")).unwrap();
        // The engine's first requests: the playlist, then the first piece, then the audio. Each is asked of the relay
        // twice (a seek back), and each of the origin once.
        // The player sends "Range: bytes=0-" with every request, and is answered with the part it is; a request with no
        // range is answered whole.
        for asked in [Some("bytes=0-"), None, Some("bytes=0-")] {
            let (status, _, text) = get_asking(port, path, asked);
            assert_eq!(status, 200);
            assert!(text.contains("SegmentTemplate"), "{text}");
            for n in 0..3 {
                let piece = format!("\0\0PIECE/m/i/{n}.mp4");
                let (status, head, text) =
                    get_asking(port, &path.replace("song.mpd", &format!("i/{n}.mp4")), asked);
                assert_eq!(text, piece);
                if asked.is_some() {
                    assert_eq!(status, 206);
                    let head = head.to_ascii_lowercase();
                    assert!(head.contains(&format!("content-range: bytes 0-{}/{}", piece.len() - 1, piece.len())), "{head}");
                    assert!(head.contains("accept-ranges: bytes"), "{head}");
                } else {
                    assert_eq!(status, 200);
                }
            }
        }
        // Past what was fetched ahead the origin is asked, as before.
        assert_eq!(
            get_asking(port, &path.replace("song.mpd", "i/3.mp4"), Some("bytes=0-")).2,
            "\0\0PIECE/m/i/3.mp4"
        );
        let hits = hits.lock().unwrap();
        for p in ["/m/song.mpd", "/m/i/0.mp4", "/m/i/1.mp4", "/m/i/2.mp4", "/m/i/3.mp4"] {
            assert_eq!(hits.get(p), Some(&1), "{p} was asked of the origin once");
        }
    }

    #[test]
    fn a_failing_song_lets_go_of_its_own_answer_and_not_another_song_s_on_the_same_server() {
        // One server for two songs: song A's pieces are refused, song B's are fine.
        let origin = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let origin_port = origin.server_addr().to_ip().unwrap().port();
        std::thread::spawn(move || {
            for request in origin.incoming_requests() {
                let status = if request.url().starts_with("/a/") { 403 } else { 200 };
                let answer = Response::from_string("\0\0piece").with_status_code(StatusCode(status));
                let _ = request.respond(answer);
            }
        });
        let folder = std::env::temp_dir().join(format!("stash-relay-two-{}", std::process::id()));
        let library = Arc::new(Mutex::new(Library::open_in_memory().unwrap()));
        let relays = Arc::new(Relays::new(folder, &library.lock().unwrap()));
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let port = server.server_addr().to_ip().unwrap().port();
        let (served, shared) = (Arc::clone(&relays), Arc::clone(&library));
        std::thread::spawn(move || {
            for request in server.incoming_requests() {
                served.answer(Arc::clone(&shared), request, port);
            }
        });
        let counter = |count: &Arc<AtomicU64>| -> Forget {
            let count = Arc::clone(count);
            Arc::new(move || {
                count.fetch_add(1, Ordering::SeqCst);
            })
        };
        let (forgot_a, forgot_b) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0)));
        let song_a = Url::parse(&format!("http://127.0.0.1:{origin_port}/a/piece.mp4")).unwrap();
        let song_b = Url::parse(&format!("http://127.0.0.1:{origin_port}/b/piece.mp4")).unwrap();
        let forget_a = counter(&forgot_a);
        let address_a = relays.origin_address_for(port, &song_a, Reach::Here, Some(Arc::clone(&forget_a)));
        let address_b = relays.origin_address_for(port, &song_b, Reach::Here, Some(counter(&forgot_b)));
        // Same server, yet an address for each answer.
        let token = |address: &str| address.split('/').nth(5).unwrap().to_string();
        assert_ne!(token(&address_a), token(&address_b));
        let on = |address: &str| address.strip_prefix(&format!("http://127.0.0.1:{port}")).unwrap().to_string();
        assert_eq!(get(port, &on(&address_a)).0, 403);
        assert_eq!((forgot_a.load(Ordering::SeqCst), forgot_b.load(Ordering::SeqCst)), (1, 0));
        assert_eq!(get(port, &on(&address_b)).0, 200);
        assert_eq!((forgot_a.load(Ordering::SeqCst), forgot_b.load(Ordering::SeqCst)), (1, 0));
        // The pieces of one answer share one address (a playlist names many pieces of one server).
        let again = relays.origin_address_for(port, &song_a, Reach::Here, Some(forget_a));
        assert_eq!(token(&again), token(&address_a));
    }
}
