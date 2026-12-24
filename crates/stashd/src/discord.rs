//! Discord status: while a song plays, the listener's Discord profile says "Listening to" and the song's title, on
//! the card's top line and in the short status, and the card shows the song, its artist, its album, its cover and
//! how far along it is, with a link to stashfm.app. Off until the listener switches it on (Settings › Scrobbling), and only
//! in a program that was given Stash's Discord application (`Core::with_discord`). There they can also choose how it
//! reads ([`Words`]): "Playing" instead of "Listening to", the artist or a title of their own instead of the song.
//!
//! The song is told to the Discord app running on this computer, over the pipe Discord opens for the programs beside
//! it: Stash signs in to nothing and sends Discord's servers nothing itself. Without Discord open nothing happens,
//! and it is looked for again every little while. A pause takes the song off the profile, as on the phone.

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use stash_core::Library;
use stash_core::player::{Player, PlayerState, QueueItem};

/// The setting that switches it on ("1").
pub(crate) const SETTING: &str = "discord.status";
/// How it reads (see [`Words`]): "playing" or nothing, "artist" or "title" or nothing, and the listener's own title.
const VERB: &str = "discord.verb";
const SHOWS: &str = "discord.shows";
const TITLE: &str = "discord.title";
/// How often the player is looked at.
const LOOK: Duration = Duration::from_secs(1);
/// Discord takes five changes in twenty seconds: one at most this often, the newest.
const GAP: Duration = Duration::from_secs(4);
/// How long Discord is left alone when it is not there (not open, or it closed the pipe).
const AWAY: Duration = Duration::from_secs(15);
/// How long Discord has to answer.
const ANSWER: Duration = Duration::from_secs(5);
/// A song is told again when where it started moved by more than this (a seek).
const MOVED_MS: i64 = 2_000;
/// Discord's own bounds: a line is 2 to 128 characters, a picture's address at most 256.
const LINE_MIN: usize = 2;
const LINE_MAX: usize = 128;
const ADDRESS_MAX: usize = 256;
/// The longest answer read (the first one carries the listener's profile and Discord's settings).
const FRAME_MAX: usize = 1 << 20;
/// How many pipes Discord may have opened (one for each Discord running: stable, PTB, Canary).
const PIPES: u32 = 10;

/// The picture of a song that has no cover Discord can open: Stash's own mark.
const MARK: &str = "https://play.stashfm.app/icons/icon-512.png";
/// What the mark on a cover's corner says, and how the card's third line ends: with the title on the card's top
/// line, these are where the card says the song is played in Stash.
const MARK_WORDS: &str = "Stash";
const ON_STASH: &str = "on Stash";
/// Where the card's button leads, and what the button says.
const SITE: &str = "https://stashfm.app";
const SITE_WORDS: &str = "Listen on Stash";
/// The two kinds of activity a listener can choose from. Discord takes two more over the pipe (watching, competing),
/// and no custom status (4): that one belongs to the account's own settings.
const PLAYING: u8 = 0;
const LISTENING: u8 = 2;

const HANDSHAKE: u32 = 0;
const FRAME: u32 = 1;
const CLOSE: u32 = 2;

/// Whether the listener switched it on.
pub(crate) fn on(library: &Library) -> bool {
    library.setting(SETTING).ok().flatten().as_deref() == Some("1")
}

/// What Settings shows: whether this program can tell Discord at all, the switch, and how it reads.
pub(crate) fn settings(library: &Library, available: bool) -> Value {
    json!({ "available": available, "on": on(library), "words": Words::of(library).json() })
}

/// Whether Discord is told what plays: switched on, and Stash not running on "My own music files" alone. That mode never goes
/// online, and Settings leaves the switch out of it, so the switch is as good as off there. It counts again after.
fn tells(library: &Library) -> bool {
    on(library) && library.setting(crate::serve::MODE_SETTING).ok().flatten().as_deref() != Some("local")
}

/// Stash's own Discord application, the name a profile shows above the song ("Stash"). An application's id is no
/// secret: Discord shows it to anyone.
pub const STASH: &str = "1532188030285385869";

/// The application id as Discord gives it (only digits), or none.
pub fn app_id(given: Option<&str>) -> Option<String> {
    let id = given?.trim();
    ((15..=22).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit())).then(|| id.to_string())
}

/// What a profile's short status says after "Listening to" or "Playing".
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Shows {
    #[default]
    Song,
    Artist,
    /// The card's top line: the listener's own title, or the song's without one.
    Title,
}

impl Shows {
    fn named(name: Option<&str>) -> Self {
        match name {
            Some("artist") => Shows::Artist,
            Some("title") => Shows::Title,
            _ => Shows::Song,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Shows::Song => "song",
            Shows::Artist => "artist",
            Shows::Title => "title",
        }
    }
}

/// How the status reads, as the listener chose it. Left alone: "Listening to" and the song.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Words {
    /// "Playing" instead of "Listening to".
    playing: bool,
    shows: Shows,
    /// The card's top line in the listener's own words, instead of the song's title.
    title: Option<String>,
}

impl Words {
    pub(crate) fn of(library: &Library) -> Self {
        let kept = |name| library.setting(name).ok().flatten();
        Words {
            playing: kept(VERB).as_deref() == Some("playing"),
            shows: Shows::named(kept(SHOWS).as_deref()),
            title: kept(TITLE).as_deref().and_then(own_title),
        }
    }

    /// What Settings sends: whatever it does not say is as if never chosen.
    pub(crate) fn from_json(body: &Value) -> Self {
        Words {
            playing: body["playing"].as_bool().unwrap_or(false),
            shows: Shows::named(body["shows"].as_str()),
            title: body["title"].as_str().and_then(own_title),
        }
    }

    pub(crate) fn json(&self) -> Value {
        json!({ "playing": self.playing, "shows": self.shows.name(), "title": self.title.as_deref().unwrap_or("") })
    }

    pub(crate) fn keep(&self, library: &mut Library) -> stash_core::Result<()> {
        library.set_setting(VERB, if self.playing { "playing" } else { "" })?;
        library.set_setting(SHOWS, self.shows.name())?;
        library.set_setting(TITLE, self.title.as_deref().unwrap_or(""))
    }
}

/// A title as it is kept: on one line, no longer than Discord takes, or none.
fn own_title(words: &str) -> Option<String> {
    let title: String = words.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(LINE_MAX).collect();
    let title = title.trim_end();
    (!title.is_empty()).then(|| title.to_string())
}

/// What a profile shows of a song.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Song {
    /// Which song this is: its place in the queue, its words and its length (a length found once it opens is news).
    key: String,
    title: String,
    artist: String,
    album: Option<String>,
    art: Option<String>,
    /// When it began, had it played from its start without a stop (Unix time, ms).
    started_ms: i64,
    length_ms: Option<u64>,
    /// How it is said.
    words: Words,
}

/// What the profile should show now.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Want {
    Song(Song),
    /// No song: paused, stopped, or switched off.
    Nothing,
    /// What it shows already: the next song is being asked for.
    Same,
}

/// What of the player says what to show.
pub(crate) struct Playing<'a> {
    /// "idle", "loading", "playing" or "paused".
    status: &'a str,
    position_ms: u64,
    /// The length as it turned out once the track opened (0 until then).
    duration_ms: u64,
    track: Option<&'a QueueItem>,
}

impl<'a> From<&'a PlayerState> for Playing<'a> {
    fn from(state: &'a PlayerState) -> Self {
        Playing {
            status: state.status,
            position_ms: state.position_ms,
            duration_ms: state.duration_ms,
            track: state.track.as_ref(),
        }
    }
}

/// What the profile should show for the player as it is at `now_ms` (Unix time), said in the listener's `words`.
pub(crate) fn want(state: &Playing, words: &Words, now_ms: i64) -> Want {
    let Some(track) = state.track else {
        return Want::Nothing;
    };
    match state.status {
        "playing" => {}
        "loading" => return Want::Same,
        _ => return Want::Nothing,
    }
    let title = track.title.trim();
    if title.is_empty() {
        return Want::Nothing;
    }
    let length_ms = Some(state.duration_ms)
        .filter(|ms| *ms > 0)
        .or(track.duration_ms.filter(|ms| *ms > 0));
    let given = |s: &Option<String>| s.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    Want::Song(Song {
        key: format!("{}|{}|{}|{}", track.qid, track.title, track.artist, length_ms.unwrap_or(0)),
        title: title.to_string(),
        artist: track.artist.trim().to_string(),
        album: given(&track.album),
        // Discord fetches the picture itself: only an address anyone can open, and one it takes.
        art: given(&track.art).filter(|a| a.starts_with("https://") && a.len() <= ADDRESS_MAX),
        started_ms: now_ms - state.position_ms as i64,
        length_ms,
        words: words.clone(),
    })
}

/// A line as Discord takes it: at least two characters (short ones are filled out with spaces it does not show),
/// at most 128.
fn line(words: &str) -> String {
    let mut line: String = if words.chars().count() > LINE_MAX {
        words.chars().take(LINE_MAX - 1).chain(std::iter::once('…')).collect()
    } else {
        words.to_string()
    };
    while line.chars().count() < LINE_MIN {
        line.push('\u{200B}');
    }
    line
}

/// The card's third line: the album and "on Stash" ("Sublime · on Stash"), or "on Stash" alone. A long album's name
/// is cut, never "on Stash".
fn third_line(album: Option<&str>) -> String {
    let Some(album) = album else {
        return ON_STASH.to_string();
    };
    let tail = format!(" · {ON_STASH}");
    let room = LINE_MAX - tail.chars().count();
    if album.chars().count() > room {
        let cut: String = album.chars().take(room - 1).collect();
        format!("{cut}…{tail}")
    } else {
        format!("{album}{tail}")
    }
}

/// The song as Discord's "activity": listening (2), the title, the artist under it, the cover (Stash's mark without
/// one) with the album's name, and when it began and ends, from which Discord draws the bar. The card's top line and
/// the profile's short status say the title ("Listening to Santeria"): the title is given as the activity's name,
/// where Discord would put the application's ("Listening to Stash"). Stash is named on the third line, after the
/// album ("Sublime · on Stash"), and by its mark on the cover's corner. A button leads to stashfm.app.
///
/// That is how it reads until the listener chooses otherwise ([`Words`]): the first word is the activity's type, their
/// own title takes the name's place, and the status takes the line they chose: the name (0), the artist (1, the
/// "state") or the song (2, the "details"). A song without an artist has none to show there: it shows the song.
pub(crate) fn activity(song: &Song) -> Value {
    let words = &song.words;
    let status = match words.shows {
        Shows::Title => 0,
        Shows::Artist if !song.artist.is_empty() => 1,
        Shows::Artist | Shows::Song => 2,
    };
    let mut activity = json!({
        "type": if words.playing { PLAYING } else { LISTENING },
        "name": line(words.title.as_deref().unwrap_or(&song.title)),
        "status_display_type": status,
        "details": line(&song.title),
        "timestamps": { "start": song.started_ms },
        "assets": {
            "large_image": song.art.as_deref().unwrap_or(MARK),
            "large_text": third_line(song.album.as_deref()),
        },
        "buttons": [{ "label": SITE_WORDS, "url": SITE }],
    });
    if !song.artist.is_empty() {
        activity["state"] = json!(line(&song.artist));
    }
    if let Some(length) = song.length_ms {
        activity["timestamps"]["end"] = json!(song.started_ms + length as i64);
    }
    // On a cover, Stash's mark in the corner; without a cover the mark is the picture itself.
    if song.art.is_some() {
        activity["assets"]["small_image"] = json!(MARK);
        activity["assets"]["small_text"] = json!(MARK_WORDS);
    }
    activity
}

/// The same song said the old way, for a Discord that refuses the newer words: no name of its own, no line chosen
/// for the status and no button. The card's lines are the same; its top line and the status say "Listening to Stash".
pub(crate) fn plain(activity: &Value) -> Value {
    let mut plain = activity.clone();
    if let Some(words) = plain.as_object_mut() {
        words.remove("name");
        words.remove("status_display_type");
        words.remove("buttons");
    }
    plain
}

/// What is said to Discord next, and when: at most one change every `GAP`, the newest.
#[derive(Default)]
pub(crate) struct Teller {
    /// The song Discord shows (its key, how it was said and when it began), as far as Stash knows.
    shown: Option<(String, Words, i64)>,
    said_at: Option<Instant>,
}

impl Teller {
    /// Whether `want` is news to Discord that may be said at `now`.
    pub(crate) fn due(&self, want: &Want, now: Instant) -> bool {
        let news = match (want, &self.shown) {
            (Want::Same, _) | (Want::Nothing, None) => false,
            (Want::Nothing, Some(_)) | (Want::Song(_), None) => true,
            (Want::Song(song), Some((key, words, started))) => {
                *key != song.key || *words != song.words || (song.started_ms - started).abs() > MOVED_MS
            }
        };
        news && self.said_at.is_none_or(|at| now.duration_since(at) >= GAP)
    }

    /// `want` was said at `now`.
    pub(crate) fn said(&mut self, want: &Want, now: Instant) {
        match want {
            Want::Song(song) => self.shown = Some((song.key.clone(), song.words.clone(), song.started_ms)),
            Want::Nothing => self.shown = None,
            Want::Same => return,
        }
        self.said_at = Some(now);
    }

    /// Discord went away: it shows nothing of Stash's any more.
    pub(crate) fn gone(&mut self) {
        self.shown = None;
    }
}

/// One message as it goes over the pipe: what it is, how long it is (both four bytes, low byte first), then JSON.
pub(crate) fn frame(op: u32, body: &Value) -> Vec<u8> {
    let body = body.to_string().into_bytes();
    let mut out = Vec::with_capacity(8 + body.len());
    out.extend_from_slice(&op.to_le_bytes());
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&body);
    out
}

/// The pipe to Discord: what is written goes at once; what is read is waited for only so long.
pub(crate) trait Pipe {
    fn send(&mut self, bytes: &[u8]) -> io::Result<()>;
    fn read(&mut self, buf: &mut [u8], within: Duration) -> io::Result<()>;
}

fn read_frame(pipe: &mut dyn Pipe, within: Duration) -> io::Result<(u32, Value)> {
    let mut head = [0u8; 8];
    pipe.read(&mut head, within)?;
    let op = u32::from_le_bytes([head[0], head[1], head[2], head[3]]);
    let len = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
    if len > FRAME_MAX {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "Discord's answer is too long"));
    }
    let mut body = vec![0u8; len];
    pipe.read(&mut body, within)?;
    let body = serde_json::from_slice(&body).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    Ok((op, body))
}

fn refused(why: &Value) -> io::Error {
    let said = why["message"].as_str().or(why["data"]["message"].as_str()).unwrap_or("no reason given");
    io::Error::other(format!("Discord refused: {said}"))
}

/// Says who Stash is (`app`, its Discord application) and waits for Discord to be ready.
pub(crate) fn greet(pipe: &mut dyn Pipe, app: &str) -> io::Result<()> {
    pipe.send(&frame(HANDSHAKE, &json!({ "v": 1, "client_id": app })))?;
    match read_frame(pipe, ANSWER)? {
        (FRAME, said) if said["evt"] == "READY" => Ok(()),
        (_, said) => Err(refused(&said)),
    }
}

/// Sets what the profile shows (`None`: nothing), and waits for Discord's answer to it. An answer that says no is
/// given back as `Ok(false)`: the pipe is fine, and saying the same again would be refused again.
pub(crate) fn show(pipe: &mut dyn Pipe, activity: Option<&Value>, nonce: u64) -> io::Result<bool> {
    let nonce = nonce.to_string();
    let mut args = json!({ "pid": std::process::id() });
    if let Some(activity) = activity {
        args["activity"] = activity.clone();
    }
    pipe.send(&frame(FRAME, &json!({ "cmd": "SET_ACTIVITY", "args": args, "nonce": nonce })))?;
    // Discord may say other things in between (none are asked for): they are passed over, a few at most.
    for _ in 0..8 {
        match read_frame(pipe, ANSWER)? {
            (CLOSE, said) => return Err(refused(&said)),
            (FRAME, said) if said["nonce"] == nonce.as_str() => return Ok(said["evt"] != "ERROR"),
            _ => {}
        }
    }
    Err(io::Error::other("Discord did not answer"))
}

#[cfg(windows)]
mod pipe {
    use std::ffi::c_void;
    use std::fs::{File, OpenOptions};
    use std::io::{self, Read, Write};
    use std::os::windows::io::AsRawHandle;
    use std::time::{Duration, Instant};

    unsafe extern "system" {
        fn PeekNamedPipe(pipe: *mut c_void, buffer: *mut c_void, size: u32, read: *mut u32, waiting: *mut u32, left: *mut u32) -> i32;
    }

    pub(super) struct Open(File);

    pub(super) fn open(n: u32) -> io::Result<Open> {
        OpenOptions::new().read(true).write(true).open(format!(r"\\.\pipe\discord-ipc-{n}")).map(Open)
    }

    impl super::Pipe for Open {
        fn send(&mut self, bytes: &[u8]) -> io::Result<()> {
            self.0.write_all(bytes)
        }

        // A read of a pipe waits for ever, and a write waits behind it: the pipe is asked how much waits, and read
        // only once all of it is there.
        fn read(&mut self, buf: &mut [u8], within: Duration) -> io::Result<()> {
            let until = Instant::now() + within;
            loop {
                let mut waiting = 0u32;
                // SAFETY: the handle is this open file's, and the only pointer given is to `waiting`, which lives
                // through the call; no buffer is given, so nothing else is written.
                let ok = unsafe {
                    PeekNamedPipe(self.0.as_raw_handle().cast(), std::ptr::null_mut(), 0, std::ptr::null_mut(), &mut waiting, std::ptr::null_mut())
                };
                if ok == 0 {
                    return Err(io::Error::last_os_error());
                }
                if waiting as usize >= buf.len() {
                    return self.0.read_exact(buf);
                }
                if Instant::now() >= until {
                    return Err(io::Error::new(io::ErrorKind::TimedOut, "Discord did not answer"));
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

#[cfg(unix)]
mod pipe {
    use std::io::{self, Read, Write};
    use std::os::unix::net::UnixStream;
    use std::path::PathBuf;
    use std::time::Duration;

    pub(super) struct Open(UnixStream);

    /// Where Discord puts its socket: the first of these folders the system names, and inside it the folders of the
    /// Discord packaged as a Flatpak or a Snap.
    fn folders() -> Vec<PathBuf> {
        let base = ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"]
            .iter()
            .find_map(|name| std::env::var_os(name).filter(|v| !v.is_empty()))
            .map_or_else(|| PathBuf::from("/tmp"), PathBuf::from);
        vec![base.clone(), base.join("app/com.discordapp.Discord"), base.join("snap.discord")]
    }

    pub(super) fn open(n: u32) -> io::Result<Open> {
        let mut last = io::Error::from(io::ErrorKind::NotFound);
        for folder in folders() {
            match UnixStream::connect(folder.join(format!("discord-ipc-{n}"))) {
                Ok(stream) => return Ok(Open(stream)),
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    impl super::Pipe for Open {
        fn send(&mut self, bytes: &[u8]) -> io::Result<()> {
            self.0.write_all(bytes)
        }

        fn read(&mut self, buf: &mut [u8], within: Duration) -> io::Result<()> {
            self.0.set_read_timeout(Some(within))?;
            self.0.read_exact(buf)
        }
    }
}

/// The first Discord that takes Stash, greeted.
fn find(app: &str) -> io::Result<pipe::Open> {
    let mut last = io::Error::from(io::ErrorKind::NotFound);
    for n in 0..PIPES {
        match pipe::open(n) {
            Ok(mut open) => match greet(&mut open, app) {
                Ok(()) => return Ok(open),
                Err(e) => last = e,
            },
            // No Discord there is the usual case; any other trouble is worth keeping.
            Err(e) if e.kind() != io::ErrorKind::NotFound => last = e,
            Err(_) => {}
        }
    }
    Err(last)
}

/// Follows the player until `stop`, about once a second: a song that plays is shown, a pause takes it away, and
/// while the switch is off, or Stash runs on "My own music files", Discord is not spoken to at all.
pub(crate) fn follow(library: &std::sync::Mutex<Library>, player: &Player, app: &str, stop: &AtomicBool) {
    let mut open: Option<pipe::Open> = None;
    let mut teller = Teller::default();
    let mut away_until: Option<Instant> = None;
    let mut nonce = 0u64;
    // Whether this Discord refused the newer words (see `plain`): asked again with each Discord that is found.
    let mut old_words = false;
    // One trouble is said once, not every time Discord is looked for.
    let mut troubled = String::new();
    let mut trouble = |what: String| {
        if what != troubled {
            eprintln!("Discord status: {what}");
            troubled = what;
        }
    };
    while !stop.load(Ordering::Relaxed) {
        std::thread::sleep(LOOK);
        // Switched off: the pipe is closed, which takes Stash off the profile by itself, and Discord is not looked
        // for until the switch is on again.
        let words = {
            let library = library.lock().unwrap();
            tells(&library).then(|| Words::of(&library))
        };
        let Some(words) = words else {
            open = None;
            teller.gone();
            continue;
        };
        let want = want(&Playing::from(&player.state()), &words, unix_ms());
        let now = Instant::now();
        if teller.due(&want, now) {
            if open.is_none() && away_until.is_none_or(|until| now >= until) {
                match find(app) {
                    Ok(found) => {
                        open = Some(found);
                        old_words = false;
                    }
                    Err(e) => {
                        // Not open is no trouble; anything else is said.
                        if e.kind() != io::ErrorKind::NotFound {
                            trouble(format!("{e}"));
                        }
                        away_until = Some(now + AWAY);
                    }
                }
            }
            match open.as_mut() {
                Some(pipe) => {
                    let activity = match &want {
                        Want::Song(song) if old_words => Some(plain(&activity(song))),
                        Want::Song(song) => Some(activity(song)),
                        _ => None,
                    };
                    nonce += 1;
                    let mut shown = show(pipe, activity.as_ref(), nonce);
                    // A Discord that does not know the newer words refuses the whole song: it is said the old way,
                    // now and from here on.
                    if let (Ok(false), Some(activity), false) = (&shown, &activity, old_words) {
                        old_words = true;
                        nonce += 1;
                        shown = show(pipe, Some(&plain(activity)), nonce);
                    }
                    match shown {
                        Ok(taken) => {
                            if !taken {
                                trouble("Discord did not take the song".into());
                            }
                            teller.said(&want, now);
                        }
                        Err(e) => {
                            trouble(format!("{e}"));
                            open = None;
                            teller.gone();
                            away_until = Some(now + AWAY);
                        }
                    }
                }
                // Without Discord nothing is shown: there is nothing to take away.
                None => {
                    if want == Want::Nothing {
                        teller.gone();
                    }
                }
            }
        }
    }
}

fn unix_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use super::*;

    fn santeria() -> QueueItem {
        QueueItem {
            id: None,
            title: "Santeria".into(),
            artist: "Sublime".into(),
            album: Some("Sublime".into()),
            addon: None,
            art: Some("https://covers.example/santeria.jpg".into()),
            duration_ms: Some(199_000),
            qid: 7,
            locator: String::new(),
        }
    }

    fn playing<'a>(track: &'a QueueItem, status: &'a str, position_ms: u64) -> Playing<'a> {
        Playing { status, position_ms, duration_ms: 200_000, track: Some(track) }
    }

    fn song(state: &Playing, now_ms: i64) -> Song {
        match want(state, &Words::default(), now_ms) {
            Want::Song(song) => song,
            other => panic!("no song: {other:?}"),
        }
    }

    #[test]
    fn my_own_music_files_is_as_good_as_switched_off() {
        let mut library = Library::open_in_memory().unwrap();
        assert!(!tells(&library), "off until switched on");
        library.set_setting(SETTING, "1").unwrap();
        assert!(tells(&library), "a Stash that was never asked how it runs");
        library.set_setting(crate::serve::MODE_SETTING, "local").unwrap();
        assert!(!tells(&library));
        // The switch stays where the listener left it, for when streaming is back.
        assert!(on(&library));
        library.set_setting(crate::serve::MODE_SETTING, "everything").unwrap();
        assert!(tells(&library));
    }

    #[test]
    fn a_song_that_plays_is_shown_with_where_it_began_and_ends() {
        let song = song(&playing(&santeria(), "playing", 30_000), 1_000_000);
        assert_eq!(song.started_ms, 970_000);
        assert_eq!(
            activity(&song),
            json!({
                "type": 2,
                "name": "Santeria",
                "status_display_type": 2,
                "details": "Santeria",
                "state": "Sublime",
                "timestamps": { "start": 970_000, "end": 1_170_000 },
                "assets": {
                    "large_image": "https://covers.example/santeria.jpg",
                    "large_text": "Sublime · on Stash",
                    "small_image": MARK,
                    "small_text": "Stash",
                },
                "buttons": [{ "label": "Listen on Stash", "url": "https://stashfm.app" }],
            })
        );
    }

    #[test]
    fn the_listener_chooses_how_it_reads() {
        let track = santeria();
        let said = |words: Words| match want(&playing(&track, "playing", 0), &words, 0) {
            Want::Song(song) => activity(&song),
            other => panic!("no song: {other:?}"),
        };
        let usual = said(Words::default());

        let mut verb = usual.clone();
        verb["type"] = json!(0);
        assert_eq!(said(Words { playing: true, ..Words::default() }), verb, "the first word is all that changes");

        let mut own = usual.clone();
        own["name"] = json!("my records");
        assert_eq!(said(Words { title: Some("my records".into()), ..Words::default() }), own, "the song's own lines stay");

        assert_eq!(said(Words { shows: Shows::Title, ..Words::default() })["status_display_type"], 0);
        assert_eq!(said(Words { shows: Shows::Artist, ..Words::default() })["status_display_type"], 1);
        // An artist nobody knows can't be shown: the song is.
        let nameless = QueueItem { artist: " ".into(), ..santeria() };
        let Want::Song(song) = want(&playing(&nameless, "playing", 0), &Words { shows: Shows::Artist, ..Words::default() }, 0) else {
            panic!("no song");
        };
        assert_eq!(activity(&song)["status_display_type"], 2);
    }

    #[test]
    fn how_it_reads_is_kept_and_a_title_is_one_line_discord_takes() {
        let mut library = Library::open_in_memory().unwrap();
        assert_eq!(Words::of(&library), Words::default());
        let chosen = json!({ "playing": true, "shows": "artist", "title": "  my\n records " });
        Words::from_json(&chosen).keep(&mut library).unwrap();
        assert_eq!(Words::of(&library).json(), json!({ "playing": true, "shows": "artist", "title": "my records" }));

        assert_eq!(own_title(" \n "), None);
        assert_eq!(own_title(&"é".repeat(300)).unwrap().chars().count(), 128);

        // What is not said is as if never chosen.
        Words::from_json(&json!({})).keep(&mut library).unwrap();
        assert_eq!(Words::of(&library), Words::default());
    }

    #[test]
    fn a_discord_that_refuses_the_newer_words_is_told_the_song_the_old_way() {
        let song = song(&playing(&santeria(), "playing", 30_000), 1_000_000);
        assert_eq!(
            plain(&activity(&song)),
            json!({
                "type": 2,
                "details": "Santeria",
                "state": "Sublime",
                "timestamps": { "start": 970_000, "end": 1_170_000 },
                "assets": {
                    "large_image": "https://covers.example/santeria.jpg",
                    "large_text": "Sublime · on Stash",
                    "small_image": MARK,
                    "small_text": "Stash",
                },
            })
        );
    }

    #[test]
    fn a_pause_or_a_stop_shows_nothing_and_a_song_being_asked_for_changes_nothing() {
        let track = santeria();
        assert_eq!(want(&playing(&track, "paused", 30_000), &Words::default(), 0), Want::Nothing);
        assert_eq!(want(&playing(&track, "idle", 0), &Words::default(), 0), Want::Nothing);
        assert_eq!(want(&playing(&track, "loading", 0), &Words::default(), 0), Want::Same);
        assert_eq!(want(&Playing { status: "playing", position_ms: 0, duration_ms: 0, track: None }, &Words::default(), 0), Want::Nothing);
    }

    #[test]
    fn what_discord_would_not_take_is_left_out_or_fitted() {
        let unknown = |track: &QueueItem, now_ms: i64| {
            activity(&song(&Playing { status: "playing", position_ms: 0, duration_ms: 0, track: Some(track) }, now_ms))
        };
        let mut track = santeria();
        track.title = "X".into();
        track.artist = String::new();
        track.album = Some("  ".into());
        track.art = Some("/api/art/12".into()); // a cover only this computer can open
        track.duration_ms = None;
        let shown = unknown(&track, 5_000);
        assert_eq!(shown["details"], "X\u{200B}");
        assert_eq!(shown["name"], "X\u{200B}");
        assert!(shown.get("state").is_none());
        // No cover Discord can open, and no album: Stash's mark as the picture, and "on Stash" alone.
        assert_eq!(shown["assets"], json!({ "large_image": MARK, "large_text": "on Stash" }));
        assert_eq!(shown["timestamps"], json!({ "start": 5_000 }));

        track.title = "é".repeat(300);
        track.art = Some(format!("https://covers.example/{}", "a".repeat(300)));
        let shown = unknown(&track, 0);
        let details = shown["details"].as_str().unwrap();
        assert_eq!(details.chars().count(), 128);
        assert!(details.ends_with('…'));
        assert_eq!(shown["assets"]["large_image"], MARK);

        // A long album's name is cut; "on Stash" stays.
        track.album = Some("a".repeat(300));
        let third = unknown(&track, 0)["assets"]["large_text"].as_str().unwrap().to_string();
        assert_eq!(third.chars().count(), 128);
        assert!(third.ends_with("… · on Stash"));

        // A cover over plain http is not one Discord is sent to.
        track.art = Some("http://covers.example/a.jpg".into());
        assert_eq!(unknown(&track, 0)["assets"]["large_image"], MARK);
    }

    #[test]
    fn discord_is_told_news_only_and_not_more_often_than_it_takes() {
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let mut teller = Teller::default();
        let track = santeria();
        let first = want(&playing(&track, "playing", 0), &Words::default(), 100_000);
        // Nothing shown, nothing to take away; a song is news.
        assert!(!teller.due(&Want::Nothing, at(0)));
        assert!(teller.due(&first, at(0)));
        teller.said(&first, at(0));
        // The same song a second on (its start has not moved) is no news.
        assert!(!teller.due(&want(&playing(&track, "playing", 1_000), &Words::default(), 101_000), at(1)));
        // A seek is, once the gap is over.
        let sought = want(&playing(&track, "playing", 90_000), &Words::default(), 102_000);
        assert!(!teller.due(&sought, at(2)));
        assert!(teller.due(&sought, at(4)));
        teller.said(&sought, at(4));
        // The next song being asked for changes nothing; a pause takes the song away.
        assert!(!teller.due(&Want::Same, at(60)));
        assert!(teller.due(&Want::Nothing, at(60)));
        teller.said(&Want::Nothing, at(60));
        assert!(!teller.due(&Want::Nothing, at(120)));
        // Another place in the queue is another song, though the words are the same.
        teller.said(&first, at(200));
        let again = QueueItem { qid: 8, ..santeria() };
        assert!(teller.due(&want(&playing(&again, "playing", 0), &Words::default(), 100_000), at(300)));
        // Said another way, the song already playing is news too.
        teller.said(&first, at(310));
        let other = Words { playing: true, ..Words::default() };
        assert!(!teller.due(&first, at(320)));
        assert!(teller.due(&want(&playing(&track, "playing", 0), &other, 100_000), at(320)));
        // Discord went away: what plays is news to it when it is back.
        teller.gone();
        assert!(teller.due(&first, at(321)));
    }

    /// A pipe that answers from a script and keeps what was sent.
    #[derive(Default)]
    struct Scripted {
        sent: Vec<(u32, Value)>,
        answers: VecDeque<u8>,
    }

    impl Scripted {
        fn answers(mut self, op: u32, body: Value) -> Self {
            self.answers.extend(frame(op, &body));
            self
        }
    }

    impl Pipe for Scripted {
        fn send(&mut self, bytes: &[u8]) -> io::Result<()> {
            let len = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
            assert_eq!(bytes.len(), 8 + len, "the length said is the length sent");
            self.sent.push((u32::from_le_bytes(bytes[..4].try_into().unwrap()), serde_json::from_slice(&bytes[8..]).unwrap()));
            Ok(())
        }

        fn read(&mut self, buf: &mut [u8], _: Duration) -> io::Result<()> {
            if self.answers.len() < buf.len() {
                return Err(io::Error::new(io::ErrorKind::TimedOut, "Discord did not answer"));
            }
            for b in buf.iter_mut() {
                *b = self.answers.pop_front().unwrap();
            }
            Ok(())
        }
    }

    #[test]
    fn the_frame_is_its_kind_its_length_and_json_low_byte_first() {
        let bytes = frame(1, &json!({ "a": "é" }));
        assert_eq!(&bytes[..8], &[1, 0, 0, 0, 10, 0, 0, 0]);
        assert_eq!(&bytes[8..], "{\"a\":\"é\"}".as_bytes());
    }

    #[test]
    fn stash_says_who_it_is_and_waits_for_ready() {
        let mut pipe = Scripted::default().answers(FRAME, json!({ "cmd": "DISPATCH", "evt": "READY", "data": { "v": 1 } }));
        greet(&mut pipe, "123456789012345678").unwrap();
        assert_eq!(pipe.sent, [(HANDSHAKE, json!({ "v": 1, "client_id": "123456789012345678" }))]);

        // An application Discord does not know: it closes, with its reason.
        let mut pipe = Scripted::default().answers(CLOSE, json!({ "code": 4000, "message": "Invalid Client ID" }));
        assert_eq!(greet(&mut pipe, "1").unwrap_err().to_string(), "Discord refused: Invalid Client ID");
        // No answer at all.
        assert_eq!(greet(&mut Scripted::default(), "1").unwrap_err().kind(), io::ErrorKind::TimedOut);
    }

    #[test]
    fn a_song_is_set_and_taken_away_and_the_answer_to_it_is_waited_for() {
        let shown = activity(&song(&playing(&santeria(), "playing", 0), 0));
        let mut pipe = Scripted::default()
            .answers(FRAME, json!({ "cmd": "DISPATCH", "evt": "SOMETHING_ELSE" }))
            .answers(FRAME, json!({ "cmd": "SET_ACTIVITY", "nonce": "1", "evt": null, "data": {} }));
        assert!(show(&mut pipe, Some(&shown), 1).unwrap());
        let (op, said) = &pipe.sent[0];
        assert_eq!(*op, FRAME);
        assert_eq!(said["cmd"], "SET_ACTIVITY");
        assert_eq!(said["nonce"], "1");
        assert_eq!(said["args"]["pid"], std::process::id());
        assert_eq!(said["args"]["activity"], shown);

        // Nothing to show: no activity is named at all.
        let mut pipe = Scripted::default().answers(FRAME, json!({ "cmd": "SET_ACTIVITY", "nonce": "2", "evt": null }));
        assert!(show(&mut pipe, None, 2).unwrap());
        assert!(pipe.sent[0].1["args"].get("activity").is_none());

        // Discord says no to it: the pipe is fine, the song was not taken.
        let mut pipe = Scripted::default().answers(FRAME, json!({ "cmd": "SET_ACTIVITY", "nonce": "3", "evt": "ERROR", "data": { "message": "bad" } }));
        assert!(!show(&mut pipe, Some(&shown), 3).unwrap());
        // Discord closes, or says nothing: the pipe is no good.
        let mut pipe = Scripted::default().answers(CLOSE, json!({ "code": 1000, "message": "bye" }));
        assert!(show(&mut pipe, None, 4).is_err());
        assert!(show(&mut Scripted::default(), None, 5).is_err());
    }

    #[test]
    fn only_an_id_as_discord_gives_it_is_an_application() {
        assert_eq!(app_id(Some(" 123456789012345678 ")).as_deref(), Some("123456789012345678"));
        assert_eq!(app_id(Some("")), None);
        assert_eq!(app_id(Some("12345")), None);
        assert_eq!(app_id(Some("12345678901234567x")), None);
        assert_eq!(app_id(None), None);
        assert_eq!(app_id(Some(STASH)).as_deref(), Some(STASH));
    }
}
