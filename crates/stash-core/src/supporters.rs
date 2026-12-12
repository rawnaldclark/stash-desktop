//! The Ko-fi supporters Home's ticker tape shows: read from Stash's tip jar Worker, as the web player's own Worker does
//! (`worker/support.ts` there: `GET` the tip jar's root, no key, no parameters), then cleaned the same way and kept in
//! memory for ten minutes (the web's edge cache time). Network only; a failure is an error, never kept, so the next ask
//! tries again. The window falls back to the early supporters it carries when this fails.
//!
//! The tip jar's address is never in the source (the repository is public): the caller names it, and stashd takes the
//! one Stash is built with (`STASH_TIPJAR_URL`, the supporter claim's).

use std::net::Ipv4Addr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::{Host, Url};

/// How long an answer is kept, as the web's edge cache keeps it.
pub const FRESH: Duration = Duration::from_secs(600);
/// The most supporters kept, and the longest name and message (as the web).
pub const MOST: usize = 500;
const MAX_NAME: usize = 40;
const MAX_MESSAGE: usize = 280;
const MAX_AMOUNT: u64 = 100_000;
/// The longest an ask waits, and the most of an answer that is read.
const TIMEOUT: Duration = Duration::from_secs(8);
const ANSWER_CAP: u64 = 1_000_000;
const USER_AGENT: &str = concat!("Stash-desktop/", env!("CARGO_PKG_VERSION"));
/// Trouble in Stash's own words: never the address, and never the network library's text, which may carry it.
const UNREACHABLE: &str = "The supporters list could not be reached";
const UNREADABLE: &str = "The supporters list could not be read";

/// The one support page the ticker opens (the web player's `SUPPORT.kofi`).
pub const SUPPORT_URL: &str = "https://ko-fi.com/rawnald";

/// Whether the shell may open `link` in the browser, whoever asks: Last.fm's pages (a station's, the sign-in), and the
/// support page [`SUPPORT_URL`] exactly (no other path, query or fragment, no other host).
pub fn may_open(link: &str) -> bool {
    link.starts_with("https://www.last.fm/") || link == SUPPORT_URL
}

/// A supporter as the ticker shows them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Supporter {
    pub name: String,
    pub amount_usd: u64,
    pub message: String,
}

/// One ticker announcement from the tip jar (plain text). `from` and `until` are inclusive `YYYY-MM-DD` days and `apps`
/// names the apps that show it (`android`, `desktop`, `web`); the page filters on both, by its own date and app.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Announcement {
    pub id: String,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub apps: Option<Vec<String>>,
}

/// What the tip jar answered: the supporters, and the announcements and their cadence when it sent them. `None` is
/// "not sent" (an older tip jar: the window keeps its built-in lines); `Some(vec![])` is "no announcements".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ticker {
    pub supporters: Vec<Supporter>,
    pub announcements: Option<Vec<Announcement>>,
    pub every: Option<u32>,
}

/// The tip jar, with the last good answer.
pub struct Supporters {
    base: Url,
    agent: ureq::Agent,
    kept: Mutex<Option<(Instant, Ticker)>>,
}

impl Supporters {
    /// The tip jar at `base`: https, or http to this computer (a stand-in); no name or password, query or fragment.
    pub fn new(base: &str) -> Result<Supporters, String> {
        let base = Url::parse(base.trim()).map_err(|_| "The supporters address is not a web address".to_string())?;
        let here = match base.host() {
            Some(Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
            Some(Host::Ipv4(ip)) => ip == Ipv4Addr::LOCALHOST,
            _ => false,
        };
        let safe = match base.scheme() {
            "https" => true,
            "http" => here,
            _ => false,
        };
        if !safe || base.host_str().is_none_or(str::is_empty) {
            return Err("The supporters address must be https (plain http only on this computer)".into());
        }
        if !base.username().is_empty() || base.password().is_some() || base.query().is_some() || base.fragment().is_some() {
            return Err("The supporters address must carry no name, password, query or fragment".into());
        }
        // A redirect is not followed, every answer is read whatever its status, and nothing waits long.
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(TIMEOUT))
            .max_redirects(0)
            .http_status_as_error(false)
            .user_agent(USER_AGENT)
            .build()
            .into();
        Ok(Supporters { base, agent, kept: Mutex::new(None) })
    }

    /// The supporters and announcements: the kept answer while it is fresh, else the tip jar's (asked once, no second try).
    pub fn get(&self) -> Result<Ticker, String> {
        if let Some((at, list)) = self.kept.lock().unwrap().as_ref()
            && at.elapsed() < FRESH
        {
            return Ok(list.clone());
        }
        let mut answer = self
            .agent
            .get(self.base.as_str())
            .header("Accept", "application/json")
            .call()
            .map_err(|_| UNREACHABLE.to_string())?;
        if answer.status().as_u16() != 200 {
            return Err(UNREACHABLE.into());
        }
        let body = answer
            .body_mut()
            .with_config()
            .limit(ANSWER_CAP)
            .read_to_string()
            .map_err(|_| UNREADABLE.to_string())?;
        let list = parse(&body).ok_or_else(|| UNREADABLE.to_string())?;
        *self.kept.lock().unwrap() = Some((Instant::now(), list.clone()));
        Ok(list)
    }
}

/// Text with control and direction characters taken out, white space made single, cut to `max` characters.
fn clean(v: Option<&Value>, max: usize) -> String {
    let text = v.and_then(Value::as_str).unwrap_or_default();
    let kept: String = text
        .chars()
        .filter(|c| !c.is_control() && !matches!(*c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'))
        .collect();
    kept.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(max).collect()
}

/// The apps an announcement may name.
const APPS: [&str; 3] = ["android", "desktop", "web"];
/// The most announcements kept, the longest text and id, and the widest cadence.
const MOST_ANNOUNCEMENTS: usize = 50;
const MAX_ANNOUNCEMENT: usize = 280;
const MAX_ID: usize = 40;
const MAX_EVERY: u64 = 50;

/// Whether `s` is a real calendar day written `YYYY-MM-DD`.
fn is_day(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' || !b.iter().enumerate().all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit()) {
        return false;
    }
    let (y, m, d) = (s[0..4].parse::<u32>().unwrap_or(0), s[5..7].parse::<u32>().unwrap_or(0), s[8..10].parse::<u32>().unwrap_or(0));
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let days = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => 28 + u32::from(leap),
        _ => return false,
    };
    (1..=days).contains(&d)
}

/// One announcement as the tip jar sends it, or `None` when it can't be shown: no text, a date that is not a day, or an
/// `apps` list naming none of the apps we know (it is for some other app). Plain text only: cleaned like a message.
fn announcement(v: &Value) -> Option<Announcement> {
    let text = clean(v.get("text"), MAX_ANNOUNCEMENT);
    if text.is_empty() {
        return None;
    }
    let day = |key: &str| -> Result<Option<String>, ()> {
        match v.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(d)) if is_day(d) => Ok(Some(d.clone())),
            _ => Err(()),
        }
    };
    let (from, until) = (day("from").ok()?, day("until").ok()?);
    let apps = match v.get("apps") {
        None | Some(Value::Null) => None,
        Some(Value::Array(list)) => {
            let known: Vec<String> = list.iter().filter_map(Value::as_str).filter(|a| APPS.contains(a)).map(String::from).collect();
            if known.is_empty() {
                return None;
            }
            Some(known)
        }
        _ => return None,
    };
    Some(Announcement { id: clean(v.get("id"), MAX_ID), text, from, until, apps })
}

/// The tip jar's `{ "supporters": [{ name, amountUsd, message }], "announcements"?: [...], "every"?: n }`, cleaned as the
/// web player's Worker cleans it: a nameless entry is left out, an amount that is not a positive number is 0 (whole
/// dollars, at most 100000), and at most [`MOST`] are kept. Announcements are passed through cleaned (see
/// [`announcement`]; a repeated id is left out), `every` only when a whole number from 1 to 50. `None` when it is not
/// that shape.
pub fn parse(body: &str) -> Option<Ticker> {
    let json: Value = serde_json::from_str(body).ok()?;
    let list = json.get("supporters")?.as_array()?;
    let announcements = json.get("announcements").and_then(Value::as_array).map(|list| {
        let mut seen = std::collections::HashSet::new();
        list.iter()
            .filter_map(announcement)
            .filter(|a| a.id.is_empty() || seen.insert(a.id.clone()))
            .take(MOST_ANNOUNCEMENTS)
            .collect::<Vec<_>>()
    });
    let every = json.get("every").and_then(Value::as_u64).filter(|n| (1..=MAX_EVERY).contains(n)).map(|n| n as u32);
    let mut out = Vec::new();
    for s in list {
        let name = clean(s.get("name"), MAX_NAME);
        if name.is_empty() {
            continue;
        }
        let amount = s.get("amountUsd").and_then(Value::as_f64).filter(|a| a.is_finite() && *a > 0.0);
        out.push(Supporter {
            name,
            amount_usd: amount.map_or(0, |a| (a.floor() as u64).min(MAX_AMOUNT)),
            message: clean(s.get("message"), MAX_MESSAGE),
        });
        if out.len() >= MOST {
            break;
        }
    }
    Some(Ticker { supporters: out, announcements, every })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A stand-in tip jar answering `status` and `body` to every ask, counting them.
    fn stand_in(status: u16, body: &'static str) -> (String, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://127.0.0.1:{}/", listener.local_addr().unwrap().port());
        let count = Arc::new(AtomicUsize::new(0));
        let seen = count.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut stream = stream;
                let mut buf = [0u8; 2048];
                let _ = stream.read(&mut buf);
                seen.fetch_add(1, Ordering::SeqCst);
                let reply = format!(
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(reply.as_bytes());
            }
        });
        (url, count)
    }

    #[test]
    fn supporters_are_cleaned_as_the_web_players_worker_cleans_them() {
        // "@@" stands for a right-to-left override, which the clean-up takes out.
        let body = r#"{"supporters":[
            {"name":"  Robin@@","amountUsd":5.9,"message":"For  the\n drives."},
            {"name":"","amountUsd":5,"message":"nameless"},
            {"name":"Sam","amountUsd":-3},
            {"name":"Ari","amountUsd":"10","message":42}]}"#
            .replace("@@", "\u{202e}");
        let got = parse(&body).unwrap().supporters;
        assert_eq!(
            got,
            vec![
                Supporter { name: "Robin".into(), amount_usd: 5, message: "For the drives.".into() },
                Supporter { name: "Sam".into(), amount_usd: 0, message: String::new() },
                Supporter { name: "Ari".into(), amount_usd: 0, message: String::new() },
            ]
        );
        assert!(parse("{}").is_none() && parse("not json").is_none() && parse(r#"{"supporters":{}}"#).is_none());
        let long = format!(r#"{{"supporters":[{{"name":"{}","message":"{}"}}]}}"#, "n".repeat(90), "m".repeat(900));
        let one = &parse(&long).unwrap().supporters[0];
        assert_eq!((one.name.chars().count(), one.message.chars().count()), (MAX_NAME, MAX_MESSAGE));
    }

    #[test]
    fn the_shell_opens_lastfm_and_exactly_the_support_page() {
        assert!(may_open("https://www.last.fm/music/Radiohead"));
        assert!(may_open("https://ko-fi.com/rawnald"));
        for no in [
            "https://ko-fi.com/rawnald/",
            "https://ko-fi.com/rawnald?x=1",
            "https://ko-fi.com/rawnaldx",
            "https://ko-fi.com/someone",
            "http://ko-fi.com/rawnald",
            "https://ko-fi.com.evil.example/rawnald",
            "https://www.last.fm.evil.example/",
            "https://last.fm/",
            "https://stashfm.app/support",
            "file:///C:/Windows/System32/calc.exe",
            "",
        ] {
            assert!(!may_open(no), "{no}");
        }
    }

    #[test]
    fn only_https_or_this_computer_is_asked() {
        assert!(Supporters::new("https://tipjar.example/").is_ok());
        assert!(Supporters::new("https://tipjar.example").is_ok());
        assert!(Supporters::new("http://127.0.0.1:9/").is_ok());
        for bad in ["http://tipjar.example/", "ftp://x/", "https://u:p@x.example/", "https://x.example/?a=1", "nonsense"] {
            assert!(Supporters::new(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn an_answer_is_kept_and_a_failure_is_not() {
        let (url, count) = stand_in(200, r#"{"supporters":[{"name":"Robin","amountUsd":5,"message":"hi"}]}"#);
        let tip = Supporters::new(&url).unwrap();
        assert_eq!(tip.get().unwrap().supporters[0].name, "Robin");
        assert_eq!(tip.get().unwrap().supporters.len(), 1);
        assert_eq!(count.load(Ordering::SeqCst), 1, "the second ask is answered from memory");

        let (url, count) = stand_in(503, "{}");
        let tip = Supporters::new(&url).unwrap();
        assert!(tip.get().is_err() && tip.get().is_err());
        assert_eq!(count.load(Ordering::SeqCst), 2, "a failure is asked again");

        let (url, _) = stand_in(200, "<html>");
        assert_eq!(Supporters::new(&url).unwrap().get().unwrap_err(), UNREADABLE);
    }

    #[test]
    fn announcements_pass_through_cleaned_and_absent_stays_absent() {
        let old = parse(r#"{"supporters":[]}"#).unwrap();
        assert_eq!((old.announcements, old.every), (None, None), "an older tip jar: the window keeps its own lines");
        let none = parse(r#"{"supporters":[],"announcements":[]}"#).unwrap();
        assert_eq!(none.announcements, Some(vec![]), "an empty list is no announcements, not absent");

        let body = r#"{"supporters":[],"every":4,"announcements":[
            {"id":"a","text":"  One \n two ","from":"2026-12-01","until":"2026-12-31","apps":["android","desktop","tv"],"extra":1},
            {"id":"b","text":"Two"},
            {"id":"a","text":"Repeated id"},
            {"id":"c","text":"   "},
            {"id":"d","text":"Bad date","from":"2026-02-30"},
            {"id":"e","text":"Other app","apps":["tv"]},
            {"id":"f","text":"Apps not a list","apps":"web"},
            {"id":"g","text":"Leap","until":"2028-02-29"}]}"#;
        let t = parse(body).unwrap();
        assert_eq!(t.every, Some(4));
        let got = t.announcements.unwrap();
        assert_eq!(got.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(), ["a", "b", "g"]);
        assert_eq!(
            got[0],
            Announcement {
                id: "a".into(),
                text: "One two".into(),
                from: Some("2026-12-01".into()),
                until: Some("2026-12-31".into()),
                apps: Some(vec!["android".into(), "desktop".into()]),
            }
        );
        assert_eq!((got[1].from.clone(), got[1].apps.clone()), (None, None));
    }

    #[test]
    fn announcement_text_is_cut_and_a_silly_cadence_ignored() {
        let long = format!(r#"{{"supporters":[],"every":0,"announcements":[{{"id":"a","text":"{}"}}]}}"#, "x".repeat(900));
        let t = parse(&long).unwrap();
        assert_eq!(t.announcements.unwrap()[0].text.chars().count(), MAX_ANNOUNCEMENT);
        assert_eq!(t.every, None);
        for every in ["51", "-1", "2.5", r#""3""#] {
            assert_eq!(parse(&format!(r#"{{"supporters":[],"every":{every}}}"#)).unwrap().every, None, "{every}");
        }
        assert_eq!(parse(r#"{"supporters":[],"every":50}"#).unwrap().every, Some(50));
    }

    #[test]
    fn days_are_real_calendar_days() {
        for ok in ["2026-12-12", "2028-02-29", "2026-01-31"] {
            assert!(is_day(ok), "{ok}");
        }
        for no in ["2026-02-29", "2026-13-01", "2026-00-10", "2026-12-32", "2026-1-01", "26-12-12", "2026/12/12", "2026-12-1x", ""] {
            assert!(!is_day(no), "{no}");
        }
    }
}
