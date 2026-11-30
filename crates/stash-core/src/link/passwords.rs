//! The password rules, checked on this computer only (stash-player `docs/sync-v1.md` §11.1; design 2026-11-28 §4.2): at
//! least 10 characters, not the Stash name, not one of the commonest passwords. No composition rules: length is what makes an
//! offline guess expensive, and the list takes out the long passwords people reach for first.
//!
//! The rules and the list are the web player's `src/lib/sync/password-rules.ts` (310 written out and 104 word-and-year forms,
//! all of 10 characters or more, lower-cased); a password is compared lower-cased. The window hints with its own copy of that
//! file; both are pinned to the same SHA-256 of the list ([`COMMON_SHA256`]).

use std::collections::HashSet;
use std::sync::LazyLock;

use unicode_normalization::UnicodeNormalization;

pub const MIN_PASSWORD: usize = 10;

/// SHA-256 of the whole list, sorted, one per line (no newline after the last): what the web player's list gives too.
pub const COMMON_SHA256: &str = "bdd5367a81d9b09db075a35e8a1b95c8e60016dda7ae721d570c91b93c928330";

/// The commonest passwords of 10 characters or more: keyboard walks, counting, and the usual words with the usual numbers.
const LITERAL: [&str; 310] = [
    "1234567890", "12345678910", "1234567891", "0123456789", "0987654321", "9876543210", "1234512345", "1231231234",
    "1212121212", "1122334455", "1234554321", "123123123123", "123456123456", "123456654321", "112233445566", "1234567890123",
    "12345678901234567890", "123456789012", "1029384756", "1357924680", "1234567890a", "1234567890q", "1234567890z", "123456789a",
    "123456789q", "123456789z", "a123456789", "q123456789", "z123456789", "123456789abc", "a1234567890", "abc1234567",
    "abc123456789", "abcd123456", "abcdefghij", "abcdefghijk", "abcdefghijkl", "abcdefghijklmnopqrstuvwxyz", "abcdef123456", "abcde12345",
    "a1b2c3d4e5", "a1b2c3d4e5f6", "1a2b3c4d5e", "1a2b3c4d5e6f", "aa12345678", "aaaa1111aaaa", "aabbccddee", "abcabcabcabc",
    "abc123abc123", "123abc123abc", "qwertyuiop", "qwertyuiop1", "qwertyuiop12", "qwertyuiop123", "qwertyuiop[]", "qwertyuiopasdfghjkl",
    "qwertyuiopasdfghjklzxcvbnm", "qwerty1234", "qwerty12345", "qwerty123456", "qwerty1234567", "qwerty123456789", "qwertyqwerty", "qwerty123qwerty",
    "1q2w3e4r5t", "1q2w3e4r5t6y", "1q2w3e4r5t6y7u", "1q2w3e4r5t6y7u8i9o0p", "q1w2e3r4t5", "q1w2e3r4t5y6", "1qaz2wsx3edc", "1qaz2wsx3edc4rfv",
    "1qazxsw23edc", "zaq12wsxcde3", "zaq1xsw2cde3", "qazwsxedcr", "qazwsxedcrfv", "qazwsxedc123", "qazwsx123456", "1qazzaq1qaz",
    "qweasdzxc1", "qweasdzxc123", "qwe123qwe123", "123qwe123qwe", "123qweasdzxc", "asd123asd123", "asdfghjkl1", "asdfghjkl123",
    "asdfghjkl;", "asdfghjkl;'", "asdfasdfasdf", "asdfghjklzxcvbnm", "zxcvbnm123", "zxcvbnm1234", "zxcvbnmasdfghjkl", "zxcvbnmasdfghjklqwertyuiop",
    "poiuytrewq", "lkjhgfdsa1", "mnbvcxz123", "0okm9ijn8uhb", "password12", "password123", "password1234", "password12345",
    "password123456", "password01", "password11", "password99", "password00", "password!1", "password1!", "password123!",
    "passwordpassword", "password1password1", "thisismypassword", "mypassword", "mypassword1", "mypassword123", "newpassword", "newpassword1",
    "newpassword123", "oldpassword", "yourpassword", "testpassword", "defaultpassword", "passw0rd12", "passw0rd123", "p@ssw0rd12",
    "p@ssw0rd123", "p@ssword123", "pa55word123", "pa$$w0rd123", "passphrase", "passphrase1", "correcthorsebatterystaple", "correct horse battery staple",
    "letmein123", "letmein1234", "letmeinplease", "changeme123", "changeme1234", "changeit123", "welcome123", "welcome1234",
    "welcome12345", "welcome123!", "welcomehome", "administrator", "administrator1", "admin12345", "admin123456", "adminadmin",
    "adminadmin1", "rootrootroot", "superuser1", "trustno1trustno1", "iamthebest", "iamnumber1", "nopassword", "idontknow1",
    "iloveyou12", "iloveyou123", "iloveyou1234", "iloveyou12345", "iloveyoubaby", "iloveyouso", "iloveyouforever", "iloveyoumom",
    "iloveyou143", "iloveyou2much", "loveyouforever", "mylove12345", "sweetheart", "sweetheart1", "sunshine123", "sunshine12",
    "princess123", "princess12", "butterfly1", "butterfly123", "chocolate1", "chocolate123", "strawberry", "strawberry1",
    "blackberry", "blueberry1", "basketball", "basketball1", "basketball23", "volleyball", "volleyball1", "football123",
    "football12", "baseball123", "baseball12", "cheerleader", "skateboard", "skateboard1", "snowboard1", "motorcycle",
    "liverpool1", "liverpool123", "manchester", "manchester1", "manchesterunited", "chelsea123", "arsenal123", "barcelona1",
    "barcelona123", "realmadrid", "realmadrid1", "juventus123", "superman123", "superman12", "batman12345", "spiderman1",
    "spiderman123", "starwars123", "starwars12", "pokemon123", "pokemon1234", "pikachu123", "minecraft1", "minecraft123",
    "playstation", "playstation3", "playstation4", "playstation5", "nintendo64", "counterstrike", "spongebob1", "spongebob123",
    "linkinpark", "linkinpark1", "metallica1", "metallica123", "greenday123", "slipknot666", "christopher", "christopher1",
    "christian1", "elizabeth1", "alexander1", "alexander123", "michael123", "michael1234", "jennifer123", "jessica123",
    "charlotte1", "stephanie1", "california", "california1", "washington", "washington1", "losangeles", "newyorkcity",
    "beautiful1", "beautiful123", "wonderful1", "incredible", "facebook12", "facebook123", "google1234", "googlegoogle",
    "internet12", "internet123", "computer12", "computer123", "samsung123", "samsung1234", "iphone12345", "android123",
    "windows123", "microsoft1", "microsoft123", "monkey12345", "dragon12345", "master12345", "shadow12345", "killer12345",
    "hello12345", "helloworld", "helloworld1", "hello123456", "test123456", "test1234567", "testtest12", "testing123",
    "testing1234", "temp123456", "secret12345", "secretpassword", "topsecret1", "private123", "security123", "freedom123",
    "whatever123", "whatever12", "nothing123", "something1", "stashstash", "stashfm123", "stash12345", "musicmusic",
    "ilovemusic", "ilovemusic1", "mymusic123", "spotify123", "spotify1234", "youtube123",
];

/// The usual word with a year after it (`summer2025`, `password2026`): kept as a rule, not as a hundred more lines.
const YEAR_WORDS: [&str; 8] = ["password", "welcome", "summer", "winter", "spring", "autumn", "qwerty", "iloveyou"];
const FIRST_YEAR: u32 = 2018;
const YEAR_COUNT: u32 = 13;

static COMMON: LazyLock<HashSet<String>> = LazyLock::new(|| {
    let dated = YEAR_WORDS
        .iter()
        .flat_map(|w| (FIRST_YEAR..FIRST_YEAR + YEAR_COUNT).map(move |y| format!("{w}{y}")))
        .filter(|p| p.chars().count() >= MIN_PASSWORD);
    LITERAL.iter().map(|p| p.to_string()).chain(dated).collect()
});

/// The whole list, sorted (for its pin, and for the tests).
pub fn common_list() -> Vec<String> {
    let mut all: Vec<String> = COMMON.iter().cloned().collect();
    all.sort();
    all
}

/// Why a password can't be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasswordProblem {
    Short,
    Name,
    Common,
}

/// The characters a password counts: code points of its NFC form (what is hashed), so an emoji or an accented letter is one.
pub fn password_length(password: &str) -> usize {
    password.nfc().count()
}

/// Why `password` can't be used with the Stash name `name`, or None when it can. Checked in this order: too short, the name
/// itself (compared without case), one of the commonest passwords (compared lower-cased) or one character repeated.
pub fn password_problem(password: &str, name: &str) -> Option<PasswordProblem> {
    // Its copies are wiped as they go (the NFC form in room taken at the start: NFC makes a string at most 3 times longer).
    let mut p = zeroize::Zeroizing::new(String::with_capacity(password.len() * 3));
    p.extend(password.nfc());
    if p.chars().count() < MIN_PASSWORD {
        return Some(PasswordProblem::Short);
    }
    let low = zeroize::Zeroizing::new(p.to_lowercase());
    if !name.is_empty() && *low == name.to_lowercase() {
        return Some(PasswordProblem::Name);
    }
    let mut chars = low.chars();
    let first = chars.next();
    let one_character = chars.all(|c| Some(c) == first);
    if COMMON.contains(low.as_str()) || one_character {
        return Some(PasswordProblem::Common);
    }
    None
}

/// What the listener reads for a problem (the web's words).
pub fn problem_words(p: PasswordProblem) -> &'static str {
    match p {
        PasswordProblem::Short => "Use 10 characters or more.",
        PasswordProblem::Name => "Your password can't be your Stash name.",
        PasswordProblem::Common => "That one is too common. Try another.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn at_least_10_characters_counted_as_code_points_of_the_nfc_form() {
        assert_eq!(MIN_PASSWORD, 10);
        assert_eq!(password_problem("nine chars", "someone"), None);
        assert_eq!(password_problem("ninechars", "someone"), Some(PasswordProblem::Short));
        assert_eq!(password_length("caf\u{e9} \u{1F3B5} 2026"), 11);
        assert_eq!(password_length("cafe\u{301}"), 4);
        assert_eq!(password_problem(&"\u{1F3B5}".repeat(9), "someone"), Some(PasswordProblem::Short));
        assert_eq!(password_problem(&"\u{1F3B5}\u{1F3B6}".repeat(5), "someone"), None);
    }

    #[test]
    fn not_the_stash_name_whatever_its_case() {
        assert_eq!(password_problem("night_owl_radio", "night_owl_radio"), Some(PasswordProblem::Name));
        assert_eq!(password_problem("Night_Owl_Radio", "night_owl_radio"), Some(PasswordProblem::Name));
        assert_eq!(password_problem("night_owl_radio!", "night_owl_radio"), None);
    }

    #[test]
    fn not_one_of_the_commonest_whatever_its_case_and_no_composition_rules() {
        for p in [
            "1234567890",
            "qwertyuiop",
            "Password123",
            "PASSWORD1234",
            "iloveyou123",
            "summer2026",
            "Welcome2025",
            "aaaaaaaaaa",
            "0000000000000",
        ] {
            assert_eq!(password_problem(p, "someone"), Some(PasswordProblem::Common), "{p}");
        }
        assert_eq!(password_problem("violet tram seven kettle", "someone"), None);
        assert_eq!(password_problem("aaaaaaaaab", "someone"), None);
        let all = common_list();
        assert_eq!(all.len(), 414);
        assert!(all.iter().all(|p| p.chars().count() >= MIN_PASSWORD && *p == p.to_lowercase()));
    }

    #[test]
    fn the_list_is_the_web_player_s() {
        let digest = crate::link::crypto::sha256(common_list().join("\n").as_bytes());
        assert_eq!(digest.iter().map(|b| format!("{b:02x}")).collect::<String>(), COMMON_SHA256);
    }
}
