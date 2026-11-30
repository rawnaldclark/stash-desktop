//! What this computer does with a Stash account's secrets (stash-player `docs/sync-v1.md` §11.1, §11.2, §11.4; MP3APK design
//! 2026-11-28 §4.2, §4.3), byte for byte as the web player's `account-crypto.ts` and the phone's `AccountCrypto.kt`:
//!
//! ```text
//! root     = Argon2id(password, salt (16 bytes), m KiB, t, p, 32 bytes)
//! authKey  = HKDF-SHA256(root, salt = "", info = "stash-account v1 auth", 32)      sent at sign-in
//! wrapKey  = HKDF-SHA256(root, salt = "", info = "stash-account v1 wrap", 32)      never leaves this computer
//! recAuth  = HKDF-SHA256(the recovery code's 15 bytes, salt = the account's salt, info = "stash-account v1 recovery auth", 32)
//! recWrap  = HKDF-SHA256(the recovery code's 15 bytes, salt = the account's salt, info = "stash-account v1 recovery wrap", 32)
//! vault    = { n, c }: AES-256-GCM(wrapKey | recWrap, the account's P-256 private key (PKCS#8),
//!            AAD = "stash-account/1|<name>|vault|pw" or "…|vault|rc")
//! ```
//!
//! and the account's key envelope: the `stash-key` envelope a device gets after a rotation, addressed to `acct`, with a proof
//! only a holder of the account's private key can make. Pure: no network. All of it passes the sync service's
//! `account-vectors.json` and the phone's `account-envelope-vectors.json` (`tests/sync_accounts.rs`).

use argon2::{Algorithm, Argon2, AssociatedData, ParamsBuilder, Version};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use unicode_normalization::UnicodeNormalization;
use zeroize::Zeroizing;

use super::crypto::{
    CryptoError, Envelope, KEY_BYTES, NONCE_BYTES, aes_open, aes_seal, b64u, hkdf, hmac_sha256, open, place, random_bytes,
    same_bytes, unb64,
};
use super::keys::{KeyPair, key_info, opened_k, proof_input, seal_stash_key_wiping, sorted_ids, stash_key_doc};

pub const INFO_AUTH: &str = "stash-account v1 auth";
pub const INFO_WRAP: &str = "stash-account v1 wrap";
pub const INFO_RECOVERY_AUTH: &str = "stash-account v1 recovery auth";
pub const INFO_RECOVERY_WRAP: &str = "stash-account v1 recovery wrap";
pub const INFO_ENVELOPE: &str = "stash-account v1 envelope";
/// The account's place among a space's key envelopes. Shorter than any device id, so it can never be one.
pub const ACCOUNT_KEY_ID: &str = "acct";

/// Something of an account didn't derive, open or verify. The caller says it in words (a wrong password is the server's
/// `401 denied`, never this).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountCryptoError(pub &'static str);

impl std::fmt::Display for AccountCryptoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for AccountCryptoError {}

impl From<CryptoError> for AccountCryptoError {
    fn from(e: CryptoError) -> Self {
        AccountCryptoError(e.0)
    }
}

pub type Result<T> = std::result::Result<T, AccountCryptoError>;

/// Which vault: sealed under the key from the password, or under the key from the recovery code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VaultKind {
    Password,
    Recovery,
}

impl VaultKind {
    pub fn word(self) -> &'static str {
        match self {
            VaultKind::Password => "pw",
            VaultKind::Recovery => "rc",
        }
    }
}

pub fn vault_aad(name: &str, which: VaultKind) -> String {
    format!("stash-account/1|{name}|vault|{}", which.word())
}

// ------------------------------------------------------------------------------------------------ names

/// A Stash name: 3 to 24 of `a-z 0-9 _`. The server folds nothing, so the client lower-cases before it asks.
pub fn is_account_name(s: &str) -> bool {
    (3..=24).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// What a name field holds as it is typed: lower-cased, anything outside `a-z 0-9 _` dropped, at most 24 characters.
pub fn typed_name(s: &str) -> String {
    s.to_lowercase().chars().filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '_').take(24).collect()
}

/// Names nobody can take (the server's list, which is public: its `validate.js` `RESERVED_NAMES`). Known here only so the
/// name step can say "taken" before the account is made; the server is what decides.
pub const RESERVED_NAMES: [&str; 15] =
    ["stash", "admin", "support", "official", "staff", "help", "moderator", "mod", "root", "system", "security", "null", "undefined", "me", "you"];

pub fn is_reserved(name: &str) -> bool {
    RESERVED_NAMES.contains(&name)
}

// ------------------------------------------------------------------------------------------------ Argon2id parameters

/// The parameters an account's keys are derived with. They travel with the account, so they can be raised later.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kdf {
    pub alg: String,
    /// KiB.
    pub m: u32,
    pub t: u32,
    pub p: u32,
    /// 16 bytes, base64url.
    pub salt: String,
}

/// What a new account uses: 64 MiB, 3 passes, 1 lane (the salt is each account's own 16 random bytes).
pub const KDF_DEFAULT: (u32, u32, u32) = (65_536, 3, 1);
/// What the server accepts, and so what this computer agrees to run: `m` in KiB, `t` passes, `p` lanes (its `KDF_BOUNDS`).
pub const KDF_M: (u32, u32) = (32 * 1024, 256 * 1024);
pub const KDF_T: (u32, u32) = (2, 10);
pub const KDF_P: (u32, u32) = (1, 4);
pub const SALT_BYTES: usize = 16;

fn within(v: &Value, (lo, hi): (u32, u32)) -> Option<u32> {
    v.as_u64().filter(|n| (lo as u64..=hi as u64).contains(n)).map(|n| n as u32)
}

/// The parameters `start` answered, rebuilt from their known fields. Anything outside the server's bounds is refused: a server
/// (or someone in its place) must not be able to make this computer run a derivation so weak that the proof it then sends is
/// cheap to guess from, nor one so heavy that it can't finish.
pub fn read_kdf(x: &Value) -> Result<Kdf> {
    if x.get("alg").and_then(Value::as_str) != Some("argon2id") {
        return Err(AccountCryptoError("unknown kdf"));
    }
    let out = || AccountCryptoError("kdf out of bounds");
    let m = within(&x["m"], KDF_M).ok_or_else(out)?;
    let t = within(&x["t"], KDF_T).ok_or_else(out)?;
    let p = within(&x["p"], KDF_P).ok_or_else(out)?;
    let salt = x.get("salt").and_then(Value::as_str).ok_or(AccountCryptoError("bad salt"))?;
    if unb64(salt).map_err(|_| AccountCryptoError("bad salt"))?.len() != SALT_BYTES {
        return Err(AccountCryptoError("bad salt"));
    }
    Ok(Kdf { alg: "argon2id".into(), m, t, p, salt: salt.into() })
}

impl Kdf {
    /// Parameters for a new account (or a "sign out everywhere"): `(m, t, p)` and a fresh random salt.
    pub fn new(base: (u32, u32, u32)) -> Kdf {
        Kdf { alg: "argon2id".into(), m: base.0, t: base.1, p: base.2, salt: b64u(&random_bytes(SALT_BYTES)) }
    }

    /// Checked against the bounds, as [`read_kdf`] checks an answer.
    pub fn checked(&self) -> Result<Kdf> {
        read_kdf(&serde_json::to_value(self).map_err(|_| AccountCryptoError("unknown kdf"))?)
    }
}

// ------------------------------------------------------------------------------------------------ the password's keys

/// The password as bytes: the UTF-8 of its Unicode NFC form, so the same password typed on two keyboards is one password.
pub fn password_bytes(password: &str) -> Zeroizing<Vec<u8>> {
    Zeroizing::new(password.nfc().collect::<String>().into_bytes())
}

/// Argon2id (RFC 9106, version 0x13) of `password` and `salt`: `m` KiB, `t` passes, `p` lanes, `length` bytes out, with a
/// secret and associated data (only RFC 9106's test vector uses them; an account never does).
#[allow(clippy::too_many_arguments)]
pub fn argon2id_with(
    password: &[u8],
    salt: &[u8],
    m: u32,
    t: u32,
    p: u32,
    length: usize,
    secret: &[u8],
    ad: &[u8],
) -> Result<Zeroizing<Vec<u8>>> {
    let bad = |_| AccountCryptoError("argon2id parameters");
    let mut params = ParamsBuilder::new();
    params.m_cost(m).t_cost(t).p_cost(p).output_len(length);
    if !ad.is_empty() {
        params.data(AssociatedData::new(ad).map_err(bad)?);
    }
    let params = params.build().map_err(bad)?;
    let engine = if secret.is_empty() {
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
    } else {
        Argon2::new_with_secret(secret, Algorithm::Argon2id, Version::V0x13, params).map_err(bad)?
    };
    let mut out = Zeroizing::new(vec![0u8; length]);
    engine.hash_password_into(password, salt, &mut out).map_err(|_| AccountCryptoError("argon2id failed"))?;
    Ok(out)
}

/// Argon2id's 32-byte root of an account: no secret, no associated data.
pub fn argon2id(password: &[u8], salt: &[u8], m: u32, t: u32, p: u32) -> Result<Zeroizing<Vec<u8>>> {
    argon2id_with(password, salt, m, t, p, 32, &[], &[])
}

/// `authKey` (the proof the server is sent) and `wrapKey` (the vault's key, which stays here). Wiped when dropped.
pub struct PasswordKeys {
    pub auth_key: Zeroizing<Vec<u8>>,
    pub wrap_key: Zeroizing<Vec<u8>>,
}

/// Both keys from Argon2id's 32-byte root.
pub fn keys_from_root(root: &[u8]) -> Result<PasswordKeys> {
    if root.len() != KEY_BYTES {
        return Err(AccountCryptoError("root: 32 bytes"));
    }
    Ok(PasswordKeys {
        auth_key: Zeroizing::new(hkdf(root, &[], INFO_AUTH.as_bytes(), KEY_BYTES)),
        wrap_key: Zeroizing::new(hkdf(root, &[], INFO_WRAP.as_bytes(), KEY_BYTES)),
    })
}

/// Both keys from a password and the account's parameters (checked against the bounds first: nothing runs outside them).
/// The password's bytes and the root are wiped before it returns.
pub fn derive_password(password: &str, kdf: &Kdf) -> Result<PasswordKeys> {
    let k = kdf.checked()?;
    let bytes = password_bytes(password);
    let salt = unb64(&k.salt).map_err(|_| AccountCryptoError("bad salt"))?;
    let root = argon2id(&bytes, &salt, k.m, k.t, k.p)?;
    keys_from_root(&root)
}

// ------------------------------------------------------------------------------------------------ the recovery code

const BASE32: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
pub const RECOVERY_BYTES: usize = 15;

/// 15 bytes as 24 base32 characters (RFC 4648, no padding: 120 bits fill 24 characters exactly).
pub fn recovery_code(bytes: &[u8]) -> Result<String> {
    if bytes.len() != RECOVERY_BYTES {
        return Err(AccountCryptoError("a recovery code is 15 bytes"));
    }
    let mut out = String::with_capacity(24);
    let (mut acc, mut bits) = (0u32, 0u32);
    for &b in bytes {
        acc = (acc << 8) | b as u32;
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(BASE32[((acc >> bits) & 31) as usize] as char);
        }
        acc &= (1 << bits) - 1;
    }
    Ok(out)
}

/// A new recovery code: 120 random bits, wiped when dropped.
pub fn new_recovery_code() -> Zeroizing<String> {
    Zeroizing::new(recovery_code(&Zeroizing::new(random_bytes(RECOVERY_BYTES))).expect("15 bytes"))
}

/// The code as it is shown and saved, in one piece: its 6 groups of 4 joined by dashes, wiped when dropped.
pub fn written_code(code: &str) -> Zeroizing<String> {
    let mut out = Zeroizing::new(String::with_capacity(code.len() + code.len() / 4));
    for (i, g) in code.as_bytes().chunks(4).filter(|g| g.len() == 4).enumerate() {
        if i > 0 {
            out.push('-');
        }
        g.iter().for_each(|b| out.push(*b as char));
    }
    out
}

/// The code as it is shown and saved: 6 groups of 4.
pub fn recovery_groups(code: &str) -> Vec<String> {
    code.as_bytes().chunks(4).filter(|g| g.len() == 4).map(|g| String::from_utf8_lossy(g).into_owned()).collect()
}

/// What was typed, reduced to the code's own characters (any case; JavaScript's white space and dashes dropped). Wiped as it
/// goes, as the upper-cased copy it is made from (room for both taken at the start: neither is moved as it grows).
pub fn typed_recovery(typed: &str) -> Zeroizing<String> {
    // A character upper-cases to at most 3, of no more bytes each than it has.
    let mut upper = Zeroizing::new(String::with_capacity(typed.len() * 3));
    upper.extend(typed.chars().flat_map(char::to_uppercase));
    let mut clean = Zeroizing::new(String::with_capacity(upper.len()));
    clean.extend(upper.chars().filter(|c| !crate::identity::js_space(*c) && *c != '-'));
    clean
}

/// Whether what was typed is a whole recovery code (24 of `A–Z 2–7` once case, spaces and dashes are set aside).
pub fn is_recovery_code(typed: &str) -> bool {
    let clean = typed_recovery(typed);
    clean.len() == 24 && clean.bytes().all(|b| BASE32.contains(&b))
}

/// The 15 bytes of a recovery code as typed: case, spaces and dashes don't matter; anything else is refused.
pub fn recovery_bytes(typed: &str) -> Result<Zeroizing<Vec<u8>>> {
    if !is_recovery_code(typed) {
        return Err(AccountCryptoError("not a recovery code"));
    }
    let clean = typed_recovery(typed);
    let mut out = Zeroizing::new(Vec::with_capacity(RECOVERY_BYTES));
    let (mut acc, mut bits) = (0u32, 0u32);
    for ch in clean.bytes() {
        let v = BASE32.iter().position(|b| *b == ch).expect("checked above") as u32;
        acc = (acc << 5) | v;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push(((acc >> bits) & 0xff) as u8);
        }
        acc &= (1 << bits) - 1;
    }
    Ok(out)
}

/// `recAuth` (the proof) and `recWrap` (the recovery vault's key). Wiped when dropped.
pub struct RecoveryKeys {
    pub rec_auth: Zeroizing<Vec<u8>>,
    pub rec_wrap: Zeroizing<Vec<u8>>,
}

/// Both recovery keys from a recovery code and the account's salt (`kdf.salt`).
pub fn derive_recovery(code: &str, salt: &str) -> Result<RecoveryKeys> {
    let root = recovery_bytes(code)?;
    let s = unb64(salt).map_err(|_| AccountCryptoError("bad salt"))?;
    if s.len() != SALT_BYTES {
        return Err(AccountCryptoError("bad salt"));
    }
    Ok(RecoveryKeys {
        rec_auth: Zeroizing::new(hkdf(&root, &s, INFO_RECOVERY_AUTH.as_bytes(), KEY_BYTES)),
        rec_wrap: Zeroizing::new(hkdf(&root, &s, INFO_RECOVERY_WRAP.as_bytes(), KEY_BYTES)),
    })
}

// ------------------------------------------------------------------------------------------------ the account's key and its vaults

/// A vault as the server stores it: 12-byte nonce, ciphertext with its tag, base64url. Ciphertext to the server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Vault {
    pub n: String,
    pub c: String,
}

/// The key pair inside an opened vault (its PKCS#8). The public half is computed from the private one, never taken from the
/// server: the caller then checks it against what the server listed.
pub fn account_key_from_pkcs8(pkcs8: &[u8]) -> Result<KeyPair> {
    KeyPair::from_pkcs8(pkcs8).map_err(|_| AccountCryptoError("not an account key"))
}

/// Seals the account's private key (PKCS#8) into a vault with the nonce given: the vectors' entry (a nonce must never repeat
/// under one key). App code calls [`seal_vault`].
pub fn seal_vault_with(key: &[u8], pkcs8: &[u8], name: &str, which: VaultKind, nonce: &[u8]) -> Result<Vault> {
    if !is_account_name(name) {
        return Err(AccountCryptoError("not a Stash name"));
    }
    let c = aes_seal(key, nonce, &vault_aad(name, which), pkcs8)?;
    Ok(Vault { n: b64u(nonce), c: b64u(&c) })
}

/// Seals the account's private key into a vault: `pw` under `wrapKey`, `rc` under `recWrap`. A fresh nonce each time.
pub fn seal_vault(key: &[u8], pkcs8: &[u8], name: &str, which: VaultKind) -> Result<Vault> {
    seal_vault_with(key, pkcs8, name, which, &random_bytes(NONCE_BYTES))
}

/// Opens a vault: the PKCS#8 bytes. Refused when the key, the name or the kind of vault is another (a wrong password too).
pub fn open_vault(key: &[u8], vault: &Value, name: &str, which: VaultKind) -> Result<Zeroizing<Vec<u8>>> {
    let cant = || AccountCryptoError("can't open the vault");
    let n = vault.get("n").and_then(Value::as_str).ok_or_else(cant)?;
    let c = vault.get("c").and_then(Value::as_str).ok_or_else(cant)?;
    let plain = aes_open(key, &unb64(n).map_err(|_| cant())?, &vault_aad(name, which), &unb64(c).map_err(|_| cant())?)
        .map_err(|_| cant())?;
    Ok(Zeroizing::new(plain))
}

// ------------------------------------------------------------------------------------------------ the account's key envelope

fn is_device_id(s: &str) -> bool {
    (8..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// The proof in the account's own `stash-key` (sync-v1 §11.4). A device that signs in holds no earlier space key, so the
/// proof of §3.5 means nothing to it; what it holds, once it opened the vault, is the account's private key. The proof is an
/// HMAC under a key only a holder of that private key can compute (ECDH of the account key with itself), over the same text
/// §3.5 signs with `acct` in the device's place. Without it, anyone who knows the account's public key, the server first of
/// all, could hand a new device a space key of its own choosing.
pub fn account_proof(space_id: &str, epoch: i64, k: &[u8], members: &[String], account: &KeyPair) -> Result<[u8; 32]> {
    let shared = account.ecdh(&account.public)?;
    let key = Zeroizing::new(hkdf(&shared, space_id.as_bytes(), format!("{INFO_ENVELOPE}|{epoch}").as_bytes(), KEY_BYTES));
    Ok(hmac_sha256(&key, proof_input(space_id, epoch, ACCOUNT_KEY_ID, k, &sorted_ids(members)).as_bytes()))
}

/// The space key `k` of `epoch` sealed to the account: the key envelope a device gets (ECIES to a P-256 key, place
/// `key:acct`), carrying the account's proof. `members`: the devices that hold `k` (the account is not one of them). Needs the
/// account's private key (for the proof), so only a device that signed in can make one.
pub fn seal_account_key(k: &[u8], space_id: &str, epoch: i64, members: &[String], account: &KeyPair) -> Result<Envelope> {
    seal_account_key_with(k, space_id, epoch, members, account, &KeyPair::generate(), &random_bytes(NONCE_BYTES))
}

/// [`seal_account_key`] with the ephemeral key and the nonce given: the tests' entry.
pub fn seal_account_key_with(
    k: &[u8],
    space_id: &str,
    epoch: i64,
    members: &[String],
    account: &KeyPair,
    eph: &KeyPair,
    nonce: &[u8],
) -> Result<Envelope> {
    if k.len() != KEY_BYTES {
        return Err(AccountCryptoError("key: 32 bytes"));
    }
    if epoch < 1 {
        return Err(AccountCryptoError("bad envelope"));
    }
    let members = sorted_ids(members);
    let proof = account_proof(space_id, epoch, k, &members, account)?;
    Ok(seal_stash_key_wiping(stash_key_doc(epoch, k, &members, &proof), space_id, epoch, ACCOUNT_KEY_ID, &account.public, eph, nonce, None)?)
}

/// What an account's key envelope opened to: the space key of its epoch, and the members that hold it.
#[derive(Clone)]
pub struct AccountKeyOpened {
    pub k: Zeroizing<Vec<u8>>,
    pub epoch: i64,
    pub members: Vec<String>,
}

/// Opens an account's key envelope with the account's private key: the space key of the envelope's epoch. Refused unless the
/// document is a `stash-key` for that epoch with a 32-byte key, a sorted member list, and a proof that verifies (constant
/// time).
pub fn open_account_key(env: &Value, space_id: &str, account: &KeyPair) -> Result<AccountKeyOpened> {
    let e: Envelope = serde_json::from_value(env.clone()).map_err(|_| AccountCryptoError("bad envelope"))?;
    if e.e < 1 {
        return Err(AccountCryptoError("bad envelope"));
    }
    let cant = |_| AccountCryptoError("can't open the account's key");
    let eph = unb64(e.p.as_deref().unwrap_or_default()).map_err(cant)?;
    let shared = account.ecdh(&eph).map_err(cant)?;
    let key = Zeroizing::new(hkdf(
        &shared,
        space_id.as_bytes(),
        key_info(space_id, e.e, ACCOUNT_KEY_ID, &eph, &account.public).as_bytes(),
        KEY_BYTES,
    ));
    let mut d = open(&key, space_id, &place::key(ACCOUNT_KEY_ID), &e).map_err(cant)?;
    let k_text = opened_k(&mut d);
    let bad = || AccountCryptoError("bad key document");
    if d.get("kind").and_then(Value::as_str) != Some("stash-key")
        || d.get("v").and_then(Value::as_i64) != Some(1)
        || d.get("epoch").and_then(Value::as_i64) != Some(e.e)
    {
        return Err(bad());
    }
    let k = Zeroizing::new(unb64(k_text.as_deref().ok_or_else(bad)?).map_err(|_| bad())?);
    let proof = unb64(d.get("proof").and_then(Value::as_str).ok_or_else(bad)?).map_err(|_| bad())?;
    let members: Vec<String> = d
        .get("members")
        .and_then(Value::as_array)
        .ok_or_else(bad)?
        .iter()
        .map(|m| m.as_str().filter(|s| is_device_id(s)).map(str::to_string).ok_or_else(bad))
        .collect::<Result<_>>()?;
    if k.len() != KEY_BYTES || sorted_ids(&members) != members {
        return Err(bad());
    }
    let want = account_proof(space_id, e.e, &k, &members, account)?;
    if !same_bytes(&want, &proof) {
        return Err(AccountCryptoError("bad proof"));
    }
    Ok(AccountKeyOpened { k, epoch: e.e, members })
}
