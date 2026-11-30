//! Builds the engine: Android's `stash_tuning_core.h` (Signalsmith Stretch, with the STASH PATCH) behind `shim.cpp`.
//!
//! Optimised in every profile, as Android's CMake does: the engine is all number-crunching and runs up to 10 times
//! slower unoptimised, which would stutter a debug build's playback.

use std::fs;

fn main() {
    let stretch = "cpp/third_party/signalsmith-stretch/signalsmith-stretch.h";
    // A re-vendored header that lost the patch would build fine and quietly put every retuned note 0.4 to 3 Hz off:
    // refuse to build it (Android's CMake does the same).
    let header = fs::read_to_string(stretch).expect("the vendored signalsmith-stretch.h is missing");
    assert!(
        header.contains("STASH PATCH"),
        "{stretch} is missing the STASH PATCH (see cpp/README.md)"
    );

    let mut build = cc::Build::new();
    build
        .cpp(true)
        .file("cpp/shim.cpp")
        .include("cpp")
        .include("cpp/third_party")
        .opt_level(3)
        .debug(false)
        .warnings(true)
        .define("NDEBUG", None);
    if build.get_compiler().is_like_msvc() {
        // The flags of the comparison build in the investigation (and Android's host test): /O2 /fp:fast.
        build
            .flag("/O2")
            .flag("/fp:fast")
            .flag("/EHsc")
            .flag("/std:c++17")
            .define("_USE_MATH_DEFINES", None);
    } else {
        // Android's CMakeLists.txt.
        build.flag("-O3").flag("-ffast-math").std("c++17");
    }
    build.compile("stash_tuning_shim");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=cpp");
}
