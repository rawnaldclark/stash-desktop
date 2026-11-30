//! The sync-v1 identity and clock vectors (`fixtures/sync-identity-vectors.json`, `fixtures/sync-clock-vectors.json`, the web
//! player's files, pinned in `sync_vectors.rs`): this computer keys songs and orders edits exactly as the web player and the
//! phone do.

use std::collections::HashMap;

use serde_json::Value;
use stash_core::identity::{SongIndex, SongWords, descriptor_key, fold, same_song, text_key};
use stash_core::link::mirror::clock::{ClockSample, Hlc, clock_offset, compare_hlc, from_the_future, hlc_recv, hlc_tick};

fn load(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

fn song(v: &Value) -> SongWords {
    SongWords {
        title: v["title"].as_str().unwrap().to_string(),
        artist: v["artist"].as_str().unwrap().to_string(),
        isrc: v["isrc"].as_str().map(str::to_string),
        key: v["key"].as_str().map(str::to_string),
    }
}

fn hlc(v: &Value) -> Hlc {
    serde_json::from_value(v.clone()).unwrap()
}

fn opt_hlc(v: &Value) -> Option<Hlc> {
    (!v.is_null()).then(|| hlc(v))
}

#[test]
fn fold_is_the_web_s() {
    let v = load(include_str!("fixtures/sync-identity-vectors.json"));
    let cases = v["fold"].as_array().unwrap();
    assert_eq!(cases.len(), 63);
    let wrong: Vec<String> = cases
        .iter()
        .filter(|c| fold(c["in"].as_str().unwrap()) != c["out"].as_str().unwrap())
        .map(|c| format!("{:?} -> {:?}, not {:?} ({})", c["in"], fold(c["in"].as_str().unwrap()), c["out"], c["note"]))
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn descriptor_and_text_keys() {
    let v = load(include_str!("fixtures/sync-identity-vectors.json"));
    for c in v["keys"].as_array().unwrap() {
        let (t, a) = (c["title"].as_str().unwrap(), c["artist"].as_str().unwrap());
        assert_eq!(descriptor_key(t, a, c["isrc"].as_str()), c["key"].as_str().unwrap(), "{}", c["note"]);
        assert_eq!(text_key(t, a), c["textKey"].as_str().unwrap(), "{}", c["note"]);
    }
}

#[test]
fn same_song_and_the_index() {
    let v = load(include_str!("fixtures/sync-identity-vectors.json"));
    let songs: HashMap<String, SongWords> =
        v["songs"].as_object().unwrap().iter().map(|(name, s)| (name.clone(), song(s))).collect();
    for c in v["sameSong"].as_array().unwrap() {
        let (a, b) = (&songs[c["a"].as_str().unwrap()], &songs[c["b"].as_str().unwrap()]);
        assert_eq!(same_song(a, b), c["same"].as_bool().unwrap(), "{}", c["note"]);
    }
    for c in v["songIndex"].as_array().unwrap() {
        let mut index = SongIndex::new();
        for e in c["entries"].as_array().unwrap() {
            let name = e.as_str().unwrap();
            index.add(&songs[name], name.to_string());
        }
        for f in c["find"].as_array().unwrap() {
            let q = f["q"].as_str().unwrap();
            assert_eq!(index.find(&songs[q]).map(String::as_str), f["v"].as_str(), "{} ∋ {q}", c["entries"]);
            assert_eq!(index.has(&songs[q]), !f["v"].is_null());
        }
    }
}

#[test]
fn clocks_compare_tick_and_receive() {
    let v = load(include_str!("fixtures/sync-clock-vectors.json"));
    for c in v["compare"].as_array().unwrap() {
        assert_eq!(compare_hlc(&hlc(&c["a"]), &hlc(&c["b"])) as i64, c["cmp"].as_i64().unwrap(), "{c}");
    }
    for c in v["tick"].as_array().unwrap() {
        let got = hlc_tick(opt_hlc(&c["last"]).as_ref(), c["wall"].as_i64().unwrap(), c["device"].as_str().unwrap());
        assert_eq!(got, hlc(&c["expect"]), "{}", c["name"]);
    }
    for c in v["recv"].as_array().unwrap() {
        let got = hlc_recv(
            opt_hlc(&c["last"]).as_ref(),
            &hlc(&c["remote"]),
            c["wall"].as_i64().unwrap(),
            c["device"].as_str().unwrap(),
        );
        assert_eq!(got, hlc(&c["expect"]), "{}", c["name"]);
    }
}

#[test]
fn the_server_time_offset_and_skewed_clocks() {
    let v = load(include_str!("fixtures/sync-clock-vectors.json"));
    let samples = |x: &Value| -> Vec<ClockSample> { serde_json::from_value(x.clone()).unwrap() };
    for c in v["offset"].as_array().unwrap() {
        assert_eq!(clock_offset(&samples(&c["samples"])), c["expect"].as_i64().unwrap(), "{}", c["name"]);
    }
    for c in v["skew"].as_array().unwrap() {
        let stamp = |d: &Value, corrected: bool| {
            let offset = if corrected { clock_offset(&samples(&d["samples"])) } else { 0 };
            hlc_tick(None, d["local"].as_i64().unwrap() + offset, d["device"].as_str().unwrap())
        };
        let newer = |corrected: bool| if compare_hlc(&stamp(&c["a"], corrected), &stamp(&c["b"], corrected)) > 0 { "a" } else { "b" };
        assert_eq!(newer(true), c["newer"].as_str().unwrap(), "{}", c["name"]);
        assert_eq!(newer(false), c["naiveNewer"].as_str().unwrap(), "{}", c["name"]);
    }
    for c in v["future"].as_array().unwrap() {
        assert_eq!(from_the_future(&hlc(&c["at"]), c["serverAt"].as_i64().unwrap()), c["future"].as_bool().unwrap(), "{}", c["name"]);
    }
}
