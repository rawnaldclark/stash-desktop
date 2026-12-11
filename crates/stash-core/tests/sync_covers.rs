//! Playlist covers (sync-v1 §12) against the web player's own vectors (`fixtures/cover-vectors.json`, a byte-identical copy of
//! stash-player `src/lib/sync/fixtures/cover-vectors.json`): the seal and its refusals, the JPEG check, the ops and the snapshot
//! as read and written, the merge, the grace of deleted playlists, reading an own op back, what a snapshot and an echo carry, and
//! the decision of a run.

use serde_json::{Map, Value};
use stash_core::link::crypto::{aad, b64u, mint_cover_id, open_cover, place, seal_cover_with, sha256, unb64, Envelope};
use stash_core::link::mirror::clock::Hlc;
use stash_core::link::mirror::covers::{
    CoverBase, CoverRec, CoverRecs, DELETE_GRACE_MS, MAX_COVER_BYTES, apply_covers, carried_size, covers_out, decide_cover, echo_ops,
    expire_covers, jpeg_size, read_back, is_the_picture, takeable, MAX_COVER_SIDE,
};
use stash_core::link::mirror::wire::{
    CoverIn, CoverRef, cover_in_of, cover_json, cover_ref_of, hlc_json, is_cover_id, ops_doc, read_hlc, read_ops, read_state, state_doc,
};

fn vectors() -> Value {
    serde_json::from_str(include_str!("fixtures/cover-vectors.json")).unwrap()
}
fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_else(|| panic!("{k}"))
}
fn hlc(v: &Value) -> Hlc {
    read_hlc(Some(v)).unwrap_or_else(|| panic!("hlc {v}"))
}
fn cover(v: &Value) -> Option<CoverRef> {
    if v.is_null() { None } else { Some(cover_ref_of(v).unwrap_or_else(|| panic!("cover {v}"))) }
}
fn recs(v: &Value) -> CoverRecs {
    v.as_object()
        .unwrap()
        .iter()
        .map(|(id, r)| (id.clone(), CoverRec { at: hlc(&r["at"]), cover: cover(&r["cover"]), seq: r["seq"].as_i64().unwrap() }))
        .collect()
}
fn recs_json(r: &CoverRecs) -> Value {
    Value::Object(
        r.iter()
            .map(|(id, x)| (id.clone(), serde_json::json!({ "at": hlc_json(&x.at), "cover": cover_json(&x.cover), "seq": x.seq })))
            .collect::<Map<_, _>>(),
    )
}
fn ins(v: &Value) -> Vec<CoverIn> {
    v.as_array().unwrap().iter().map(|x| cover_in_of(x.as_object().unwrap()).unwrap_or_else(|| panic!("record {x}"))).collect()
}
fn ins_json(v: &[CoverIn]) -> Value {
    Value::Array(
        v.iter().map(|x| serde_json::json!({ "id": x.id, "at": hlc_json(&x.at), "cover": cover_json(&x.cover) })).collect(),
    )
}
fn base_of(v: &Value) -> Option<CoverBase> {
    (!v.is_null()).then(|| CoverBase { at: hlc(&v["at"]), cid: v["cid"].as_str().map(str::to_string), sha: v["sha"].as_str().map(str::to_string) })
}
fn base_json(b: &Option<CoverBase>) -> Value {
    b.as_ref().map_or(Value::Null, |b| serde_json::json!({ "at": hlc_json(&b.at), "cid": b.cid, "sha": b.sha }))
}
fn sorted(mut v: Value) -> Value {
    if let Some(a) = v.as_array_mut() {
        a.sort_by(|x, y| x["id"].as_str().cmp(&y["id"].as_str()));
    }
    v
}
fn sorted_ids(mut v: Vec<String>) -> Vec<String> {
    v.sort();
    v
}

#[test]
fn the_seal_is_the_webs_byte_for_byte_and_opens_only_as_it_should() {
    let v = vectors();
    let seal = &v["seal"];
    let (space, cid) = (s(seal, "spaceId"), s(seal, "cid"));
    let k = unb64(s(seal, "k")).unwrap();
    let jpeg = unb64(s(seal, "jpeg")).unwrap();
    assert_eq!(aad(space, 0, &place::cover(cid)), s(seal, "aad"));
    assert_eq!(b64u(&sha256(&jpeg)), s(seal, "sha"));
    assert_eq!(jpeg_size(&jpeg), Some((seal["w"].as_u64().unwrap() as u32, seal["h"].as_u64().unwrap() as u32)));
    let env = seal_cover_with(&k, space, cid, &jpeg, &unb64(s(seal, "nonce")).unwrap()).unwrap();
    assert_eq!(serde_json::to_value(&env).unwrap(), seal["env"]);
    assert_eq!(open_cover(&k, space, cid, &env).unwrap(), jpeg);
    let refuse = seal["refuse"].as_array().unwrap();
    assert_eq!(refuse.len(), 5);
    for r in refuse {
        let env: Envelope = serde_json::from_value(r["env"].clone()).unwrap();
        let key = unb64(s(r, "k")).unwrap();
        assert!(open_cover(&key, space, s(r, "cid"), &env).is_err(), "{} must be refused", s(r, "name"));
    }
}

#[test]
fn a_minted_cover_id_is_in_the_strict_form() {
    for _ in 0..200 {
        let id = mint_cover_id();
        assert!(is_cover_id(&id), "{id}");
        assert_eq!(id.len(), 24);
    }
    assert!(!is_cover_id("c_MDEyMzQ1Njc4OTo7PD0-PR")); // the last character's unused bits are not zero
    assert!(!is_cover_id("c_MDEyMzQ1Njc4OTo7PD0-P"));
    assert!(!is_cover_id("x_MDEyMzQ1Njc4OTo7PD0-Pw"));
}

#[test]
fn the_jpeg_check_gives_every_vector_its_size() {
    for x in vectors()["jpegSize"].as_array().unwrap() {
        let jpeg = unb64(s(x, "jpeg")).unwrap_or_default();
        let got = jpeg_size(&jpeg);
        match x["expect"].as_object() {
            Some(e) => assert_eq!(got, Some((e["w"].as_u64().unwrap() as u32, e["h"].as_u64().unwrap() as u32)), "{}", s(x, "name")),
            None => assert_eq!(got, None, "{}", s(x, "name")),
        }
    }
}

#[test]
fn a_picture_over_the_cap_is_not_carried() {
    let jpeg = unb64(s(&vectors()["seal"], "jpeg")).unwrap();
    assert!(carried_size(&jpeg).is_some());
    let mut big = jpeg.clone();
    big.resize(MAX_COVER_BYTES + 1, 0);
    assert!(carried_size(&big).is_none());
    assert_eq!(vectors()["maxCoverBytes"].as_u64().unwrap() as usize, MAX_COVER_BYTES);
    assert_eq!(vectors()["deleteGraceMs"].as_i64().unwrap(), DELETE_GRACE_MS);
}

#[test]
fn ops_are_read_and_written_as_the_web_does() {
    for x in vectors()["ops"]["read"].as_array().unwrap() {
        let (device, ops) = read_ops(&x["doc"], 1_760_000_000_000).unwrap();
        assert_eq!(ops_doc(&device, &ops), x["expect"], "{}", s(x, "name"));
    }
}

#[test]
fn snapshots_carry_covers_as_the_web_does() {
    for x in vectors()["state"]["read"].as_array().unwrap() {
        let st = read_state(&x["doc"], 1_760_000_000_000).unwrap();
        let mut got = state_doc(&st);
        let mut want = x["expect"].clone();
        for doc in [&mut got, &mut want] {
            if let Some(c) = doc.get("covers").cloned() {
                doc["covers"] = sorted(c);
            }
        }
        assert_eq!(got, want, "{}", s(x, "name"));
        // No `covers` key (or one that isn't a list) reads as "written before covers": none written back.
        assert_eq!(st.covers.is_some(), x["expect"].get("covers").is_some(), "{}", s(x, "name"));
    }
}

#[test]
fn the_merge_is_last_writer_wins_with_the_greater_cover_id_on_a_tie() {
    let all = vectors();
    let cases = all["merge"].as_array().unwrap();
    assert_eq!(cases.len(), 17);
    for x in cases {
        let (got, dead) = apply_covers(&recs(&x["state"]), x["seq"].as_i64().unwrap(), &ins(&x["incoming"]));
        assert_eq!(recs_json(&got), x["expect"]["recs"], "{}", s(x, "name"));
        let want: Vec<String> = x["expect"]["dead"].as_array().unwrap().iter().map(|d| d.as_str().unwrap().to_string()).collect();
        assert_eq!(sorted_ids(dead), sorted_ids(want), "{}", s(x, "name"));
    }
}

#[test]
fn a_deleted_playlists_cover_lives_thirty_days_and_a_live_ones_never_ends() {
    for x in vectors()["expire"].as_array().unwrap() {
        let deleted: std::collections::BTreeMap<String, Hlc> = x["deleted"].as_object().unwrap().iter().map(|(id, at)| (id.clone(), hlc(at))).collect();
        let (got, dead) = expire_covers(&recs(&x["state"]), &|id| deleted.get(id).cloned(), x["now"].as_i64().unwrap());
        assert_eq!(recs_json(&got), x["expect"]["recs"], "{}", s(x, "name"));
        let want: Vec<String> = x["expect"]["dead"].as_array().unwrap().iter().map(|d| d.as_str().unwrap().to_string()).collect();
        assert_eq!(sorted_ids(dead), sorted_ids(want), "{}", s(x, "name"));
    }
}

#[test]
fn an_own_op_read_back_moves_the_base_and_ends_the_pending_upload() {
    for x in vectors()["readBack"].as_array().unwrap() {
        let base = base_of(&x["base"]);
        let pending = cover(&x["pending"]);
        let rec = cover_in_of(x["x"].as_object().unwrap()).unwrap();
        let (b, p) = read_back(base.as_ref(), pending.as_ref(), s(x, "me"), &rec);
        assert_eq!(base_json(&b), x["expect"]["base"], "{}", s(x, "name"));
        assert_eq!(p.as_ref().map_or(Value::Null, |c| cover_json(&Some(c.clone()))), x["expect"]["pending"], "{}", s(x, "name"));
    }
}

#[test]
fn a_snapshot_carries_every_record_after_since() {
    for x in vectors()["snapshotOut"].as_array().unwrap() {
        let out = covers_out(&recs(&x["state"]), x["since"].as_i64().unwrap());
        assert_eq!(sorted(ins_json(&out)), sorted(x["expect"].clone()), "{}", s(x, "name"));
    }
}

#[test]
fn an_echo_says_again_what_a_snapshot_lacks() {
    for x in vectors()["echo"].as_array().unwrap() {
        let snap = if x["inSnapshot"].is_null() { None } else { Some(ins(&x["inSnapshot"])) };
        let out = echo_ops(&recs(&x["state"]), x["since"].as_i64().unwrap(), x["uptoSeq"].as_i64().unwrap(), snap.as_deref());
        // Each is a `plCover` op, unchanged (the same `at` and cover).
        let ops: Vec<Value> = out
            .iter()
            .map(|c| serde_json::json!({ "t": "plCover", "id": c.id, "at": hlc_json(&c.at), "cover": cover_json(&c.cover) }))
            .collect();
        assert_eq!(sorted(Value::Array(ops)), sorted(x["expect"].clone()), "{}", s(x, "name"));
    }
}

#[test]
fn a_run_decides_every_case_of_the_table() {
    let all = vectors();
    let cases = all["decide"].as_array().unwrap();
    assert_eq!(cases.len(), 29);
    for x in cases {
        let rec = (!x["rec"].is_null()).then(|| (hlc(&x["rec"]["at"]), cover(&x["rec"]["cover"])));
        let base = base_of(&x["base"]);
        let got = decide_cover(
            rec.as_ref().map(|(a, c)| (a, c)),
            base.as_ref(),
            x["local"].as_str(),
            x["sends"].as_bool().unwrap(),
            x["applies"].as_bool().unwrap(),
            x["hold"].as_bool().unwrap_or(false),
        );
        assert_eq!(got.word(), s(x, "expect"), "{}", s(x, "name"));
    }
}

/// A JPEG header only (start, one frame header of this size): enough for the size walk, which decodes nothing.
fn header_of(w: u16, h: u16) -> Vec<u8> {
    let mut b = vec![0xff, 0xd8, 0xff, 0xc0, 0x00, 0x11, 0x08];
    b.extend(h.to_be_bytes());
    b.extend(w.to_be_bytes());
    b.extend([0x03, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
    b
}

#[test]
fn a_cover_taken_in_is_never_over_4096_pixels_a_side() {
    assert_eq!(MAX_COVER_SIDE, 4096);
    assert!(takeable(&header_of(4096, 4096)));
    assert!(!takeable(&header_of(4097, 100)));
    assert!(!takeable(&header_of(100, 4097)));
    assert!(!takeable(&header_of(60000, 60000)));
}

#[test]
fn the_picture_read_again_must_be_the_one_decided_on() {
    let jpeg = unb64(s(&vectors()["seal"], "jpeg")).unwrap();
    let sha = stash_core::link::crypto::b64u(&stash_core::link::crypto::sha256(&jpeg));
    let (w, h) = jpeg_size(&jpeg).unwrap();
    assert!(is_the_picture(&jpeg, &sha, w, h));
    let mut other = jpeg.clone();
    other.push(0);
    assert!(!is_the_picture(&other, &sha, w, h), "another hash");
    assert!(!is_the_picture(&jpeg, &sha, w + 1, h), "another size");
}
