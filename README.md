# Stash desktop

A desktop music client for Windows, macOS and Linux, from the people who make [Stash](https://github.com/rawnaldclark/Stash) for Android.

Installers for Windows, macOS and Linux are on the [Releases](https://github.com/rawnaldclark/stash-desktop/releases) page.

## Install

Download the file for your computer from the newest release. Stash isn't signed with Microsoft or Apple yet, so both ask you once before they open it.

- **Windows 10 or 11:** run `Stash_<version>_x64-setup.exe`. When Windows shows "Windows protected your PC", choose **More info**, then **Run anyway**. It installs for your user only and asks for no administrator rights.
- **macOS 15 or newer, on a Mac with an M1 or newer:** open `Stash_<version>_aarch64.dmg` and drag Stash to Applications. The first time you open it, macOS says it can't check it: click **Done**, then **Open Anyway** in System Settings › Privacy & Security. After an update, macOS also asks for your login password before Stash opens, so the new version can read the sign-ins the old one kept: type it and click **Always Allow**.
- **Ubuntu 24.04, and systems built on it such as Linux Mint 22 (64-bit Intel or AMD):** `sudo apt install ./Stash_<version>_amd64.deb`.
- **Other Linux systems as new as Ubuntu 24.04 (64-bit Intel or AMD), such as Debian 13, Fedora 43 or Arch:** allow `Stash_<version>_amd64.AppImage` to run, then open it. It brings its own audio engine along; the `.deb` would play with your system's there. Ubuntu 22.04, Linux Mint 21 and Debian 12 are too old for it. If the window stays white, as it did on Fedora 40, start it from a terminal with `WEBKIT_DISABLE_DMABUF_RENDERER=1` in front.

Open Stash, and add a music folder in Settings › Library, or bring your library over from the phone or the web player.

Your library is one file: `%LOCALAPPDATA%\Stash\library.db` on Windows, `~/Library/Application Support/Stash/library.db` on a Mac, `~/.local/share/Stash/library.db` on Linux. Uninstalling leaves it where it is. Keep a copy of anything you can't replace.

What to expect:

- It has been used daily on one Windows 10 computer. Other sound cards, screens and very large libraries are where it is most likely to surprise. The Mac and Linux versions are new.
- Apart from YouTube Music, every source is an add-on you add yourself in Settings › Sources.
- There is no auto-update yet: a new version is a new download.
- Report anything wrong in [Issues](https://github.com/rawnaldclark/stash-desktop/issues), with what you did and what you saw.

Every installer carries a build of [mpv](https://mpv.io)'s `libmpv` (GPL), which does the playing; on Windows it is the exact build `scripts/fetch-mpv.ps1` pins. Stash itself is GPL-3.0-or-later.

## What it is

- **Your library is the product.** Local files and tracks from add-ons live in one database on your computer, with real offline playback, and everything in it can be exported in an open format.
- **Sources are add-ons.** Apart from YouTube Music, Stash desktop ships with no music sources. You add the ones you want, in the order you want them asked, and you can see which one served each song. Add-ons speak the same HTTP add-on protocol the Stash Android app uses.
- **A native audio path.** Audio never passes through a web view: gapless playback, an exclusive bit-perfect mode, and quality shown as decoded, not as labelled.
- **Fast and light.** A hundred-thousand-track library should open, scroll and search without a wait.
- **Your phone and your desktop work together.** Bring your library over from the Android app or the web player, keep them in step by signing in on both, and use your phone as the remote.

## How it is built

```
crates/stash-core   the core: library database (SQLite + full-text search), folder scanning, the audio
                    engine (libmpv, loaded at run time) and the add-on client
crates/stashd       the core without a window: the local API (`serve`) and commands to scan, measure
                    and check a sound card
apps/desktop/ui     the window's UI (SvelteKit, built to static files): the Stash web player's screens, on top of
                    the local API
apps/desktop/src-tauri  the desktop shell (Tauri): one program holding the core and the UI, in a window
scripts/            fetch-mpv.ps1 downloads the pinned libmpv build the engine is tested against
```

The window (a Tauri shell around the UI) talks to the core only through the core's local API (`stashd serve`), the same API the phone remote uses. That keeps the shell replaceable and the core the part that has to be right.

The UI is the Stash web player's, ported: its screens, styles and fonts. Only the UI came across. Everything behind the screens is written for the desktop, on top of the core's API.

## Measurements

Milestone 1 is a measured prototype: prove the risky parts with numbers before building the product. Results so far are in [docs/measurements.md](docs/measurements.md).

## Build and try

You need [Rust](https://rustup.rs) (stable). On Windows you also need the Visual Studio C++ build tools.

```
cargo test
cargo build --release
target/release/stashd synth --db test.db --tracks 100000
target/release/stashd bench --db test.db
```

`synth` makes a library of made-up tracks (the same every time for the same seed); `bench` measures opening, searching and paging it. `stashd synth-files --dir <folder> --covers` writes made-up tracks as real tagged files with covers, for trying the window on something that looks like music.

To use your own music instead: `target/release/stashd scan --db my.db <your music folder>` reads the tags of every audio file under the folder into a library. Run it again any time: only new and changed files are read, and files that are gone are marked missing, not deleted.

Radio, and autoplay with similar artists, need the address of Stash's Last.fm proxy when the program is built (`STASH_LASTFM_PROXY`; for `stashd serve`, `--lastfm-proxy`). Without it they are left out, and autoplay picks from your library.

To see the UI: `cd apps/desktop/ui && npm install && npm run build`, then `target/release/stashd serve --db test.db --ui apps/desktop/ui/dist` and open http://127.0.0.1:47821.

To run the desktop app on that library: build the UI as above, then `cargo build --release -p stash-desktop` and start `target/release/stash-desktop` with `STASH_DB` set to the path of `test.db`. Without `STASH_DB` it opens (and creates) an empty library in your user data folder; Settings › Library › Add folder scans one in.

To hear it, the programs need libmpv: copy `third_party/mpv/libmpv-2.dll` beside them in `target/release/`, or set `STASH_MPV_LIBRARY` to its path. Then click a song. The bar at the bottom shows what is playing, its format as the engine decoded it, and one word for what happened on the way to the sound card (Bit-perfect, Lossless, Resampled or Lossy). Settings › Sound chooses the output it plays through (kept, and taken back when it is plugged in again), has an equalizer for each output (Bass, Treble, and a correction read from a file in Equalizer APO's format, such as the ones AutoEq makes for headphones), evens out loudness from the songs' ReplayGain tags (by song or by album), has the switch that takes the sound card for Stash alone, and Autoplay, which goes on with songs like the last ones when the queue ends: your own first, then your add-ons', with similar artists from Last.fm when the build has it. Start radio (a song's menu, an artist's page, or Ctrl+K) does the same from any song or artist. The bar says Bit-perfect only when nothing touches the samples: the sound card for Stash alone, the volume at 100, no ReplayGain on that song and the equalizer off. The system's media controls (the keyboard's media keys, the volume overlay) work the window, the bar's mini player button (or the tray's) swaps it for a small window that stays on top, and the Lyrics button shows a song's words in time: a `.lrc` file beside the song or the lyrics in its tags first, then your add-ons, then LRCLIB (Settings › Lyrics switches that off). `stashd serve --silent` plays to nowhere, for trying the window without sound.

To bring your library over from Stash on your phone or the web: on the phone, Settings › Library & Storage › Export for Stash on the web; in the web player, Settings › Your library › Save a backup. Then in the window, Settings › Library › Import (or `target/release/stashd import --db my.db <the file>`). The phone's Backup (.zip, from Settings › Library & Storage › Backup) is taken too, and brings more: every play, your downloads and your saved albums. Likes, playlists and plays come in. A song you already have as a file stays that file; any other song plays through your add-ons. Importing only adds, so the same file can be imported again. The way back is the same file: like songs and make playlists here, then Settings › Library › Export (or `target/release/stashd export --db my.db <file>`) and import it on the phone or the web.

To try add-ons without having one: `target/release/stashd demo-addon --dir <a music folder>` serves that folder on this computer the way an add-on serves a catalogue, and prints its link. In the window, open Settings › Sources, paste the link, and search: the add-on's results appear under your library's. A song's menu has Download, and Liked and each playlist have a download button: the song is saved as a file (in Stash in your Music folder; Library › Downloads can change that), tagged and with its cover, and from then on plays with no connection. Library › Downloads lists what is saved and what is on the way. A song none of your add-ons has, when you play or save it, goes on Library › Not found: open it, pick the add-on's song that is it, and it plays from there from then on. Ctrl+K opens a box that finds anything in your library and does anything the window can. Shuffle spreads each artist's songs out, so two by one artist rarely come together. A smart playlist fills itself by rules (liked and not played in three months, most played this month, lossless only) and changes as your library does. What you play can go to ListenBrainz, or a server that speaks its language, and waits on this computer while there is no connection. Offline, Stash plays only what is on this computer (your files, songs saved, and songs kept as they played) and asks no add-on. Shortcuts that work in any app (play or pause, skip, the volume, like the song playing) can be switched on in Settings. A playlist, or your liked songs, can be kept on this computer: their songs are saved, and so are songs added later. Library › Songs can list only the songs on this computer, and does so by itself while Stash is offline. Any song or artist can be left out of what Stash plays on its own ("Don't play"), and the phone's blocklist comes over on import. Songs can be picked in any list (Ctrl or Shift+click, Ctrl+A) and played, queued, added to a playlist, liked, downloaded or taken out of a playlist together. Playlists can be grouped in folders: carry one onto a folder in the sidebar, or use its menu; a folder folds shut in the sidebar and opens in Library › Playlists. A song by several artists ("A & B", "A feat. B") links each to their own page, and an artist's page lists their songs with others. A playlist file from another player (.m3u, .m3u8: foobar2000, MusicBee, VLC) comes in as a playlist (the + in the sidebar, or Settings), and a playlist or your likes go out as one. A song played from an add-on is kept on this computer as it plays (Settings › Library › Keep songs you play), so next time it plays with no connection and without asking the add-on. Stash desktop comes with no add-ons; each is added by its link, and the link stays in your library file (it can carry your key, so the window never shows it).

The audio tests need libmpv. On Windows, `powershell -ExecutionPolicy Bypass -File scripts/fetch-mpv.ps1` puts the pinned build in `third_party/mpv/` (it needs 7-Zip). Elsewhere, point `STASH_MPV_LIBRARY` at your system's libmpv. Without it those tests say they were skipped and the rest still run.

Stash accounts are compiled in by `STASH_ACCOUNTS=1` in the environment of the build (`option_env!` in `crates/stashd/src/account.rs`), so an installer made with it has them on without anything set on the listener's computer. A build without it has them off, and a dev run can still turn them on by setting `STASH_ACCOUNTS=1` when it starts. Sessions are on in a release build (`VITE_STASH_SESSIONS` in `apps/desktop/ui/.env.production`).

To build the Windows installer: run `scripts/fetch-mpv.ps1` (the installer carries `third_party/mpv/libmpv-2.dll`), build the UI as above, then in `apps/desktop/src-tauri` run `npx @tauri-apps/cli@2 build`. The installer is written to `target/release/bundle/nsis/`.

## macOS (Apple Silicon)

A faithful port of the same app to macOS `aarch64-apple-darwin` (Apple Silicon, e.g. M1). It needs the macOS its Homebrew libraries were built for, which is the one it was built on, or a newer one: macOS 15 for the build GitHub makes. The app says so itself (`scripts/build-macos.sh` writes it in). Nothing in the app changes; only Tauri packaging is macOS-specific (`apps/desktop/src-tauri/tauri.macos.conf.json`, `icon.icns`, ad-hoc signing + `Entitlements.plist`, `STASH_MPV_LIBRARY`/Homebrew libmpv). Windows is unaffected (`tauri.windows.conf.json`).

Prerequisites (on this Mac, with Xcode Command Line Tools installed):

```
brew install rust node mpv          # Rust stable >=1.85; Node; libmpv (client API 2.x, libmpv.2.dylib)
```

Build (UI → `.app` + `.dmg`; Stash Account + sync compiled in, `STASH_ACCOUNTS=1`, as on Windows):

```
scripts/build-macos.sh
# or manually:
cd apps/desktop/ui && npm install && npm run build
cd ../src-tauri && STASH_ACCOUNTS=1 npx @tauri-apps/cli@2 build
```

Outputs: `target/release/bundle/macos/Stash.app` and `target/release/bundle/dmg/Stash_<version>_aarch64.dmg`. The page inspector is left out of a release build; to have it, add `--features devtools` to the `tauri build` line and start the app with `STASH_DEVTOOLS=1` (a debug build always has it). Run a core-only build with `cargo build --release` / `cargo test` (no window).

**Audio (libmpv).** libmpv is loaded at run time, not linked. `scripts/build-macos.sh` produces a **self-contained `.app`**: it bundles `libmpv.2.dylib` + its transitive dylibs into `Contents/MacOS`/`Contents/Frameworks`, rewrites install names to `@loader_path`, and ad-hoc re-signs — **no `brew install mpv` needed at run time.** (`dylibbundler` is a build dependency; `brew install mpv` is the build-time libmpv source.) Found in order: `STASH_MPV_LIBRARY`, beside the program (bundled `libmpv.2.dylib`), then Homebrew (`/opt/homebrew/lib`, `/opt/homebrew/opt/mpv/lib`, `/usr/local/lib`, `/usr/local/opt/mpv/lib`). A bare `npx @tauri-apps/cli@2 build` does **not** bundle libmpv; use the script. (Windows bundles `libmpv-2.dll`.) `hardenedRuntime` is false because bundled libmpv uses LuaJIT; distribution still wants Developer-ID + notarization (+ `com.apple.security.cs.allow-unsigned-executable-memory`).

**Library, Stash Account, sync.** Unchanged. Your library file (`STASH_DB`, else `~/Library/Application Support/Stash/library.db`; the Windows `%LOCALAPPDATA%\Stash\library.db` equivalent), Stash Account (`STASH_ACCOUNTS=1` at build or run time), sync, secrets (owner-only file, not DPAPI off Windows), library export/import, `stashd import`, and `stashd serve` behave as on Windows. One macOS difference: **USB-MTP phone transfer (`stash-core/src/phone.rs`, Windows Portable Devices) is Windows-only**, so the first page and Settings › Library leave it out here; use **Stash Account sync**, **library export/import**, or `stashd import` to bring your phone library over. 

**Gatekeeper.** A locally built, ad-hoc-signed app runs on this Mac with no extra step. NOTE: `macOS.hardenedRuntime` is **false** because Homebrew `libmpv` uses **LuaJIT** built-ins; hardened runtime + code signing causes `CODESIGNING / Invalid Page` kills (`*/stats`/`load_builtin`). Ad-hoc + no hardened runtime needs no Gatekeeper step locally. The `.dmg` is not notarized; on another Mac, open it as described under Install, or run `xattr -dr com.apple.quarantine Stash.app`. Notarization additionally requires a Developer ID + `hardenedRuntime=true`, which conflicts with Homebrew libmpv/LuaJIT unless unsigned-executable-memory is also allowed and libmpv is bundled — not verified here.

## Linux (x86_64)

Built on Ubuntu 24.04 as a `.deb` and an AppImage (`.github/workflows/platforms.yml`). Both carry their own `libmpv.so.2` in `/usr/lib/stash/`: mpv 0.42, the release the Windows and macOS builds play with, built by `scripts/build-libmpv-linux.sh`. Stash loads that one before the system's, because a distribution's mpv may not do: 0.37 (Ubuntu 24.04) has no `pitch` property, which Tuning needs, and 0.41 (Ubuntu 26.04) drops a few milliseconds of audio each time the equalizer changes mid-song. The carried library uses the system's FFmpeg, which is why the `.deb` still depends on `libmpv2`: that package brings the same libraries. The AppImage has a second one in `/usr/lib/stash/pulse/`, the same mpv without PipeWire: the first cannot be loaded on a system that has no PipeWire at all, and Stash plays with this one there.

To build it yourself: install the packages the workflow's first step lists, run `bash scripts/build-libmpv-linux.sh apps/desktop/src-tauri/linux`, build the UI, then in `apps/desktop/src-tauri` run `npx @tauri-apps/cli@2 build --bundles deb,appimage`. To run the tests against it, point `STASH_MPV_LIBRARY` at `apps/desktop/src-tauri/linux/libmpv.so.2`.

## License

GPL-3.0-or-later. See [LICENSE](LICENSE).

`crates/stash-mornye`, which runs Mornye (SpotiFLAC-format) extensions, is a port of the Mornye host in [Lokal](https://github.com/lokal-music/mobile) (GPL-3.0); its prelude (`prelude.js`) is Lokal's, unchanged.
