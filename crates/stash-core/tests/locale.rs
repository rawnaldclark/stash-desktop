//! A computer whose numbers have a decimal comma (`LC_NUMERIC=fr_FR.UTF-8`), on Linux and macOS. The window's toolkit
//! (GTK) takes the listener's locale for the whole program as it starts, and mpv makes no player under one that writes
//! 1,5 for 1.5: Stash had no sound there. A test program of its own: a locale is the whole process's.
#![cfg(unix)]

mod common;

use std::ffi::{CStr, CString, c_int, c_void};

use common::*;
use stash_core::audio::EndReason;

/// What the process has for `category` now.
fn locale(category: c_int) -> String {
    unsafe { CStr::from_ptr(libc::setlocale(category, std::ptr::null())) }
        .to_string_lossy()
        .into_owned()
}

fn decimal_point() -> String {
    unsafe { CStr::from_ptr((*libc::localeconv()).decimal_point) }
        .to_string_lossy()
        .into_owned()
}

/// Takes a locale with a decimal comma for the whole program, as GTK takes the listener's: `STASH_COMMA_LOCALE`, which
/// has to be there then (GitHub's checks set it), else one this computer happens to have.
fn take_a_comma_locale() -> Option<String> {
    let named = std::env::var("STASH_COMMA_LOCALE").ok();
    let names = match &named {
        Some(name) => vec![name.as_str()],
        None => vec![
            "fr_FR.UTF-8",
            "fr_FR.utf8",
            "de_DE.UTF-8",
            "de_DE.utf8",
            "nl_NL.UTF-8",
            "nl_NL.utf8",
        ],
    };
    let taken = names.into_iter().find(|name| {
        let name = CString::new(*name).unwrap();
        !unsafe { libc::setlocale(libc::LC_ALL, name.as_ptr()) }.is_null()
    });
    assert!(
        named.is_none() || taken.is_some(),
        "this computer has no locale {named:?}"
    );
    taken.map(str::to_owned)
}

/// Whether this libmpv makes a player as the process is now.
fn makes_a_player(library: &std::path::Path) -> bool {
    unsafe {
        let lib = libloading::Library::new(library).unwrap();
        let create: libloading::Symbol<unsafe extern "C" fn() -> *mut c_void> =
            lib.get(b"mpv_create\0").unwrap();
        let destroy: libloading::Symbol<unsafe extern "C" fn(*mut c_void)> =
            lib.get(b"mpv_terminate_destroy\0").unwrap();
        let handle = create();
        if !handle.is_null() {
            destroy(handle);
        }
        !handle.is_null()
    }
}

#[test]
fn there_is_sound_where_numbers_have_a_decimal_comma() {
    let Some(library) = library() else { return };
    let Some(name) = take_a_comma_locale() else {
        eprintln!("SKIPPED: this computer has no locale with a decimal comma");
        return;
    };
    assert_eq!(decimal_point(), ",");
    let (letters, times) = (locale(libc::LC_CTYPE), locale(libc::LC_TIME));
    eprintln!(
        "under {name}, libmpv alone makes a player: {}",
        makes_a_player(&library)
    );

    let dir = scratch("locale");
    let song = dir.join("song.wav");
    write_wav(&song, RATE, &signal(RATE as usize / 2));
    // From a thread of its own, as the player may be made on any.
    let played = std::thread::spawn(move || {
        play_to_file(&library, &[&song.to_string_lossy()], &dir.join("out.wav"))
    })
    .join()
    .unwrap();
    assert_eq!(played.ended, [EndReason::Eof], "{}", played.log_text());

    // Only how numbers are written has changed: the letters, the dates and the rest stay the listener's.
    assert_eq!(decimal_point(), ".");
    assert_eq!(locale(libc::LC_NUMERIC), "C");
    assert_eq!(
        (locale(libc::LC_CTYPE), locale(libc::LC_TIME)),
        (letters, times)
    );
}
