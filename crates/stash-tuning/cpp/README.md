# Vendored engine

Copied **verbatim** from the Android app (MP3APK, `origin/master` at `f7d3b296f7d8e1a0ea6734aaccdaccc1f66e5c4b`),
`core/media/src/main/cpp/`:

| Here | There |
|---|---|
| `stash_tuning_core.h` | `stash_tuning_core.h` |
| `third_party/signalsmith-stretch/signalsmith-stretch.h` | same (Signalsmith Stretch 1.4.0, **with the STASH PATCH**) |
| `third_party/signalsmith-linear/{fft.h,stft.h}` | same (Signalsmith Linear 0.6.4) |
| `third_party/*/LICENSE.txt` | same (MIT) |

`shim.cpp` is ours: a small `extern "C"` face for `stash_tuning_core.h`.

`build.rs` refuses to build if `STASH PATCH` is missing from `signalsmith-stretch.h`, and `tests/vendored.rs` pins the
SHA-256 of every vendored file. Re-vendoring is a deliberate act in both repos: copy the new files, update the hashes in
`tests/vendored.rs`, and re-run the pitch tests. Carry the patch over unless upstream fixed the interpolation (the
reason is at the top of MP3APK's `core/media/src/main/cpp/CMakeLists.txt`).

`.gitattributes` keeps these bytes as they are (no line-ending changes), so the hashes hold on every machine.
