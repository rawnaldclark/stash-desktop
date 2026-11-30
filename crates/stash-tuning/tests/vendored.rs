//! The vendored engine is the phone's, byte for byte. These hashes are the SHA-256 of the files as they are in MP3APK
//! (`core/media/src/main/cpp/`, `origin/master` f7d3b296f7d8e1a0ea6734aaccdaccc1f66e5c4b). Re-vendoring is a
//! deliberate act in both repos: copy the files, change the hashes here, re-run the pitch tests.

use std::path::Path;

use sha2::{Digest, Sha256};

const VENDORED: [(&str, &str); 6] = [
    ("stash_tuning_core.h", "cb6a2fe21f16a64629810ec3a93238ade01511990d8d5ca5bfcb7a86c3aec807"),
    (
        "third_party/signalsmith-stretch/signalsmith-stretch.h",
        "c35c32fe2553ce21b41b9e7898d9d6158a431708cdfb9c8dc5f94dde06d56e19",
    ),
    (
        "third_party/signalsmith-stretch/LICENSE.txt",
        "ee2ef82481ffb445ecdd4b3a4c1f82c0cddb2da8fe39d8e8dc384fffb3e7f06f",
    ),
    (
        "third_party/signalsmith-linear/fft.h",
        "fb55f69ac14cdbac66b9c76053069ff63bc36d18af20d8c028b9acc0aad6516a",
    ),
    (
        "third_party/signalsmith-linear/stft.h",
        "7422ff5ddc2a017dc0587dcce99ce5ba30a2414bc2996081f6b00d56905d9b8c",
    ),
    (
        "third_party/signalsmith-linear/LICENSE.txt",
        "072b5e9eb5b22880bdf6256324654cf3ce53dba828edb911921121e1be09d9c3",
    ),
];

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn the_vendored_files_are_the_phones_byte_for_byte() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("cpp");
    for (name, want) in VENDORED {
        let bytes = std::fs::read(root.join(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(
            hex(&Sha256::digest(&bytes)),
            want,
            "{name} is not the file from MP3APK (line endings changed? see .gitattributes)"
        );
    }
}

#[test]
fn the_stretch_header_carries_the_stash_patch() {
    let header = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("cpp/third_party/signalsmith-stretch/signalsmith-stretch.h"),
    )
    .unwrap();
    // Both places the patch is made; build.rs refuses to build without it, the pitch tests would catch a lost one.
    assert!(header.matches("STASH PATCH").count() >= 2);
}
