//! Stash accounts' mirror on this computer (plan §2): likes, plays and playlists kept alike with every device of the account.
//! The rules and the run are stash-core's (`link/mirror/`); this is where they meet the core: the link, the library and the
//! window's routes.

use serde_json::{Value, json};
use stash_core::link::mirror::library::MirroredPlay;

use crate::link::Link;

/// What History calls a device it doesn't know (any more).
const ANOTHER_DEVICE: &str = "another device";

/// Other devices' plays as History shows them: each with its device's name ("on Pixel 6"), as this computer verified it.
pub(crate) fn named_plays(link: &Link, plays: Vec<MirroredPlay>) -> Vec<Value> {
    let roster = link.linked().map(|(_, space)| space.roster).unwrap_or_default();
    plays
        .into_iter()
        .map(|p| {
            let name = roster.get(&p.device).map(|r| r.name.clone()).unwrap_or_else(|| ANOTHER_DEVICE.to_string());
            let mut v = json!(p);
            v["deviceName"] = json!(name);
            v
        })
        .collect()
}
