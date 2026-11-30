//! The library a patched libmpv loads (`stash_tuning.dll`), opened the way mpv will open it: with `libloading`, by
//! symbol. What it puts out is identical, bit for bit, to what the rlib's [`Tuner`] puts out for the same input.

mod common;

use std::ffi::c_void;
use std::path::PathBuf;

use common::partials;
use stash_tuning::Tuner;

/// The built library: `cargo test` puts the cdylib beside the test programs (in `deps/`, maybe with a hash in its
/// name), or one level up. The newest match.
fn library() -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    let deps = exe.parent().unwrap();
    let (prefix, suffix) = if cfg!(windows) {
        ("stash_tuning", ".dll")
    } else if cfg!(target_os = "macos") {
        ("libstash_tuning", ".dylib")
    } else {
        ("libstash_tuning", ".so")
    };
    // Where the cdylib lands depends on the cargo layout: beside the test programs, or one level up, or (the newer
    // layout) under `build/stash-tuning/<hash>/out`. Look in each, going up from the test program.
    let mut dirs: Vec<PathBuf> = Vec::new();
    for up in deps.ancestors().take(5) {
        dirs.push(up.to_path_buf());
        dirs.push(up.join("deps"));
        if let Ok(hashes) = std::fs::read_dir(up.join("build").join("stash-tuning")) {
            dirs.extend(hashes.flatten().map(|h| h.path().join("out")));
        }
    }
    let mut found: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let stem_ok = name.starts_with(prefix) && name.ends_with(suffix) && !name.contains(".dll.");
            // `stash_tuning.dll`, `stash_tuning-<hash>.dll` and not `stash_tuning.dll.lib` / `.exp`.
            if stem_ok && let Ok(modified) = entry.metadata().and_then(|m| m.modified()) {
                found.push((modified, entry.path()));
            }
        }
    }
    found.sort();
    found
        .pop()
        .unwrap_or_else(|| panic!("no built stash_tuning library near {}", deps.display()))
        .1
}

struct Dll {
    lib: libloading::Library,
}

impl Dll {
    fn open() -> Dll {
        // SAFETY: our own library, which runs nothing on load.
        Dll { lib: unsafe { libloading::Library::new(library()) }.expect("the library loads") }
    }
    /// A function by name, as mpv's loader does it.
    fn sym<T>(&self, name: &str) -> libloading::Symbol<'_, T> {
        // SAFETY: the caller names the type that goes with the symbol (see the header).
        unsafe { self.lib.get(name.as_bytes()) }.unwrap_or_else(|e| panic!("{name}: {e}"))
    }
}

#[test]
fn the_library_says_its_version_and_refuses_what_it_cannot_make() {
    let dll = Dll::open();
    let version = dll.sym::<unsafe extern "C" fn() -> i32>("stash_tuning_version");
    assert_eq!(unsafe { version() }, 1);
    let create = dll.sym::<unsafe extern "C" fn(i32, i32) -> *mut c_void>("stash_tuning_create");
    let destroy = dll.sym::<unsafe extern "C" fn(*mut c_void)>("stash_tuning_destroy");
    let latency = dll.sym::<unsafe extern "C" fn(*mut c_void) -> i32>("stash_tuning_latency");
    let active = dll.sym::<unsafe extern "C" fn(*mut c_void) -> i32>("stash_tuning_active");
    unsafe {
        assert!(create(0, 44_100).is_null());
        assert!(create(2, 0).is_null());
        assert!(create(-1, -1).is_null());
        // A null handle is fine everywhere.
        assert_eq!(latency(std::ptr::null_mut()), 0);
        assert_eq!(active(std::ptr::null_mut()), 0);
        destroy(std::ptr::null_mut());
        let t = create(2, 48_000);
        assert!(!t.is_null());
        assert!(latency(t) > 0);
        assert_eq!(active(t), 0, "standard until a reference is set");
        destroy(t);
    }
}

/// `chunk` frames at a time through the DLL, with the same calls mpv's patch will make: create, set, reset, process
/// the stream and then the latency of silence.
fn through_the_dll(rate: i32, input: &[f32], hz: f64, cents: f64, chunk: usize) -> Vec<f32> {
    let dll = Dll::open();
    let create = dll.sym::<unsafe extern "C" fn(i32, i32) -> *mut c_void>("stash_tuning_create");
    let destroy = dll.sym::<unsafe extern "C" fn(*mut c_void)>("stash_tuning_destroy");
    let latency = dll.sym::<unsafe extern "C" fn(*mut c_void) -> i32>("stash_tuning_latency");
    let set = dll.sym::<unsafe extern "C" fn(*mut c_void, f64, f64)>("stash_tuning_set");
    let active = dll.sym::<unsafe extern "C" fn(*mut c_void) -> i32>("stash_tuning_active");
    let reset = dll.sym::<unsafe extern "C" fn(*mut c_void)>("stash_tuning_reset");
    let process = dll.sym::<unsafe extern "C" fn(*mut c_void, *mut f32, i32)>("stash_tuning_process");
    let mut out = input.to_vec();
    unsafe {
        let t = create(2, rate);
        assert!(!t.is_null());
        set(t, hz, cents);
        assert_eq!(active(t), 1);
        reset(t);
        for piece in out.chunks_mut(chunk * 2) {
            process(t, piece.as_mut_ptr(), (piece.len() / 2) as i32);
        }
        let mut tail = vec![0.0f32; latency(t) as usize * 2];
        process(t, tail.as_mut_ptr(), (tail.len() / 2) as i32);
        out.extend(tail);
        destroy(t);
    }
    out
}

fn through_the_rlib(rate: u32, input: &[f32], hz: f64, cents: f64, chunk: usize) -> Vec<f32> {
    let mut tuner = Tuner::new(2, rate).unwrap();
    tuner.set(hz, cents);
    tuner.reset();
    let mut out = input.to_vec();
    for piece in out.chunks_mut(chunk * 2) {
        tuner.process(piece);
    }
    out.extend(tuner.drain());
    out
}

#[test]
fn the_dll_gives_exactly_what_the_rlib_gives() {
    for rate in [44_100u32, 96_000] {
        let mono = partials(rate, &[55.0, 82.41, 440.0, 880.0, 1320.0], rate as usize * 2);
        // Loud enough that the limiter works too.
        let input: Vec<f32> = mono.iter().flat_map(|v| [(*v * 6.0) as f32, (*v * 4.0) as f32]).collect();
        for (hz, cents) in [(432.0, 0.0), (444.0, 12.5)] {
            let dll = through_the_dll(rate as i32, &input, hz, cents, 2048);
            let rlib = through_the_rlib(rate, &input, hz, cents, 2048);
            assert_eq!(dll.len(), rlib.len());
            assert!(dll == rlib, "{rate} Hz at {hz}: the DLL and the rlib differ");
            // And it is not the input passed through.
            assert!(dll[..input.len()] != input[..]);
        }
    }
}

#[test]
fn the_dll_follows_a_changing_reference_as_the_rlib_does() {
    let rate = 48_000u32;
    let mono = partials(rate, &[220.0, 330.0], rate as usize);
    let input: Vec<f32> = mono.iter().flat_map(|v| [*v as f32; 2]).collect();

    let dll = Dll::open();
    let create = dll.sym::<unsafe extern "C" fn(i32, i32) -> *mut c_void>("stash_tuning_create");
    let destroy = dll.sym::<unsafe extern "C" fn(*mut c_void)>("stash_tuning_destroy");
    let set = dll.sym::<unsafe extern "C" fn(*mut c_void, f64, f64)>("stash_tuning_set");
    let reset = dll.sym::<unsafe extern "C" fn(*mut c_void)>("stash_tuning_reset");
    let process = dll.sym::<unsafe extern "C" fn(*mut c_void, *mut f32, i32)>("stash_tuning_process");

    let mut from_dll = input.clone();
    let mut from_rlib = input.clone();
    let mut tuner = Tuner::new(2, rate).unwrap();
    tuner.set(432.0, 0.0);
    tuner.reset();
    unsafe {
        let t = create(2, rate as i32);
        set(t, 432.0, 0.0);
        reset(t);
        for (n, (a, b)) in from_dll.chunks_mut(960).zip(from_rlib.chunks_mut(960)).enumerate() {
            if n == 20 {
                // 432 -> 444 live, and a song offset that glides.
                set(t, 444.0, 20.0);
                tuner.set(444.0, 20.0);
            }
            if n == 30 {
                set(t, 444.0, -20.0);
                tuner.set(444.0, -20.0);
            }
            process(t, a.as_mut_ptr(), 480);
            tuner.process(b);
        }
        destroy(t);
    }
    assert!(from_dll == from_rlib);
}
