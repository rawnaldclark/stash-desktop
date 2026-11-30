//! Stash accounts' crypto against the sync service's own vectors (`fixtures/sync-account-vectors.json`, a byte-identical copy
//! of MP3APK `infra/sync-worker/test/fixtures/account-vectors.json`) and the phone's account envelopes
//! (`fixtures/sync-account-envelope-vectors.json`, sealed by the Worker's reference `account-crypto.mjs`); Argon2id against
//! RFC 9106; the account's key envelope sealed, opened and tampered with. Both files are pinned in `sync_vectors.rs`.

use serde_json::{Value, json};
use stash_core::link::account::{
    ACCOUNT_KEY_ID, AccountCryptoError, KDF_DEFAULT, Kdf, VaultKind, account_key_from_pkcs8, account_proof, argon2id,
    argon2id_with, derive_password, derive_recovery, is_account_name, is_recovery_code, keys_from_root, new_recovery_code,
    open_account_key, open_vault, password_bytes, read_kdf, recovery_bytes, recovery_code, recovery_groups, seal_account_key,
    seal_vault, seal_vault_with, typed_name, vault_aad, written_code,
};
use stash_core::link::crypto::{b64u, data_key, hkdf, open, place, random_bytes, seal, sha256, unb64};
use stash_core::link::keys::{KeyPair, key_info, seal_stash_key, stash_key_doc};

fn vectors() -> Value {
    serde_json::from_str(include_str!("fixtures/sync-account-vectors.json")).unwrap()
}
fn envelopes() -> Value {
    serde_json::from_str(include_str!("fixtures/sync-account-envelope-vectors.json")).unwrap()
}
fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_else(|| panic!("{k}"))
}
fn bytes(v: &Value, k: &str) -> Vec<u8> {
    unb64(s(v, k)).unwrap()
}
fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}
fn unhex(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}
fn kdf_of(c: &Value) -> Kdf {
    read_kdf(&c["kdf"]).unwrap()
}
fn ids(v: &Value) -> Vec<String> {
    v.as_array().unwrap().iter().map(|m| m.as_str().unwrap().to_string()).collect()
}
fn the_account() -> KeyPair {
    account_key_from_pkcs8(&bytes(&vectors()["accountKey"], "pkcs8")).unwrap()
}

#[test]
fn the_vectors_file_is_version_1_with_three_cases() {
    let v = vectors();
    assert_eq!(v["v"], 1);
    assert_eq!(v["cases"].as_array().unwrap().len(), 3);
    assert_eq!(envelopes()["v"], 1);
    assert_eq!(envelopes()["cases"].as_array().unwrap().len(), 2);
}

#[test]
fn argon2id_is_rfc_9106_s() {
    // RFC 9106 §5.3: Argon2id v=0x13, password 32 × 0x01, salt 16 × 0x02, secret 8 × 0x03, associated data 12 × 0x04, 4 lanes,
    // 3 passes, 32 KiB, a 32-byte tag.
    let tag = argon2id_with(&[1; 32], &[2; 16], 32, 3, 4, 32, &[3; 8], &[4; 12]).unwrap();
    assert_eq!(hex(&tag), "0d640df58d78766c08c037a34a8b53c9d01ef0452d75b65eb52520e96b01e659");
    // The reference implementation's known answer (phc-winner-argon2 test.c): no secret, no associated data.
    let tag = argon2id(b"password", b"somesalt", 65536, 2, 1).unwrap();
    assert_eq!(hex(&tag), "09316115d5cf24ed5a15a31a3ba326e5cf32edc24702987c02b6566f61913cf7");
}

#[test]
fn each_root_is_argon2id_of_the_password_s_nfc_bytes() {
    let v = vectors();
    let mut decomposed = 0;
    for c in v["cases"].as_array().unwrap() {
        let password = s(c, "password");
        let pw = password_bytes(password);
        assert_eq!(hex(&pw), s(c, "passwordUtf8Hex"), "{}", c["case"]);
        if hex(password.as_bytes()) != s(c, "passwordUtf8Hex") {
            decomposed += 1;
        }
        let k = kdf_of(c);
        let root = argon2id(&pw, &unb64(&k.salt).unwrap(), k.m, k.t, k.p).unwrap();
        assert_eq!(b64u(&root), s(c, "root"), "{}", c["case"]);
    }
    assert_eq!(decomposed, 1, "one case is typed decomposed: without NFC it would be another password");
}

#[test]
fn both_keys_from_the_root_the_hash_the_server_stores_and_the_whole_chain() {
    let v = vectors();
    for c in v["cases"].as_array().unwrap() {
        let k = keys_from_root(&bytes(c, "root")).unwrap();
        assert_eq!(b64u(&k.auth_key), s(c, "authKey"), "{}", c["case"]);
        assert_eq!(b64u(&k.wrap_key), s(c, "wrapKey"), "{}", c["case"]);
        assert_eq!(b64u(&sha256(&k.auth_key)), s(c, "authHash"), "{}", c["case"]);
        let chain = derive_password(s(c, "password"), &kdf_of(c)).unwrap();
        assert_eq!((b64u(&chain.auth_key), b64u(&chain.wrap_key)), (s(c, "authKey").into(), s(c, "wrapKey").into()));
    }
}

#[test]
fn the_recovery_code_its_24_characters_read_back_however_typed_and_both_keys() {
    let v = vectors();
    for c in v["cases"].as_array().unwrap() {
        let r = &c["recovery"];
        let raw = bytes(r, "bytes");
        assert_eq!(recovery_code(&raw).unwrap(), s(r, "code"), "{}", c["case"]);
        assert_eq!(hex(&recovery_bytes(s(r, "code")).unwrap()), hex(&raw));
        assert_eq!(hex(&recovery_bytes(s(r, "typed")).unwrap()), hex(&raw), "lower case, dashes and a space");
        assert!(is_recovery_code(s(r, "typed")));
        let keys = derive_recovery(s(r, "typed"), &kdf_of(c).salt).unwrap();
        assert_eq!(b64u(&keys.rec_auth), s(r, "recAuth"), "{}", c["case"]);
        assert_eq!(b64u(&keys.rec_wrap), s(r, "recWrap"), "{}", c["case"]);
        assert_eq!(b64u(&sha256(&keys.rec_auth)), s(r, "recHash"), "{}", c["case"]);
        assert_ne!(s(r, "recAuth"), s(c, "authKey"));
    }
}

#[test]
fn both_vaults_open_to_the_account_key_and_seal_to_the_vector_bytes() {
    let v = vectors();
    let pkcs8 = bytes(&v["accountKey"], "pkcs8");
    for c in v["cases"].as_array().unwrap() {
        let name = s(c, "name");
        for (which, vault) in [(VaultKind::Password, &c["vaultPw"]), (VaultKind::Recovery, &c["vaultRc"])] {
            assert_eq!(vault_aad(name, which), s(vault, "aad"));
            let key = bytes(vault, "key");
            let want_key = if which == VaultKind::Password { s(c, "wrapKey") } else { s(&c["recovery"], "recWrap") };
            assert_eq!(s(vault, "key"), want_key);
            assert_eq!(b64u(&open_vault(&key, &vault["vault"], name, which).unwrap()), b64u(&pkcs8), "{} {}", c["case"], which.word());
            let sealed = seal_vault_with(&key, &pkcs8, name, which, &bytes(&vault["vault"], "n")).unwrap();
            assert_eq!(serde_json::to_value(&sealed).unwrap(), vault["vault"], "{} {}", c["case"], which.word());
            // Another name, the other kind of vault, another key: none opens it.
            assert!(open_vault(&key, &vault["vault"], &format!("{name}x"), which).is_err());
            let other = if which == VaultKind::Password { VaultKind::Recovery } else { VaultKind::Password };
            assert!(open_vault(&key, &vault["vault"], name, other).is_err());
            assert!(open_vault(&random_bytes(32), &vault["vault"], name, which).is_err());
        }
    }
}

#[test]
fn the_account_key_s_pkcs8_is_webcrypto_s_byte_for_byte() {
    let v = vectors();
    let a = &v["accountKey"];
    let from_scalar = KeyPair::from_secret(&unhex(s(a, "privateScalarHex"))).unwrap();
    assert_eq!(b64u(&from_scalar.public), s(a, "pub"));
    // Written as WebCrypto writes it, so the web and the phone read this computer's vaults.
    assert_eq!(b64u(&from_scalar.to_pkcs8()), s(a, "pkcs8"));
    // Read back: the public half computed from the private one is the file's.
    let read = account_key_from_pkcs8(&bytes(a, "pkcs8")).unwrap();
    assert_eq!(b64u(&read.public), s(a, "pub"));
    assert_eq!(read.secret_bytes(), unhex(s(a, "privateScalarHex")));
    assert!(account_key_from_pkcs8(&random_bytes(40)).is_err());
    // A new key round-trips.
    let fresh = KeyPair::generate();
    assert_eq!(account_key_from_pkcs8(&fresh.to_pkcs8()).unwrap().public, fresh.public);
}

#[test]
fn a_new_vault_round_trips_with_a_fresh_nonce_each_time() {
    let key = KeyPair::generate();
    let wrap = random_bytes(32);
    let a = seal_vault(&wrap, &key.to_pkcs8(), "listener_one", VaultKind::Password).unwrap();
    let b = seal_vault(&wrap, &key.to_pkcs8(), "listener_one", VaultKind::Password).unwrap();
    assert_ne!(a.n, b.n);
    let back = account_key_from_pkcs8(&open_vault(&wrap, &serde_json::to_value(&a).unwrap(), "listener_one", VaultKind::Password).unwrap()).unwrap();
    assert_eq!(back.public, key.public);
    assert!(seal_vault(&wrap, &key.to_pkcs8(), "Not A Name", VaultKind::Password).is_err());
}

#[test]
fn the_phone_s_account_envelopes_open_and_their_proof_is_computed_byte_for_byte() {
    let v = envelopes();
    assert_eq!(v["accountKey"], vectors()["accountKey"], "the same account key as the account vectors");
    let account = the_account();
    for c in v["cases"].as_array().unwrap() {
        let space = s(c, "spaceId");
        let got = open_account_key(&c["env"], space, &account).unwrap();
        assert_eq!(got.epoch, c["epoch"].as_i64().unwrap());
        assert_eq!(b64u(&got.k), s(c, "k"));
        assert_eq!(got.members, ids(&c["members"]));
        let proof = account_proof(space, got.epoch, &got.k, &got.members, &account).unwrap();
        assert_eq!(b64u(&proof), s(c, "proof"));
        // Another space, or the envelope moved to another epoch: refused.
        assert!(open_account_key(&c["env"], "s_AAAAAAAAAAAAAAAAAAAAAA", &account).is_err());
        let mut moved = c["env"].clone();
        moved["e"] = json!(got.epoch + 1);
        assert!(open_account_key(&moved, space, &account).is_err());
    }
}

const SPACE: &str = "s_AJNrGM1Yn3oI2sgnUjMtLQ";

fn members() -> Vec<String> {
    vec!["d_Zebra0000000001".into(), "d_Alpha0000000002".into()]
}

#[test]
fn seals_the_space_key_to_the_account_and_opens_with_the_account_key_alone() {
    let account = KeyPair::generate();
    let k = random_bytes(32);
    let env = seal_account_key(&k, SPACE, 3, &members(), &account).unwrap();
    assert_eq!(env.e, 3);
    assert_eq!(unb64(env.p.as_deref().unwrap()).unwrap().len(), 65);
    let reread = account_key_from_pkcs8(&account.to_pkcs8()).unwrap();
    let got = open_account_key(&serde_json::to_value(&env).unwrap(), SPACE, &reread).unwrap();
    assert_eq!(hex(&got.k), hex(&k));
    assert_eq!(got.epoch, 3);
    assert_eq!(got.members, vec!["d_Alpha0000000002".to_string(), "d_Zebra0000000001".to_string()]);
    // Opened by hand, as sync-v1 §3.5 says, with `acct` in the device's place: a device key envelope's format.
    let eph = unb64(env.p.as_deref().unwrap()).unwrap();
    let key = hkdf(&account.ecdh(&eph).unwrap(), SPACE.as_bytes(), key_info(SPACE, 3, ACCOUNT_KEY_ID, &eph, &account.public).as_bytes(), 32);
    let doc = open(&key, SPACE, &place::key("acct"), &env).unwrap();
    assert_eq!(doc["kind"], "stash-key");
    assert_eq!(doc["k"], b64u(&k));
    // The data key of what it opens seals and opens like any device's.
    let label = seal(&data_key(&k, SPACE), SPACE, 3, &place::label("d_Alpha0000000002"), &json!({ "hello": "there" })).unwrap();
    assert_eq!(open(&data_key(&got.k, SPACE), SPACE, &place::label("d_Alpha0000000002"), &label).unwrap(), json!({ "hello": "there" }));
}

/// What the server could do: it knows the account's public key, so it can seal a key of its own choosing to it.
fn forge(account: &KeyPair, epoch: i64, members: &[String], proof_for: impl Fn(&[u8]) -> Vec<u8>) -> Value {
    let k2 = random_bytes(32);
    let doc = stash_key_doc(epoch, &k2, members, &proof_for(&k2));
    let env = seal_stash_key(&doc, SPACE, epoch, ACCOUNT_KEY_ID, &account.public, &KeyPair::generate(), &random_bytes(12), None).unwrap();
    serde_json::to_value(env).unwrap()
}

#[test]
fn refused_another_account_another_space_a_moved_epoch_a_forged_document() {
    let account = KeyPair::generate();
    let other = KeyPair::generate();
    let k = random_bytes(32);
    let env = serde_json::to_value(seal_account_key(&k, SPACE, 2, &members(), &account).unwrap()).unwrap();
    assert!(open_account_key(&env, SPACE, &other).is_err());
    assert!(open_account_key(&env, "s_EBESExQVFhcYGRobHB0eHw", &account).is_err());
    let mut moved = env.clone();
    moved["e"] = json!(3);
    assert!(open_account_key(&moved, SPACE, &account).is_err());
    let mut swapped = env.clone();
    swapped["p"] = json!(b64u(&other.public));
    assert!(open_account_key(&swapped, SPACE, &account).is_err());
    assert!(open_account_key(&Value::Null, SPACE, &account).is_err());

    let sorted = vec!["d_Alpha0000000002".to_string(), "d_Zebra0000000001".to_string()];
    // Without the account's private key no proof: refused.
    let forged = forge(&account, 2, &sorted, |_| random_bytes(32));
    assert_eq!(open_account_key(&forged, SPACE, &account).err(), Some(AccountCryptoError("bad proof")));
    // The real envelope's proof replayed over another key: refused too (it covers the key).
    let real = account_proof(SPACE, 2, &k, &sorted, &account).unwrap().to_vec();
    let replayed = forge(&account, 2, &sorted, |_| real.clone());
    assert_eq!(open_account_key(&replayed, SPACE, &account).err(), Some(AccountCryptoError("bad proof")));
    // Members not sorted, or a document for another epoch than its envelope: refused before any proof.
    let unsorted = vec!["d_Zebra0000000001".to_string(), "d_Alpha0000000002".to_string()];
    let disordered = forge(&account, 2, &unsorted, |k2| account_proof(SPACE, 2, k2, &unsorted, &account).unwrap().to_vec());
    assert_eq!(open_account_key(&disordered, SPACE, &account).err(), Some(AccountCryptoError("bad key document")));
    // And one made with the right private key verifies (the forge helper itself is sound).
    let good = forge(&account, 2, &sorted, |k2| account_proof(SPACE, 2, k2, &sorted, &account).unwrap().to_vec());
    assert_eq!(open_account_key(&good, SPACE, &account).unwrap().epoch, 2);
    let k2 = random_bytes(32);
    let wrong_epoch = stash_key_doc(3, &k2, &sorted, &account_proof(SPACE, 3, &k2, &sorted, &account).unwrap());
    let env = seal_stash_key(&wrong_epoch, SPACE, 2, ACCOUNT_KEY_ID, &account.public, &KeyPair::generate(), &random_bytes(12), None).unwrap();
    assert_eq!(open_account_key(&serde_json::to_value(env).unwrap(), SPACE, &account).err(), Some(AccountCryptoError("bad key document")));
}

#[test]
fn names_parameters_and_the_recovery_code_as_typed() {
    assert!(is_account_name("abc"));
    assert!(is_account_name("a_b_c_0123456789_abcdefg"));
    for bad in ["ab", "Abc", "a b c", "a-b-c", "\u{e9}_name", &"a".repeat(25), ""] {
        assert!(!is_account_name(bad), "{bad}");
    }
    assert_eq!(typed_name("Night Owl-99!"), "nightowl99");
    assert_eq!(typed_name(&"x".repeat(40)).len(), 24);

    let salt = b64u(&random_bytes(16));
    let k = |m: Value, t: Value, p: Value, salt: &str| json!({ "alg": "argon2id", "m": m, "t": t, "p": p, "salt": salt });
    let read = read_kdf(&k(json!(32768), json!(10), json!(4), &salt)).unwrap();
    assert_eq!((read.m, read.t, read.p), (32768, 10, 4));
    assert_eq!(read_kdf(&k(json!(262144), json!(2), json!(1), &salt)).unwrap().m, 262144);
    for bad in [
        json!({ "alg": "pbkdf2", "m": 65536, "t": 3, "p": 1, "salt": salt }),
        k(json!(32767), json!(3), json!(1), &salt),
        k(json!(262145), json!(3), json!(1), &salt),
        k(json!(8), json!(3), json!(1), &salt),
        k(json!(65536), json!(1), json!(1), &salt),
        k(json!(65536), json!(11), json!(1), &salt),
        k(json!(65536), json!(3), json!(0), &salt),
        k(json!(65536), json!(3), json!(5), &salt),
        k(json!("65536"), json!(3), json!(1), &salt),
        k(json!(65536.5), json!(3), json!(1), &salt),
        k(json!(65536), json!(3), json!(1), &b64u(&random_bytes(15))),
        k(json!(65536), json!(3), json!(1), "not base64url!"),
        json!({ "alg": "argon2id", "m": 65536, "t": 3, "p": 1 }),
        Value::Null,
        json!("argon2id"),
    ] {
        assert!(read_kdf(&bad).is_err(), "{bad}");
    }
    let made = Kdf::new(KDF_DEFAULT);
    assert_eq!((made.m, made.t, made.p, made.alg.as_str()), (65536, 3, 1, "argon2id"));
    assert_eq!(unb64(&made.salt).unwrap().len(), 16);
    assert_ne!(Kdf::new(KDF_DEFAULT).salt, made.salt);
    // A server must not pick a weak derivation: refused before anything runs.
    let weak = Kdf { alg: "argon2id".into(), m: 8, t: 1, p: 1, salt: salt.clone() };
    assert!(derive_password("a long enough password", &weak).is_err());

    let code: zeroize::Zeroizing<String> = new_recovery_code();
    assert!(is_recovery_code(&code) && code.len() == 24);
    let groups = recovery_groups(&code);
    assert!(groups.len() == 6 && groups.iter().all(|g| g.len() == 4));
    assert_eq!(written_code(&code).as_str(), groups.join("-"));
    assert_eq!(recovery_code(&recovery_bytes(&groups.join("-").to_lowercase()).unwrap()).unwrap(), *code);
    assert_ne!(new_recovery_code(), code);
    // The shared secret of an ECDH is a copy that wipes itself.
    let (a, b) = (KeyPair::generate(), KeyPair::generate());
    let shared: zeroize::Zeroizing<Vec<u8>> = a.ecdh(&b.public).unwrap();
    assert_eq!(shared.as_slice(), b.ecdh(&a.public).unwrap().as_slice());
    for bad in [String::new(), "K7QF-3M9X".into(), format!("{}A", code.as_str()), format!("{}1", &code[..23]), format!("{}!", &code[..23])] {
        assert!(!is_recovery_code(&bad), "{bad}");
        assert!(recovery_bytes(&bad).is_err(), "{bad}");
    }
    assert!(recovery_code(&random_bytes(16)).is_err());
}
