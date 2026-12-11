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

/// The tip jar, with the last good answer.
pub struct Supporters {
    base: Url,
    agent: ureq::Agent,
    kept: Mutex<Option<(Instant, Vec<Supporter>)>>,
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

    /// The supporters: the kept answer while it is fresh, else the tip jar's (asked once, no second try).
    pub fn get(&self) -> Result<Vec<Supporter>, String> {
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

/// The tip jar's `{ "supporters": [{ name, amountUsd, message }] }`, cleaned as the web player's Worker cleans it: a
/// nameless entry is left out, an amount that is not a positive number is 0 (whole dollars, at most 100000), and at
/// most [`MOST`] are kept. `None` when it is not that shape.
pub fn parse(body: &str) -> Option<Vec<Supporter>> {
    let json: Value = serde_json::from_str(body).ok()?;
    let list = json.get("supporters")?.as_array()?;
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
    Some(out)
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
        let got = parse(&body).unwrap();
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
        let one = &parse(&long).unwrap()[0];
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
        assert_eq!(tip.get().unwrap()[0].name, "Robin");
        assert_eq!(tip.get().unwrap().len(), 1);
        assert_eq!(count.load(Ordering::SeqCst), 1, "the second ask is answered from memory");

        let (url, count) = stand_in(503, "{}");
        let tip = Supporters::new(&url).unwrap();
        assert!(tip.get().is_err() && tip.get().is_err());
        assert_eq!(count.load(Ordering::SeqCst), 2, "a failure is asked again");

        let (url, _) = stand_in(200, "<html>");
        assert_eq!(Supporters::new(&url).unwrap().get().unwrap_err(), UNREADABLE);
    }
}
