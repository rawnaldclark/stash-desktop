//! The Ko-fi supporters for Home's ticker tape, for the window (the page never reaches the network itself).
//!
//! `GET /api/supporters` → `{ "supporters": [{ "name", "amountUsd", "message" }], "announcements"?, "every"? }`: the tip jar's
//! list, cleaned and kept ten minutes (see [`stash_core::supporters`]). `announcements` (`{ id, text, from?, until?, apps? }`)
//! and `every` are the ticker's remote lines and cadence, left out when the tip jar sent none. 409 while Stash is offline (nothing is asked), 503 when the list is
//! switched off here, 502 when the tip jar does not answer; the window then shows the early supporters it carries, as the
//! web player does.
//!
//! `POST /api/support/open` → `{ "opened": true }` when the shell opened the support page ([`SUPPORT_URL`], Ko-fi) in the
//! browser, else `{ "url" }` for the page to open. It takes no address: only that page can be asked for.
//!
//! The list comes from the tip jar Stash is built with (`STASH_TIPJAR_URL`, the address the supporter claim uses: given
//! when Stash is built, never in the source, since the repository is public). A build without one has no list, and the
//! window shows its early supporters. `STASH_SUPPORTERS_URL` points it elsewhere (a test's stand-in); `off` or empty
//! switches it off.

use anyhow::Result;
use serde_json::json;
use stash_core::supporters::{SUPPORT_URL, Supporters};
use tiny_http::{Method, Request};

use crate::serve::{Reply, State, offline, refuse, reply_json};

const ENV: &str = "STASH_SUPPORTERS_URL";
/// The tip jar Stash was built with, if any (see the module's note).
const BUILT: Option<&str> = option_env!("STASH_TIPJAR_URL");

/// The tip jar at `named` (`None`: the one Stash was built with, if any; `off` or empty, or an address that is not
/// allowed: none).
pub(crate) fn at(named: Option<&str>) -> Option<Supporters> {
    let named = named.map(str::trim);
    if matches!(named, Some("") | Some("off")) {
        return None;
    }
    let url = named.or(BUILT.map(str::trim).filter(|u| !u.is_empty()))?;
    match Supporters::new(url) {
        Ok(tip) => Some(tip),
        // Never the address: the build's is private.
        Err(why) => {
            eprintln!("the supporters list: {why}: it is off");
            None
        }
    }
}

/// As `STASH_SUPPORTERS_URL` says, else the tip jar Stash was built with (none: no list).
pub(crate) fn from_env() -> Option<Supporters> {
    at(std::env::var(ENV).ok().as_deref())
}

pub(crate) fn route(state: &State, request: &mut Request, path: &str) -> Result<Option<Reply>> {
    // The ticker's click: the shell opens the support page (in a page served to a browser, the page does).
    if path == "/api/support/open" && *request.method() == Method::Post {
        return Ok(Some(match &state.opener {
            Some(open) if open(SUPPORT_URL) => reply_json(200, json!({ "opened": true })),
            _ => reply_json(200, json!({ "url": SUPPORT_URL })),
        }));
    }
    if path != "/api/supporters" || *request.method() != Method::Get {
        return Ok(None);
    }
    let Some(tip) = state.supporters.as_ref() else {
        return Ok(Some(refuse(503, "The supporters list is switched off")));
    };
    if offline(state) {
        return Ok(Some(refuse(409, "Stash is offline: the supporters list is not asked")));
    }
    Ok(Some(match tip.get() {
        Ok(ticker) => {
            let mut body = json!({
                "supporters": ticker.supporters.iter().map(|s| json!({ "name": s.name, "amountUsd": s.amount_usd, "message": s.message })).collect::<Vec<_>>()
            });
            // Only when the tip jar sent them: absent means the window keeps its built-in lines.
            if let Some(list) = &ticker.announcements {
                body["announcements"] = json!(list);
            }
            if let Some(every) = ticker.every {
                body["every"] = json!(every);
            }
            reply_json(200, body)
        }
        Err(why) => refuse(502, &why),
    }))
}
