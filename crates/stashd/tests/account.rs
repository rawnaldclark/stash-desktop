//! Stash accounts on this computer, from the window's side (`/api/account/*`), against the stand-in sync service
//! (`tests/standin`): every flow of the desktop plan's §3 (create, sign in, the account page) and each fix of §3.4, with
//! the real crypto on both sides.

mod standin;

use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use stash_core::link::account::{
    VaultKind, account_key_from_pkcs8, derive_recovery, open_account_key, open_vault, read_kdf, recovery_bytes,
};
use stash_core::link::crypto::{Envelope, data_key, open, place, random_bytes};
use stash_core::link::keys::read_label;

use standin::harness::{account_key, core, core_saving_code_to, core_without_accounts, get, post, post_and_leave, scratch};
use standin::peer::seed_computer;
use standin::{Peer, Standin, seed_space};

const PASSWORD: &str = "tulip-lantern-42";
const OTHER_PASSWORD: &str = "violet-harbour-77";
const SIGNED_OUT: &str = "You were signed out of your Stash on this computer.";
const DELETE_UNSURE: &str = "Signed out of this computer. Your Stash may have been deleted.";

fn create(base: &str, name: &str, password: &str) -> (u16, Value) {
    post(base, "/api/account/create", json!({ "name": name, "password": password, "share": true }))
}

fn sign_in(base: &str, name: &str, password: &str) -> (u16, Value) {
    post(base, "/api/account/signin", json!({ "name": name, "password": password }))
}

/// A computer with an account `name` made on it, on its own new space. Its address and the space.
fn made(group: &str, standin: &Arc<Standin>, name: &str) -> (String, String) {
    let base = core(&scratch("account", group), standin);
    let (status, view) = create(&base, name, PASSWORD);
    assert_eq!(status, 200, "{view}");
    let sid = standin.world().accounts.by_name[name].space_id.clone();
    (base, sid)
}

/// The space key the account's envelope of the current epoch opens to, as a device that knows the password opens it.
fn space_key(standin: &Standin, name: &str, password: &str) -> (Vec<u8>, i64, Vec<String>) {
    let account = account_key(standin, name, password);
    let sid = standin.world().accounts.by_name[name].space_id.clone();
    let sp = standin.space(&sid);
    let env = sp.envelopes.get(&("acct".to_string(), sp.epoch)).cloned().expect("the account's envelope");
    let o = open_account_key(&env, &sid, &account).unwrap();
    (o.k.to_vec(), o.epoch, o.members)
}

fn label_name(standin: &Standin, sid: &str, id: &str, k: &[u8]) -> String {
    let sp = standin.space(sid);
    let env: Envelope = serde_json::from_value(sp.device(id).unwrap().label_ct.clone()).unwrap();
    read_label(&open(&data_key(k, sid), sid, &place::label(id), &env).unwrap(), id).unwrap().name
}

fn me_of(standin: &Standin, sid: &str) -> String {
    // The computer's device: the only desktop in the space (or the first one).
    standin.space(sid).devices.iter().find(|d| d.kind == "desktop").unwrap().id.clone()
}

fn wait_until(what: &str, mut ok: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(20);
    while Instant::now() < until {
        if ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("never: {what}");
}

// ------------------------------------------------------------------------------------------------ create (§3.1)

#[test]
fn an_account_made_on_a_computer_with_no_link_gets_a_new_space_and_a_recovery_code_once_saved() {
    let standin = Standin::new();
    let base = core(&scratch("account", "create"), &standin);
    let (_, view) = get(&base, "/api/account");
    assert_eq!((view["available"].clone(), view["signedIn"].clone()), (json!(true), json!(false)));

    let (status, view) = create(&base, "listener_one", PASSWORD);
    assert_eq!(status, 200, "{view}");
    assert_eq!((view["signedIn"].clone(), view["name"].clone(), view["recovery"].clone()), (json!(true), json!("listener_one"), json!(false)));
    assert_eq!(view["record"], json!({ "on": true, "wording": "2026-11-28" }));
    let (_, link) = get(&base, "/api/link");
    assert_eq!(link["linked"], true);

    // The space is this computer's alone, and the account's envelope opens (with the password, as on another device) to the
    // key its label is sealed under.
    let sid = standin.world().accounts.by_name["listener_one"].space_id.clone();
    let me = me_of(&standin, &sid);
    let (k, epoch, members) = space_key(&standin, "listener_one", PASSWORD);
    assert_eq!((epoch, members), (1, vec![me.clone()]));
    assert_eq!(label_name(&standin, &sid, &me, &k), link["name"].as_str().unwrap());
    let body = &standin.calls("POST", "/account")[0].body;
    assert_eq!(body["space"]["create"]["device"]["type"], "desktop");
    assert_eq!(body["record"], json!({ "on": true, "wording": "2026-11-28" }));
    assert!(body.get("recAuth").is_none() && body.get("vaultRc").is_none(), "no recovery code yet");

    // A code is shown, and registered only when saved: its vault holds the account's own key.
    let (_, shown) = post(&base, "/api/account/recovery/new", json!({}));
    let code = shown["code"].as_str().unwrap().to_string();
    assert_eq!(code.len(), 29, "six groups of four with dashes: {code}");
    assert!(standin.world().accounts.by_name["listener_one"].rec_hash.is_none());
    let (status, view) = post(&base, "/api/account/recovery/save", json!({}));
    assert_eq!(status, 200, "{view}");
    assert_eq!(view["recovery"], true);
    let a = standin.world().accounts.by_name["listener_one"].clone();
    let rec = derive_recovery(&code, read_kdf(&a.kdf).unwrap().salt.as_str()).unwrap();
    let pkcs8 = open_vault(&rec.rec_wrap, a.vault_rc.as_ref().unwrap(), "listener_one", VaultKind::Recovery).unwrap();
    assert_eq!(account_key_from_pkcs8(&pkcs8).unwrap().public, account_key(&standin, "listener_one", PASSWORD).public);
    assert!(recovery_bytes(&code).is_ok());
    assert_eq!(view["codeShown"], false, "the code is not kept once saved");
}

#[test]
fn an_account_made_on_a_linked_computer_takes_its_space_and_the_phone_stays() {
    let dir = scratch("account", "linked-create");
    let standin = Standin::new();
    let sid = format!("s_{}", stash_core::link::crypto::b64u(&random_bytes(16)));
    let k1 = random_bytes(32);
    let (me, phone) = (Peer::new("desktop", "Stash on test"), Peer::new("phone", "Test phone"));
    seed_space(&standin, &sid, 1, &k1, &[&me, &phone]);
    seed_computer(&dir, &me, &sid, 1, &[(1, &k1)], &[&phone], None);
    let base = core(&dir, &standin);
    let (_, view) = post(&base, "/api/account/refresh", json!({}));
    assert_eq!((view["linkedOldWay"].clone(), view["phoneName"].clone()), (json!(true), json!("Test phone")));

    let (status, view) = create(&base, "listener_one", PASSWORD);
    assert_eq!(status, 200, "{view}");
    let sp = standin.space(&sid);
    assert_eq!(sp.account.as_ref().unwrap().name, "listener_one");
    assert_eq!(sp.ids().len(), 2, "nothing moved");
    // The account opens the key the phone already has, for both devices.
    let (k, epoch, members) = space_key(&standin, "listener_one", PASSWORD);
    assert_eq!((k, epoch), (k1, 1));
    let mut both = vec![me.id.clone(), phone.id.clone()];
    both.sort();
    assert_eq!(members, both);
    assert_eq!(standin.calls("POST", "/account")[0].body["space"], json!({ "id": sid }));
}

#[test]
fn a_space_that_already_has_an_account_is_signed_in_to_not_made_into_another() {
    let standin = Standin::new();
    let (_, sid) = made("has-a", &standin, "listener_one");
    // A second computer added to that space by a phone's code, not signed in.
    let dir = scratch("account", "has-b");
    let other = Peer::new("desktop", "Stash on another");
    let (k, _, _) = space_key(&standin, "listener_one", PASSWORD);
    {
        let mut w = standin.world();
        let time = w.time;
        w.spaces.get_mut(&sid).unwrap().devices.push(other.dev(&sid, 1, &k, time));
    }
    seed_computer(&dir, &other, &sid, 1, &[(1, &k)], &[], None);
    let base = core(&dir, &standin);
    let (_, view) = post(&base, "/api/account/refresh", json!({}));
    assert_eq!((view["spaceAccount"].clone(), view["linkedOldWay"].clone()), (json!("listener_one"), json!(false)));
    let (status, err) = create(&base, "listener_two", PASSWORD);
    assert_eq!((status, err["code"].clone()), (400, json!("linked")), "{err}");
    assert_eq!(err["message"], "This computer is linked to devices that already have an account. Sign in to it instead.");
}

#[test]
fn a_computer_added_to_an_account_s_space_by_a_code_is_told_so_without_a_refresh() {
    // The window is never asked to read the space first: the core reads it as it starts, and keeps what it said.
    let standin = Standin::new();
    let (_, sid) = made("known-a", &standin, "listener_one");
    let dir = scratch("account", "known-b");
    let other = Peer::new("desktop", "Stash on another");
    let (k, _, _) = space_key(&standin, "listener_one", PASSWORD);
    {
        let mut w = standin.world();
        let time = w.time;
        w.spaces.get_mut(&sid).unwrap().devices.push(other.dev(&sid, 1, &k, time));
    }
    seed_computer(&dir, &other, &sid, 1, &[(1, &k)], &[], None);
    let base = core(&dir, &standin);
    wait_until("the space's account is known", || get(&base, "/api/account").1["spaceAccount"] == "listener_one");
    let (_, view) = get(&base, "/api/account");
    assert_eq!((view["linkedOldWay"].clone(), view["signedIn"].clone()), (json!(false), json!(false)));
}

#[test]
fn a_computer_linked_the_old_way_is_told_so_without_a_refresh() {
    let standin = Standin::new();
    let dir = scratch("account", "old-known");
    let sid = format!("s_{}", stash_core::link::crypto::b64u(&random_bytes(16)));
    let k1 = random_bytes(32);
    let (me, phone) = (Peer::new("desktop", "Stash on test"), Peer::new("phone", "Test phone"));
    seed_space(&standin, &sid, 1, &k1, &[&me, &phone]);
    seed_computer(&dir, &me, &sid, 1, &[(1, &k1)], &[&phone], None);
    let base = core(&dir, &standin);
    let (_, view) = get(&base, "/api/account");
    assert_eq!((view["linkedOldWay"].clone(), view["phoneName"].clone()), (json!(true), json!("Test phone")));
    // The core read the space as it started (nobody asked it to): what it says of its account is kept with the link.
    wait_until("the space was read at start", || !standin.calls("GET", &format!("/spaces/{sid}")).is_empty());
}

#[test]
fn the_recovery_code_is_saved_as_a_file_where_the_listener_chose() {
    let standin = Standin::new();
    let dir = scratch("account", "code-file");
    let file = dir.join("picked").join("stash-recovery-code.txt");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let base = core_saving_code_to(&dir, &standin, &file);
    // Nothing on screen: nothing to save.
    let (status, err) = post(&base, "/api/account/recovery/file", json!({}));
    assert_eq!((status, err["code"].clone()), (400, json!("failed")));
    assert!(!file.exists());

    assert_eq!(create(&base, "listener_one", PASSWORD).0, 200);
    let (_, shown) = post(&base, "/api/account/recovery/new", json!({}));
    let code = shown["code"].as_str().unwrap().to_string();
    let (status, view) = post(&base, "/api/account/recovery/file", json!({}));
    assert_eq!((status, view["saved"].clone(), view["codeShown"].clone()), (200, json!(true), json!(true)), "{view}");
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.starts_with("Stash recovery code\n\nStash name: listener_one\n"), "{text}");
    assert!(text.contains(&format!("Recovery code: {code}\n")), "the code as shown, in its groups");
    // Saving the file registers nothing: only "I've saved it" does.
    assert!(standin.world().accounts.by_name["listener_one"].rec_hash.is_none());
    assert_eq!(post(&base, "/api/account/recovery/save", json!({})).0, 200);
    // Registered: the code is no longer held, so there is nothing to write again.
    std::fs::remove_file(&file).unwrap();
    assert_eq!(post(&base, "/api/account/recovery/file", json!({})).0, 400);
    assert!(!file.exists());
}

#[test]
fn fix_5_a_taken_name_goes_back_to_the_name_with_the_password_and_its_keys_kept() {
    let standin = Standin::new();
    made("taken-a", &standin, "listener_one");
    let base = core(&scratch("account", "taken-b"), &standin);
    // A reserved name is answered before anything is asked.
    let (_, err) = create(&base, "admin", PASSWORD);
    assert_eq!((err["code"].clone(), err["message"].clone()), (json!("taken"), json!("That name is taken. Try another.")));
    assert_eq!(standin.calls("POST", "/account").len(), 1);

    let (_, err) = create(&base, "listener_one", PASSWORD);
    assert_eq!((err["code"].clone(), err["message"].clone(), err.get("maybeMine").cloned()), (json!("taken"), json!("That name is taken. Try another."), None));
    let (status, view) = create(&base, "listener_two", PASSWORD);
    assert_eq!(status, 200, "{view}");
    // The second try is the same Argon2id result: the same salt and proof, only the name differs.
    let tries = standin.calls("POST", "/account");
    let (first, second) = (&tries[1].body, &tries[2].body);
    assert_eq!((first["name"].as_str(), second["name"].as_str()), (Some("listener_one"), Some("listener_two")));
    assert_eq!(first["kdf"], second["kdf"]);
    assert_eq!(first["authKey"], second["authKey"]);
    assert_eq!(first["pub"], second["pub"]);
}

#[test]
fn leaving_the_sign_up_wipes_what_the_password_made() {
    let standin = Standin::new();
    made("discard-a", &standin, "listener_one");
    let base = core(&scratch("account", "discard-b"), &standin);
    create(&base, "listener_one", PASSWORD);
    post(&base, "/api/account/discard", json!({}));
    let (status, _) = create(&base, "listener_two", PASSWORD);
    assert_eq!(status, 200);
    let tries = standin.calls("POST", "/account");
    assert_ne!(tries[1].body["kdf"]["salt"], tries[2].body["kdf"]["salt"], "derived again from nothing kept");
    assert_ne!(tries[1].body["pub"], tries[2].body["pub"]);
}

#[test]
fn fix_6_a_sign_up_whose_answer_was_lost_is_sent_again_as_it_was() {
    let standin = Standin::new();
    let base = core(&scratch("account", "lost-create"), &standin);
    standin.lose("POST", "/account");
    let (_, err) = create(&base, "listener_one", PASSWORD);
    assert_eq!(err["code"], "offline", "{err}");
    assert!(standin.world().accounts.by_name.contains_key("listener_one"), "it landed");
    // The same request again: answered as the first time, and this computer is in.
    let (status, view) = create(&base, "listener_one", PASSWORD);
    assert_eq!((status, view["signedIn"].clone()), (200, json!(true)), "{view}");
    let tries = standin.calls("POST", "/account");
    assert_eq!(tries[0].body, tries[1].body);
    assert_eq!(standin.world().spaces.len(), 1, "one space, not two");
}

#[test]
fn a_taken_name_right_after_a_lost_sign_up_may_be_the_listener_s_own() {
    let standin = Standin::new();
    let base = core(&scratch("account", "maybe-mine"), &standin);
    standin.lose("POST", "/account");
    create(&base, "listener_one", PASSWORD);
    // Left and started again with another password: not the same request, so `taken`, which may be the listener's own.
    post(&base, "/api/account/discard", json!({}));
    let (_, err) = create(&base, "listener_one", OTHER_PASSWORD);
    assert_eq!(err["code"], "taken");
    assert_eq!(err["maybeMine"], true);
    assert_eq!(err["message"], "That name is taken. If you just made this account, sign in with it.");
    // It is: signing in with the first password works.
    let (status, view) = sign_in(&base, "listener_one", PASSWORD);
    assert_eq!((status, view["signedIn"].clone()), (200, json!(true)), "{view}");
}

#[test]
fn the_password_rules_are_checked_before_anything_is_asked() {
    let standin = Standin::new();
    let base = core(&scratch("account", "rules"), &standin);
    let words = |p: &str| create(&base, "listener_one", p).1["message"].as_str().unwrap_or_default().to_string();
    assert_eq!(words("short"), "Use 10 characters or more.");
    assert_eq!(words("Listener_One"), "Your password can't be your Stash name.");
    assert_eq!(words("password123"), "That one is too common. Try another.");
    assert_eq!(create(&base, "Not A Name", PASSWORD).1["code"], "name");
    assert!(standin.log().is_empty(), "{:?}", standin.log());
}

#[test]
fn fix_7_the_window_leaving_mid_sign_up_does_not_stop_it() {
    let standin = Standin::new();
    let base = core(&scratch("account", "leave"), &standin);
    standin.world().slow.push(("POST".into(), "/account".into(), 1_500));
    // The window gives up on the request; the core finishes and stores the account all the same.
    assert!(post_and_leave(&base, "/api/account/create", json!({ "name": "listener_one", "password": PASSWORD, "share": false }), 300).is_none());
    wait_until("signed in", || get(&base, "/api/account").1["signedIn"] == true);
    assert_eq!(get(&base, "/api/account").1["record"]["on"], false);
}

#[test]
fn offline_nothing_is_asked_and_the_window_is_told_why() {
    let standin = Standin::new();
    let base = core(&scratch("account", "offline"), &standin);
    assert_eq!(post(&base, "/api/offline", json!({ "offline": true })).0, 200);
    let (_, err) = create(&base, "listener_one", PASSWORD);
    assert_eq!((err["code"].clone(), err["message"].clone()), (json!("offline"), json!("Stash is set to work offline. Signing in needs the internet.")));
    assert_eq!(sign_in(&base, "listener_one", PASSWORD).1["code"], "offline");
    assert!(standin.log().is_empty());
    post(&base, "/api/offline", json!({ "offline": false }));
}

#[test]
fn without_accounts_the_core_says_so_and_nothing_else_answers() {
    let standin = Standin::new();
    let base = core_without_accounts(&scratch("account", "off"), &standin);
    assert_eq!(get(&base, "/api/account"), (200, json!({ "available": false })));
    assert_eq!(create(&base, "listener_one", PASSWORD).0, 404);
}

// ------------------------------------------------------------------------------------------------ sign in (§3.2)

#[test]
fn signing_in_with_the_password_joins_the_account_s_space_and_opens_it() {
    let standin = Standin::new();
    let (first, sid) = made("signin-a", &standin, "listener_one");
    let base = core(&scratch("account", "signin-b"), &standin);
    let (status, view) = sign_in(&base, "listener_one", PASSWORD);
    assert_eq!(status, 200, "{view}");
    assert_eq!((view["signedIn"].clone(), view["mustSetPassword"].clone()), (json!(true), json!(false)));
    let sp = standin.space(&sid);
    assert_eq!(sp.ids().len(), 2);
    // Its label is under the space key, and both computers list each other.
    let (k, _, _) = space_key(&standin, "listener_one", PASSWORD);
    let second = sp.devices[1].id.clone();
    assert_eq!(sp.devices[1].kind, "desktop");
    assert!(label_name(&standin, &sid, &second, &k).starts_with("Stash on"));
    let (_, link) = post(&base, "/api/link/refresh", json!({}));
    assert_eq!(link["devices"].as_array().unwrap().len(), 2, "{link}");
    assert!(link["devices"].as_array().unwrap().iter().all(|d| d["status"] == "ok"));
    let (_, link) = post(&first, "/api/link/refresh", json!({}));
    assert_eq!(link["devices"].as_array().unwrap().len(), 2);
    // One login, one join with its ticket.
    assert_eq!(standin.calls("POST", "/account/login").len(), 1);
    assert_eq!(standin.calls("POST", &format!("/spaces/{sid}/join")).len(), 1);
}

#[test]
fn a_wrong_password_is_one_answer_and_five_ask_to_wait() {
    let standin = Standin::new();
    made("wrong-a", &standin, "listener_one");
    let base = core(&scratch("account", "wrong-b"), &standin);
    for _ in 0..4 {
        let (_, err) = sign_in(&base, "listener_one", OTHER_PASSWORD);
        assert_eq!((err["code"].clone(), err["message"].clone()), (json!("denied"), json!("That name and password don't match.")));
    }
    // A name nobody has is answered the same.
    assert_eq!(sign_in(&base, "nobody_here", OTHER_PASSWORD).1["message"], "That name and password don't match.");
    assert_eq!(sign_in(&base, "listener_one", OTHER_PASSWORD).1["code"], "denied");
    let (_, err) = sign_in(&base, "listener_one", PASSWORD);
    assert_eq!((err["code"].clone(), err["retryAfter"].clone()), (json!("wait"), json!(60)), "{err}");
    assert_eq!(err["message"], "Too many tries. Try again in 1 minute.");
    assert_eq!(get(&base, "/api/account").1["signedIn"], false);
}

#[test]
fn the_recovery_code_signs_in_and_a_new_password_comes_first() {
    let standin = Standin::new();
    let (first, _) = made("code-a", &standin, "listener_one");
    let code = post(&first, "/api/account/recovery/new", json!({})).1["code"].as_str().unwrap().to_string();
    post(&first, "/api/account/recovery/save", json!({}));
    let base = core(&scratch("account", "code-b"), &standin);
    // Typed as people type it: lower case, spaces for dashes.
    let typed = code.to_lowercase().replace('-', " ");
    let (status, view) = post(&base, "/api/account/signin", json!({ "name": "listener_one", "code": typed }));
    assert_eq!(status, 200, "{view}");
    assert_eq!(view["mustSetPassword"], true);
    let wrong = post(&base, "/api/account/signin", json!({ "name": "listener_one", "code": "AAAA-AAAA-AAAA-AAAA-AAAA-AAAA" }));
    assert_eq!(wrong.1["message"], "That name and recovery code don't match.");

    let (status, view) = post(&base, "/api/account/password", json!({ "password": OTHER_PASSWORD }));
    assert_eq!(status, 200, "{view}");
    assert_eq!((view["mustSetPassword"].clone(), view["passwordChanged"].clone()), (json!(false), json!(false)));
    // The new password opens the same account key; the old one no longer signs in.
    let public = standin.world().accounts.by_name["listener_one"].public.clone();
    assert_eq!(account_key(&standin, "listener_one", OTHER_PASSWORD).public, stash_core::link::crypto::unb64(&public).unwrap());
    let third = core(&scratch("account", "code-c"), &standin);
    assert_eq!(sign_in(&third, "listener_one", PASSWORD).1["code"], "denied");
    assert_eq!(sign_in(&third, "listener_one", OTHER_PASSWORD).0, 200);
    // The first computer hears of it once; this one, which changed it, never.
    let (_, view) = post(&first, "/api/account/refresh", json!({}));
    assert_eq!(view["passwordChanged"], true);
    let (_, view) = post(&first, "/api/account/password-changed/seen", json!({}));
    assert_eq!(view["passwordChanged"], false);
    assert_eq!(post(&first, "/api/account/refresh", json!({})).1["passwordChanged"], false);
    assert_eq!(post(&base, "/api/account/refresh", json!({})).1["passwordChanged"], false);
}

#[test]
fn while_another_device_signs_out_everywhere_there_is_nothing_to_open_for_a_moment() {
    let standin = Standin::new();
    let (_, sid) = made("pending-a", &standin, "listener_one");
    // The reset reached the account and not its space.
    standin.world().accounts.by_name.get_mut("listener_one").unwrap().key_epoch = 2;
    let base = core(&scratch("account", "pending-b"), &standin);
    let (_, err) = sign_in(&base, "listener_one", PASSWORD);
    assert_eq!(err["code"], "pending", "{err}");
    assert_eq!(err["message"], "Your Stash is being signed out on another device. Try again in a minute.");
    assert_eq!(standin.space(&sid).ids().len(), 1, "nothing joined");
}

#[test]
fn a_key_that_moved_before_the_join_signs_in_again() {
    let standin = Standin::new();
    let (_, sid) = made("epoch-a", &standin, "listener_one");
    let base = core(&scratch("account", "epoch-b"), &standin);
    standin.queue("POST", &format!("/spaces/{sid}/join"), 409, "epoch", json!({ "epoch": 1 }));
    let (status, view) = sign_in(&base, "listener_one", PASSWORD);
    assert_eq!(status, 200, "{view}");
    assert_eq!(standin.calls("POST", "/account/login").len(), 2);
    // A sign-up asks for no parameters (it makes them): two `start`s, one per try, and one Argon2id run between them.
    assert_eq!(standin.calls("POST", "/account/start").len(), 2);
}

#[test]
fn fix_6_a_join_whose_answer_was_lost_leaves_no_ghost_device() {
    let standin = Standin::new();
    let (_, sid) = made("ghost-a", &standin, "listener_one");
    let base = core(&scratch("account", "ghost-b"), &standin);
    standin.lose("POST", &format!("/spaces/{sid}/join"));
    let (status, view) = sign_in(&base, "listener_one", PASSWORD);
    assert_eq!((status, view["signedIn"].clone()), (200, json!(true)), "{view}");
    // The join landed; the second sign-in's join was `member`, and adopted: the same device, no third one.
    assert_eq!(standin.space(&sid).ids().len(), 2);
    assert_eq!(standin.calls("POST", &format!("/spaces/{sid}/join")).len(), 2);
    let joined: Vec<String> = standin.calls("POST", &format!("/spaces/{sid}/join")).iter().map(|c| c.auth.clone().unwrap()).collect();
    assert_eq!(joined[0], joined[1], "the device stored before the request named it");
}

#[test]
fn a_computer_linked_the_old_way_leaves_that_link_only_once_the_account_is_stored() {
    let standin = Standin::new();
    let (_, account_sid) = made("move-a", &standin, "listener_one");
    let dir = scratch("account", "move-b");
    let old = format!("s_{}", stash_core::link::crypto::b64u(&random_bytes(16)));
    let k = random_bytes(32);
    let (me, phone) = (Peer::new("desktop", "Stash on test"), Peer::new("phone", "Test phone"));
    seed_space(&standin, &old, 1, &k, &[&me, &phone]);
    seed_computer(&dir, &me, &old, 1, &[(1, &k)], &[&phone], None);
    let base = core(&dir, &standin);
    let (_, view) = post(&base, "/api/account/refresh", json!({}));
    assert_eq!(view["linkedOldWay"], true);

    let (status, view) = sign_in(&base, "listener_one", PASSWORD);
    assert_eq!(status, 200, "{view}");
    assert_eq!(view["linkedOldWay"], false);
    // Joined the account's space, then left the old one: in that order.
    let log = standin.log();
    let joined = log.iter().position(|c| *c == format!("POST /spaces/{account_sid}/join")).unwrap();
    let left = log.iter().position(|c| *c == format!("DELETE /spaces/{old}/devices/me")).unwrap();
    assert!(joined < left, "{log:?}");
    assert!(standin.space(&old).device(&me.id).is_none());
    assert!(standin.space(&account_sid).device(&me.id).is_some(), "the same device");
}

#[test]
fn a_full_account_is_said_plainly() {
    let standin = Standin::new();
    made("full-a", &standin, "listener_one");
    standin.world().accounts.account_browsers = 1;
    let base = core(&scratch("account", "full-b"), &standin);
    let (_, err) = sign_in(&base, "listener_one", PASSWORD);
    assert_eq!(err["message"], "Your account already has 7 browsers and computers. Sign one out first, then sign in here.");
}

#[test]
fn an_older_server_s_sign_in_is_finished_from_the_space() {
    let standin = Standin::new();
    made("older-a", &standin, "listener_one");
    standin.world().accounts.older_answers = true;
    let base = core(&scratch("account", "older-b"), &standin);
    let (status, view) = sign_in(&base, "listener_one", PASSWORD);
    assert_eq!((status, view["signedIn"].clone()), (200, json!(true)), "{view}");
}

// ------------------------------------------------------------------------------------------------ signed in (§3.3)

#[test]
fn the_listening_choice_is_stored_with_the_account() {
    let standin = Standin::new();
    let (base, _) = made("record", &standin, "listener_one");
    let (_, view) = post(&base, "/api/account/record", json!({ "on": false }));
    assert_eq!(view["record"], json!({ "on": false, "wording": "2026-11-28" }));
    assert_eq!(standin.world().accounts.by_name["listener_one"].record.as_ref().unwrap()["on"], false);
}

#[test]
fn sign_out_everywhere_leaves_this_computer_alone_on_a_new_key() {
    let standin = Standin::new();
    let (first, sid) = made("everywhere-a", &standin, "listener_one");
    post(&first, "/api/account/recovery/new", json!({}));
    post(&first, "/api/account/recovery/save", json!({}));
    let second = core(&scratch("account", "everywhere-b"), &standin);
    sign_in(&second, "listener_one", PASSWORD);
    assert_eq!(standin.space(&sid).ids().len(), 2);

    let (status, view) = post(&first, "/api/account/everywhere", json!({ "password": OTHER_PASSWORD }));
    assert_eq!(status, 200, "{view}");
    assert_eq!((view["hadCode"].clone(), view["recovery"].clone(), view["unfinished"].clone()), (json!(true), json!(false), json!(false)));
    // The other computer is out, the key rotated by this one, sealed to the new account key the new password opens.
    let sp = standin.space(&sid);
    assert_eq!((sp.ids().len(), sp.epoch, sp.rotation_due), (1, 2, false));
    assert_eq!(sp.account.as_ref().unwrap().key_epoch, 2);
    let (_, epoch, members) = space_key(&standin, "listener_one", OTHER_PASSWORD);
    assert_eq!((epoch, members), (2, vec![me_of(&standin, &sid)]));
    assert_eq!(standin.calls("POST", &format!("/spaces/{sid}/rotate"))[0].body["accountEpoch"], 2);
    // This computer: still signed in, no note; the other: signed out, said once.
    let (_, view) = post(&first, "/api/account/refresh", json!({}));
    assert_eq!((view["signedIn"].clone(), view["passwordChanged"].clone()), (json!(true), json!(false)));
    assert_eq!(get(&first, "/api/link").1["notice"], Value::Null);
    let (_, view) = post(&second, "/api/account/refresh", json!({}));
    assert_eq!(view["signedIn"], false);
    assert_eq!(get(&second, "/api/link").1["notice"], SIGNED_OUT);
}

#[test]
fn fix_4_deleting_the_account_keeps_the_library_and_says_nothing_of_being_signed_out() {
    let standin = Standin::new();
    let (first, sid) = made("delete-a", &standin, "listener_one");
    let second = core(&scratch("account", "delete-b"), &standin);
    sign_in(&second, "listener_one", PASSWORD);
    let (_, err) = post(&first, "/api/account/delete", json!({ "password": OTHER_PASSWORD }));
    assert_eq!(err["message"], "That password doesn't match.");
    let (status, view) = post(&first, "/api/account/delete", json!({ "password": PASSWORD }));
    assert_eq!(status, 200, "{view}");
    assert_eq!((view["signedIn"].clone(), view["linked"].clone()), (json!(false), json!(false)));
    assert_eq!(get(&first, "/api/link").1["notice"], Value::Null, "its own deletion");
    assert!(!standin.world().accounts.by_name.contains_key("listener_one"));
    assert!(!standin.world().spaces.contains_key(&sid));
    // The name is held: a new account can't take it for a while.
    let third = core(&scratch("account", "delete-c"), &standin);
    assert_eq!(create(&third, "listener_one", PASSWORD).1["code"], "taken");
    // The other computer: signed out, said once.
    post(&second, "/api/account/refresh", json!({}));
    assert_eq!(get(&second, "/api/link").1["notice"], SIGNED_OUT);
    assert_eq!(get(&first, "/api/counts").0, 200);
}

#[test]
fn fix_4_signing_out_of_this_computer_leaves_the_account_and_says_nothing_of_it() {
    let standin = Standin::new();
    let (first, sid) = made("signout-a", &standin, "listener_one");
    let (status, view) = post(&first, "/api/account/signout", json!({}));
    assert_eq!(status, 200, "{view}");
    assert_eq!((view["signedIn"].clone(), view["linked"].clone()), (json!(false), json!(false)));
    assert_eq!(get(&first, "/api/link").1["notice"], Value::Null);
    assert!(standin.world().accounts.by_name.contains_key("listener_one"));
    assert!(standin.space(&sid).ids().is_empty(), "an account's space outlives its last device");
    // And signing in again brings it back.
    assert_eq!(sign_in(&first, "listener_one", PASSWORD).1["signedIn"], true);
}

// ------------------------------------------------------------------------------------------------ the fixes (§3.4)

#[test]
fn fix_1_a_sign_out_everywhere_that_got_no_answer_tries_the_same_key_pair_again() {
    let standin = Standin::new();
    let (base, _) = made("fix1-unanswered", &standin, "listener_one");
    // Refused with a 5xx: it may have landed for all this computer knows.
    standin.queue("POST", "/account/reset", 503, "unavailable", json!({}));
    let (_, err) = post(&base, "/api/account/everywhere", json!({ "password": OTHER_PASSWORD }));
    assert_eq!(err["code"], "failed", "{err}");
    assert_eq!(get(&base, "/api/account").1["unfinished"], true);
    let (status, view) = post(&base, "/api/account/everywhere", json!({ "password": OTHER_PASSWORD }));
    assert_eq!(status, 200, "{view}");
    let tries = standin.calls("POST", "/account/reset");
    assert_eq!(tries.len(), 2);
    assert_eq!(tries[0].body["pub"], tries[1].body["pub"], "the pair stored before the first try");
    assert_eq!(view["unfinished"], false);
    assert_eq!(account_key(&standin, "listener_one", OTHER_PASSWORD).public, stash_core::link::crypto::unb64(tries[0].body["pub"].as_str().unwrap()).unwrap());
}

#[test]
fn fix_1_a_lost_sign_out_everywhere_is_taken_up_when_the_space_names_its_key() {
    let standin = Standin::new();
    let (base, sid) = made("fix1-lost", &standin, "listener_one");
    standin.lose("POST", "/account/reset");
    let (_, err) = post(&base, "/api/account/everywhere", json!({ "password": OTHER_PASSWORD }));
    assert_eq!(err["code"], "offline");
    assert_eq!(get(&base, "/api/account").1["unfinished"], true);
    // The space now names key 2: the pending pair is the account's, and the rotation that was due is sealed to it.
    let (_, link) = post(&base, "/api/link/refresh", json!({}));
    assert_eq!(link["problem"], Value::Null, "{link}");
    let (_, view) = get(&base, "/api/account");
    assert_eq!((view["unfinished"].clone(), view["stale"].clone()), (json!(false), json!(false)));
    let sp = standin.space(&sid);
    assert_eq!((sp.epoch, sp.rotation_due), (2, false));
    assert_eq!(space_key(&standin, "listener_one", OTHER_PASSWORD).1, 2);
}

#[test]
fn fix_1_and_2_a_half_done_reset_is_not_taken_up_from_the_account_alone() {
    let standin = Standin::new();
    let (base, sid) = made("fix1-half", &standin, "listener_one");
    standin.world().accounts.half_reset = true;
    let (_, err) = post(&base, "/api/account/everywhere", json!({ "password": OTHER_PASSWORD }));
    assert_eq!(err["code"], "failed", "{err}");
    // The account has key 2, the space still 1: nothing is sealed with either until the reset is done again.
    post(&base, "/api/link/refresh", json!({}));
    assert_eq!(get(&base, "/api/account").1["unfinished"], true);
    let (_, err) = post(&base, "/api/account/password", json!({ "password": "marigold-window-9" }));
    assert_eq!(err["code"], "unfinished", "{err}");
    assert_eq!(err["message"], "Your last \u{201c}Sign out everywhere\u{201d} didn\u{2019}t finish. Do it again first.");
    assert!(standin.calls("PUT", "/account/password").is_empty());
    let (status, view) = post(&base, "/api/account/everywhere", json!({ "password": OTHER_PASSWORD }));
    assert_eq!(status, 200, "{view}");
    let tries = standin.calls("POST", "/account/reset");
    assert_eq!(tries[0].body["pub"], tries[1].body["pub"]);
    assert_eq!(standin.space(&sid).account.as_ref().unwrap().key_epoch, 3);
    assert_eq!(space_key(&standin, "listener_one", OTHER_PASSWORD).1, 2);
}

#[test]
fn fix_2_a_stale_record_seals_no_vault() {
    let standin = Standin::new();
    let (first, sid) = made("fix2-a", &standin, "listener_one");
    let second = core(&scratch("account", "fix2-b"), &standin);
    sign_in(&second, "listener_one", PASSWORD);
    // The other computer's reset stops half way: the account is on its new key, the space still names the old one, and this
    // computer, still a member, holds a key that is no longer the account's.
    standin.world().accounts.half_reset = true;
    post(&second, "/api/account/everywhere", json!({ "password": OTHER_PASSWORD }));
    assert_eq!(standin.space(&sid).ids().len(), 2);
    post(&first, "/api/account/recovery/new", json!({}));
    let (_, err) = post(&first, "/api/account/recovery/save", json!({}));
    assert_eq!(err["code"], "stale", "{err}");
    assert!(standin.calls("PUT", "/account/recovery").is_empty(), "no vault sealed with the old key");
    assert_eq!(get(&first, "/api/account").1["stale"], true);
    assert_eq!(post(&first, "/api/account/password", json!({ "password": "marigold-window-9" })).1["code"], "stale");
    assert!(standin.calls("PUT", "/account/password").is_empty());
}

#[test]
fn fix_3_a_reset_whose_answer_named_no_time_is_adopted_without_the_note() {
    let standin = Standin::new();
    let (base, _) = made("fix3", &standin, "listener_one");
    standin.world().accounts.older_answers = true;
    let (status, _) = post(&base, "/api/account/everywhere", json!({ "password": OTHER_PASSWORD }));
    assert_eq!(status, 200);
    let (_, view) = post(&base, "/api/account/refresh", json!({}));
    assert_eq!(view["passwordChanged"], false, "its own change");
    // A later change elsewhere is said.
    {
        let mut w = standin.world();
        let t = w.time + 10_000;
        w.accounts.by_name.get_mut("listener_one").unwrap().pw_changed_at = t;
    }
    assert_eq!(post(&base, "/api/account/refresh", json!({})).1["passwordChanged"], true);
}

#[test]
fn unlinking_the_old_way_signs_out_too() {
    let standin = Standin::new();
    let (base, _) = made("fix-orphan", &standin, "listener_one");
    // The link is dropped another way (the old link screen's Unlink): the record goes with it.
    post(&base, "/api/link/unlink", json!({}));
    let (_, view) = get(&base, "/api/account");
    assert_eq!((view["signedIn"].clone(), view["name"].clone()), (json!(false), Value::Null));
}

#[test]
fn fix_3_a_new_password_on_another_computer_is_said_once_and_its_own_never() {
    let standin = Standin::new();
    let (first, _) = made("pwnote-a", &standin, "listener_one");
    let second = core(&scratch("account", "pwnote-b"), &standin);
    sign_in(&second, "listener_one", PASSWORD);
    assert_eq!(post(&second, "/api/account/password", json!({ "password": OTHER_PASSWORD })).0, 200);
    assert_eq!(post(&second, "/api/account/refresh", json!({})).1["passwordChanged"], false);
    // Read through the space too (the link's read), not only the account's page.
    let (_, _) = post(&first, "/api/link/refresh", json!({}));
    assert_eq!(get(&first, "/api/account").1["passwordChanged"], true);
}

#[test]
fn signed_in_this_computer_shows_no_code_for_a_phone() {
    let standin = Standin::new();
    let (base, _) = made("no-code", &standin, "listener_one");
    // A code would have this computer join whichever phone scans it and leave the account's space (D16).
    let (_, view) = post(&base, "/api/link/pair", json!({}));
    assert_eq!(view["pair"]["step"], "error");
    assert_eq!(view["pair"]["message"], "To use a phone as the remote, sign in to your Stash on it.");
    assert!(standin.calls("POST", "/desktop/pair").is_empty());
}

/// What the computer in `dir` keeps, held open by another program with no sharing: no write gets through while it is held.
#[cfg(windows)]
fn held(dir: &std::path::Path) -> std::fs::File {
    use std::os::windows::fs::OpenOptionsExt as _;
    std::fs::OpenOptions::new().read(true).share_mode(0).open(dir.join("stash-sync.dat")).unwrap()
}

#[cfg(windows)]
#[test]
fn a_sign_in_that_can_t_be_kept_leaves_nothing_behind_and_the_old_link_stays() {
    let standin = Standin::new();
    let (_, account_sid) = made("unkept-a", &standin, "listener_one");
    let dir = scratch("account", "unkept-b");
    let old = format!("s_{}", stash_core::link::crypto::b64u(&random_bytes(16)));
    let k = random_bytes(32);
    let (me, phone) = (Peer::new("desktop", "Stash on test"), Peer::new("phone", "Test phone"));
    seed_space(&standin, &old, 1, &k, &[&me, &phone]);
    seed_computer(&dir, &me, &old, 1, &[(1, &k)], &[&phone], None);
    let base = core(&dir, &standin);
    assert_eq!(post(&base, "/api/account/refresh", json!({})).1["linkedOldWay"], true);

    // The sign-in can't be written: not signed in, and the link it was in is not left.
    let lock = held(&dir);
    let (status, err) = sign_in(&base, "listener_one", PASSWORD);
    drop(lock);
    assert_eq!((status, err["message"].as_str()), (400, Some("Stash couldn't save this on your computer. Try again.")), "{err}");
    assert!(standin.calls("DELETE", &format!("/spaces/{old}/devices/me")).is_empty(), "left the old link");
    assert!(standin.space(&old).device(&me.id).is_some());
    let (_, view) = get(&base, "/api/account");
    assert_eq!((view["signedIn"].clone(), view["linkedOldWay"].clone()), (json!(false), json!(true)), "{view}");

    // Again, once it can be written: in, as the same device, and only then out of the old link.
    let (status, view) = sign_in(&base, "listener_one", PASSWORD);
    assert_eq!(status, 200, "{view}");
    assert!(standin.space(&account_sid).device(&me.id).is_some());
    assert!(standin.space(&old).device(&me.id).is_none());
}

#[cfg(windows)]
#[test]
fn a_sign_out_everywhere_whose_new_key_can_t_be_kept_is_never_sent() {
    let standin = Standin::new();
    let dir = scratch("account", "unkept-reset");
    let base = core(&dir, &standin);
    let (status, view) = create(&base, "listener_one", PASSWORD);
    assert_eq!(status, 200, "{view}");
    let lock = held(&dir);
    let (status, err) = post(&base, "/api/account/everywhere", json!({ "password": OTHER_PASSWORD }));
    drop(lock);
    assert_eq!((status, err["message"].as_str()), (400, Some("Stash couldn't save this on your computer. Try again.")), "{err}");
    assert!(standin.calls("POST", "/account/reset").is_empty(), "a key only this computer would hold was sent");
    let (_, view) = get(&base, "/api/account");
    assert_eq!((view["signedIn"].clone(), view["unfinished"].clone()), (json!(true), json!(false)), "{view}");
    // Once it can be kept, it goes.
    let (status, view) = post(&base, "/api/account/everywhere", json!({ "password": OTHER_PASSWORD }));
    assert_eq!(status, 200, "{view}");
    assert_eq!(standin.calls("POST", "/account/reset").len(), 1);
}

#[test]
fn a_sign_out_whose_answer_was_lost_is_said_as_this_computer_s_own_when_it_ends() {
    let standin = Standin::new();
    let (first, sid) = made("lost-signout", &standin, "listener_one");
    standin.lose("DELETE", &format!("/spaces/{sid}/devices/me"));
    let (status, err) = post(&first, "/api/account/signout", json!({}));
    assert_eq!((status, err["message"].as_str()), (400, Some("Couldn't sign out. Try again.")), "{err}");
    // It landed: the next read finds this computer out. Its own sign-out, said as such, never "signed out" by another device.
    let (_, view) = post(&first, "/api/link/refresh", json!({}));
    assert_eq!(view["linked"], false, "{view}");
    assert_eq!((view["notice"].clone(), view["noticeKind"].clone()), (json!("Signed out of this computer."), json!("signOut")));
    let (_, view) = post(&first, "/api/link/notice/seen", json!({}));
    assert_eq!((view["notice"].clone(), view["noticeKind"].clone()), (Value::Null, Value::Null));
    assert_eq!(get(&first, "/api/account").1["signedIn"], false);
}

#[test]
fn a_deletion_whose_answer_was_lost_and_whose_space_is_gone_is_never_said_as_done_unconfirmed() {
    let standin = Standin::new();
    let (first, _) = made("lost-delete", &standin, "listener_one");
    standin.lose("DELETE", "/account");
    let (status, err) = post(&first, "/api/account/delete", json!({ "password": PASSWORD }));
    assert_eq!(status, 400, "{err}");
    assert!(!standin.world().accounts.by_name.contains_key("listener_one"), "the deletion landed");
    // The next read finds this computer out of the space. The service answers alike for a space that went with its account and
    // a computer another device signed out, and no account route can say which now: only what is sure is said.
    let (_, view) = post(&first, "/api/link/refresh", json!({}));
    assert_eq!(view["linked"], false, "{view}");
    assert_eq!((view["notice"].clone(), view["noticeKind"].clone()), (json!(DELETE_UNSURE), json!("deleteUnsure")));
}

#[test]
fn a_deletion_that_never_landed_then_a_sign_out_by_another_device_is_never_said_as_a_deletion() {
    let standin = Standin::new();
    let (first, sid) = made("unlanded-delete-a", &standin, "listener_one");
    let second = core(&scratch("account", "unlanded-delete-b"), &standin);
    sign_in(&second, "listener_one", PASSWORD);
    let second_id = standin.space(&sid).devices.iter().filter(|d| d.kind == "desktop").nth(1).unwrap().id.clone();
    // The deletion never reached the account (a 503 before it), and the first computer signs this one out before it reads the
    // space again.
    standin.queue("DELETE", "/account", 503, "unavailable", json!({}));
    let (status, _) = post(&second, "/api/account/delete", json!({ "password": PASSWORD }));
    assert_eq!(status, 400);
    let (_, view) = post(&first, "/api/link/remove", json!({ "id": second_id }));
    assert_eq!(view["problem"], Value::Null, "{view}");
    let (_, view) = post(&second, "/api/link/refresh", json!({}));
    // Before: "Your Stash account is deleted.", while the account is there.
    assert!(standin.world().accounts.by_name.contains_key("listener_one"));
    assert_eq!((view["linked"].clone(), view["notice"].clone()), (json!(false), json!(DELETE_UNSURE)), "{view}");

    // Read as a member first: an account route says the account is there, the mark goes, and a later sign-out by another
    // device is said as one.
    let third = core(&scratch("account", "unlanded-delete-c"), &standin);
    sign_in(&third, "listener_one", PASSWORD);
    let third_id = standin.space(&sid).devices.last().unwrap().id.clone();
    standin.queue("DELETE", "/account", 503, "unavailable", json!({}));
    let (status, _) = post(&third, "/api/account/delete", json!({ "password": PASSWORD }));
    assert_eq!(status, 400);
    let (_, view) = post(&third, "/api/link/refresh", json!({}));
    assert_eq!((view["linked"].clone(), view["notice"].clone()), (json!(true), Value::Null), "{view}");
    post(&first, "/api/link/remove", json!({ "id": third_id }));
    let (_, view) = post(&third, "/api/link/refresh", json!({}));
    assert_eq!((view["notice"].clone(), view["noticeKind"].clone()), (json!(SIGNED_OUT), json!("signedOut")), "{view}");
}

#[test]
fn a_deletion_that_stopped_half_way_is_confirmed_by_an_account_route_never_undone_by_a_read_of_the_space() {
    let standin = Standin::new();
    let (first, sid) = made("half-delete", &standin, "listener_one");
    let me = me_of(&standin, &sid);
    standin.world().accounts.half_delete = true;
    let (status, _) = post(&first, "/api/account/delete", json!({ "password": PASSWORD }));
    assert_eq!(status, 400);
    assert!(!standin.world().accounts.by_name.contains_key("listener_one"));
    assert!(standin.space(&sid).device(&me).is_some(), "the space still answers this computer as a member");
    // The next read of the space as a member: before, it cleared the mark and this computer stayed signed in to an account that
    // was gone. Now the account route says it is gone: the deletion is done here, and said so.
    let (_, view) = post(&first, "/api/link/refresh", json!({}));
    assert_eq!((view["linked"].clone(), view["notice"].clone(), view["noticeKind"].clone()), (json!(false), json!("Your Stash account is deleted."), json!("deleted")), "{view}");
    assert!(standin.world().spaces.get(&sid).is_none_or(|sp| sp.device(&me).is_none()), "still in the space");
    assert_eq!(get(&first, "/api/account").1["signedIn"], false);
}

#[test]
fn delete_again_after_one_that_stopped_half_way_finishes_it() {
    let standin = Standin::new();
    let (first, sid) = made("half-delete-again", &standin, "listener_one");
    let me = me_of(&standin, &sid);
    standin.world().accounts.half_delete = true;
    let (status, _) = post(&first, "/api/account/delete", json!({ "password": PASSWORD }));
    assert_eq!(status, 400);
    // Before: answered 404 no_account, and failed again for good.
    let (status, view) = post(&first, "/api/account/delete", json!({ "password": PASSWORD }));
    assert_eq!(status, 200, "{view}");
    assert_eq!(view["signedIn"], false, "{view}");
    assert!(standin.world().spaces.get(&sid).is_none_or(|sp| sp.device(&me).is_none()), "still in the space");
    let (_, link) = get(&first, "/api/link");
    assert_eq!((link["linked"].clone(), link["notice"].clone()), (json!(false), Value::Null), "{link}");
}

#[test]
fn a_sign_out_that_never_landed_leaves_no_mark_and_a_later_removal_is_said_as_one() {
    let standin = Standin::new();
    let (first, sid) = made("unlanded-a", &standin, "listener_one");
    let second = core(&scratch("account", "unlanded-b"), &standin);
    sign_in(&second, "listener_one", PASSWORD);
    let second_id = standin.space(&sid).devices.iter().filter(|d| d.kind == "desktop").nth(1).unwrap().id.clone();
    // The sign-out gets a 503: maybe done, maybe not. It wasn't: the next read finds the computer still in the space.
    standin.queue("DELETE", &format!("/spaces/{sid}/devices/me"), 503, "unavailable", json!({}));
    let (status, _) = post(&second, "/api/account/signout", json!({}));
    assert_eq!(status, 400);
    let (_, view) = post(&second, "/api/link/refresh", json!({}));
    assert_eq!((view["linked"].clone(), view["notice"].clone()), (json!(true), Value::Null), "{view}");
    // Then the first computer signs it out: that is another device's doing, said so.
    let (_, view) = post(&first, "/api/link/remove", json!({ "id": second_id }));
    assert_eq!(view["problem"], Value::Null, "{view}");
    let (_, view) = post(&second, "/api/link/refresh", json!({}));
    assert_eq!((view["notice"].clone(), view["noticeKind"].clone()), (json!(SIGNED_OUT), json!("signedOut")), "{view}");
}

#[test]
fn a_sign_up_s_argon2id_runs_outside_the_sync_lock() {
    use stashd::serve::{Core, Options};
    let standin = Standin::new();
    let dir = scratch("account", "argon-outside");
    // A core whose sign-up derives with the strongest Argon2id the server takes (256 MiB, 10 passes): long enough to see.
    standin::harness::quiet();
    let db = dir.join("library.db");
    stash_core::Library::open(&db).unwrap().set_setting("downloads.folder", &dir.join("Music").to_string_lossy()).unwrap();
    let core = Core::bind(Options { db, ui: None, port: 0, bench_out: None, audio: None, mpv: None, play_counts_between_seconds: None })
        .unwrap()
        .with_sync_transport(Arc::new(standin::Via(Arc::clone(&standin))), "http://127.0.0.1:9")
        .with_accounts(true)
        .with_account_kdf(256 * 1024, 10, 1);
    let base = format!("http://127.0.0.1:{}", core.port());
    std::thread::spawn(move || core.run());

    let started = Instant::now();
    let creating = {
        let base = base.clone();
        std::thread::spawn(move || create(&base, "listener_one", PASSWORD))
    };
    std::thread::sleep(Duration::from_millis(300));
    // Anything else on the link (here a read of it) goes on while the password is derived.
    let asked = Instant::now();
    let (status, _) = post(&base, "/api/link/refresh", json!({}));
    let waited = asked.elapsed();
    let (made, view) = creating.join().unwrap();
    let derived = started.elapsed();
    assert_eq!((status, made), (200, 200), "{view}");
    assert!(waited * 3 < derived, "the link waited {waited:?} of the sign-up's {derived:?}");
}

#[cfg(windows)]
#[test]
fn a_sign_out_or_a_deletion_whose_mark_can_t_be_kept_is_never_sent() {
    let standin = Standin::new();
    let (first, sid) = made("unkept-ending", &standin, "listener_one");
    // What this computer keeps can't be written: the mark that says the ending is its own can't be either, so the request
    // doesn't go (its answer lost, the ending would read at the next start as another device's doing).
    let dir = std::env::temp_dir().join(format!("stash-account-unkept-ending-{}", std::process::id()));
    let lock = held(&dir);
    let (status, err) = post(&first, "/api/account/signout", json!({}));
    let (d_status, d_err) = post(&first, "/api/account/delete", json!({ "password": PASSWORD }));
    drop(lock);
    assert_eq!((status, err["message"].as_str()), (400, Some("Stash couldn't save this on your computer. Try again.")), "{err}");
    assert_eq!((d_status, d_err["message"].as_str()), (400, Some("Stash couldn't save this on your computer. Try again.")), "{d_err}");
    assert!(standin.calls("DELETE", &format!("/spaces/{sid}/devices/me")).is_empty(), "the sign-out went");
    assert!(standin.calls("DELETE", "/account").is_empty(), "the deletion went");
    // Once it can be kept, it goes.
    let (status, view) = post(&first, "/api/account/signout", json!({}));
    assert_eq!(status, 200, "{view}");
}
