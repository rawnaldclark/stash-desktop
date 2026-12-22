//! The audio engine: what turns a file or a stream into sound. Audio never passes through the window.
//!
//! The engine is mpv ([`mpv::Mpv`]), configured for music: no video, no scripts, no config files, gapless between
//! tracks of one format. Where the sound goes is an [`Output`]: the sound card (shared, or exclusively and
//! unresampled), nowhere (tests), or a file of exactly the samples the card would have received (measurements).

pub mod mpv;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

pub use mpv::{EndReason, Event, Mpv};

use crate::Result;

/// Where the engine sends its samples.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Output {
    /// The system's audio device. `exclusive` takes the device for Stash alone and plays each track at its own
    /// sample rate with no mixer in between; other programs are silent meanwhile.
    Device { exclusive: bool },
    /// Nowhere, as fast as the decoder goes.
    Null,
    /// Nowhere, at the speed of a sound card: a player with no sound, for tests of pausing and seeking.
    Silent,
    /// A WAV file holding the output stream sample for sample, as fast as the decoder goes.
    PcmFile(PathBuf),
}

/// The environment variable that names the libmpv file to load.
pub const LIBRARY_ENV: &str = "STASH_MPV_LIBRARY";

/// The tuner's entry in the filter list (see [`Engine::keep_tuner`]): mpv's scaletempo2 with a 30 ms window, which mpv
/// then uses for `pitch` in place of the one it adds itself (a 12 ms window: held notes waver and low notes go sharp,
/// measured). It works in floats, so while it is in the list no song reaches the output in its own format, even at a
/// `pitch` of 1 (the values are kept then, measured): it is in the list only while the pitch is not 1.
pub const TUNER: &str = "@tune:scaletempo2=search-interval=40:window-size=30";

/// The output the system would choose now for "the system's choice", by the engine's name for it ("wasapi/{id}"), as
/// the engine finds it when it opens one: Windows' default output for music. None elsewhere, or when it cannot say.
pub fn system_output() -> Option<String> {
    #[cfg(windows)]
    {
        windows_default_output()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

#[cfg(windows)]
fn windows_default_output() -> Option<String> {
    use windows::Win32::Media::Audio::{
        IMMDeviceEnumerator, MMDeviceEnumerator, eMultimedia, eRender,
    };
    use windows::Win32::System::Com::{
        CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
        CoUninitialize,
    };
    // SAFETY: COM is started for this thread for the call alone (and left as it was when it was started already in
    // another mode); the interfaces are released before it is stopped, and the id the system wrote is freed once copied.
    unsafe {
        let started = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let id = (|| {
            let devices: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
            let device = devices.GetDefaultAudioEndpoint(eRender, eMultimedia).ok()?;
            let id = device.GetId().ok()?;
            let text = id.to_string().ok();
            CoTaskMemFree(Some(id.0 as *const _));
            text
        })();
        if started {
            CoUninitialize();
        }
        // The engine names an output by the system's id without its "{0.0.0.00000000}." (measured).
        let id = id?;
        let id = id.strip_prefix("{0.0.0.00000000}.").unwrap_or(&id);
        Some(format!("wasapi/{id}"))
    }
}

/// The libmpv to load: the one [`LIBRARY_ENV`] names, else one beside the running program, else on Linux the one Stash
/// carries ([`carried_dirs`]), else the system's (Homebrew's on macOS, the distribution's on Linux). See
/// [`find_library_in`] + [`brew_dirs`].
pub fn find_library() -> Option<PathBuf> {
    let env = std::env::var_os(LIBRARY_ENV).map(PathBuf::from);
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf));
    let mut dirs = Vec::new();
    #[cfg(all(unix, not(target_os = "macos")))]
    dirs.extend(
        exe_dir
            .as_deref()
            .map(carried_dirs)
            .unwrap_or_default()
            .into_iter()
            .find(|dir| loads(&dir.join(library_name()))),
    );
    dirs.extend(brew_dirs());
    find_library_in(env, exe_dir, library_name(), &dirs)
}

/// Where a Linux package of Stash puts the libmpv it carries, for a program in `exe_dir`: `lib/stash` beside the
/// program's `bin` (`/usr/lib/stash` for the .deb's `/usr/bin`, and the same inside an AppImage). It comes before the
/// system's: a distribution's mpv may lack what Tuning needs, or drop audio when the equalizer changes
/// (`scripts/build-libmpv-linux.sh`). Second, in the AppImage only, the same libmpv without PipeWire: the first cannot be
/// loaded on a system that has no PipeWire at all, and Stash would have no sound there.
#[cfg(any(test, all(unix, not(target_os = "macos"))))]
fn carried_dirs(exe_dir: &Path) -> Vec<PathBuf> {
    let Some(up) = exe_dir.parent() else {
        return Vec::new();
    };
    let stash = up.join("lib").join("stash");
    vec![stash.clone(), stash.join("pulse")]
}

/// Whether the system can load the library at `path`. The libmpv Stash carries on Linux is built on one
/// distribution's FFmpeg; where another is installed it cannot be loaded, and the system's own libmpv plays instead
/// (music still plays; what that mpv lacks, it lacks).
#[cfg(all(unix, not(target_os = "macos")))]
fn loads(path: &Path) -> bool {
    // Loaded and let go of: the engine loads it again when it starts.
    path.is_file() && unsafe { libloading::Library::new(path) }.is_ok()
}

/// Pure core of [`find_library`], in order:
/// 1. `STASH_MPV_LIBRARY` ([`LIBRARY_ENV`]): if set, it must name an existing file, else nothing is used;
/// 2. `name` beside the running program (`exe_dir`);
/// 3. `name` in `extra_dirs` (on macOS, system/Homebrew locations); see [`brew_dirs`].
fn find_library_in(
    env: Option<PathBuf>,
    exe_dir: Option<PathBuf>,
    name: &str,
    extra_dirs: &[PathBuf],
) -> Option<PathBuf> {
    if let Some(path) = env {
        return path.is_file().then_some(path);
    }
    if let Some(dir) = exe_dir {
        let beside = dir.join(name);
        if beside.is_file() {
            return Some(beside);
        }
    }
    extra_dirs
        .iter()
        .map(|dir| dir.join(name))
        .find(|path| path.is_file())
}

/// The libmpv file name for this platform.
fn library_name() -> &'static str {
    if cfg!(windows) {
        "libmpv-2.dll"
    } else if cfg!(target_os = "macos") {
        "libmpv.2.dylib"
    } else {
        "libmpv.so.2"
    }
}

/// Where the system's libmpv is: Homebrew's places on macOS, the distribution's library folders on Linux (the `libmpv2`
/// package and its kin); none on Windows, which uses the one beside the program.
fn brew_dirs() -> Vec<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        ["/opt/homebrew/lib", "/opt/homebrew/opt/mpv/lib", "/usr/local/lib", "/usr/local/opt/mpv/lib"]
            .iter()
            .map(PathBuf::from)
            .collect()
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let multiarch = format!("/usr/lib/{}-linux-gnu", std::env::consts::ARCH);
        [multiarch.as_str(), "/usr/lib64", "/usr/lib", "/usr/local/lib", "/app/lib"]
            .iter()
            .map(PathBuf::from)
            .collect()
    }
    #[cfg(windows)]
    {
        Vec::new()
    }
}

pub struct Engine {
    mpv: Mpv,
    /// The listener asked for the sound card alone (exclusive mode). It is held only while something plays: paused,
    /// the card is given back, so other programs are heard (see [`Engine::set_paused`]).
    exclusive: AtomicBool,
    /// [`TUNER`] goes in the filter list while the pitch is not 1 (see [`Engine::keep_tuner`]).
    tuner: bool,
    /// The filter list starts with [`TUNER`] now.
    tuned: AtomicBool,
}

impl Engine {
    /// Starts an engine on the libmpv at `library`, idle, sending to `output`. Engine log lines of `log_level`
    /// ("no", "error", "warn", "info", "v", "debug") arrive as [`Event::Log`].
    pub fn start(library: &Path, output: &Output, log_level: &str) -> Result<Self> {
        let mut options: Vec<(&str, String)> = vec![
            // A music player: no video, no cover-art window, no scripts, no config files, nothing run for us.
            ("vid", "no".into()),
            ("audio-display", "no".into()),
            ("config", "no".into()),
            ("load-scripts", "no".into()),
            ("ytdl", "no".into()),
            ("input-default-bindings", "no".into()),
            ("terminal", "no".into()),
            // Stay alive between tracks and after the last one.
            ("idle", "yes".into()),
            // Gapless while the format stays the same; a new format reopens the output instead of resampling.
            ("gapless-audio", "weak".into()),
            // Open the next track before this one ends, so a stream is ready at the join.
            ("prefetch-playlist", "yes".into()),
            ("audio-client-name", "Stash".into()),
        ];
        match output {
            Output::Device { exclusive } => options.push((
                "audio-exclusive",
                if *exclusive { "yes" } else { "no" }.into(),
            )),
            Output::Silent => options.push(("ao", "null".into())),
            Output::Null => {
                options.push(("ao", "null".into()));
                options.push(("ao-null-untimed", "yes".into()));
            }
            Output::PcmFile(path) => {
                options.push(("ao", "pcm".into()));
                options.push(("ao-pcm-file", path.to_string_lossy().into_owned()));
            }
        }
        let borrowed: Vec<(&str, &str)> = options
            .iter()
            .map(|(name, value)| (*name, value.as_str()))
            .collect();
        Ok(Self {
            mpv: Mpv::new(library, &borrowed, log_level)?,
            exclusive: AtomicBool::new(matches!(output, Output::Device { exclusive: true })),
            tuner: false,
            tuned: AtomicBool::new(false),
        })
    }

    /// From now on [`TUNER`] goes in front of the filter list while the pitch is not 1, and comes out when it is 1
    /// again: only at a seam ([`Engine::set_filters_at_seam`]), since a filter put in or taken out while a song plays
    /// can be heard. Between seams the list keeps it or not, as it is. [`Engine::filters`] leaves it out.
    pub fn keep_tuner(&mut self) {
        self.tuner = true;
    }

    /// The tuner is to go in or come out at the next seam: the pitch asks for it and it is not in the list, or the
    /// other way round.
    pub fn tuner_due(&self) -> bool {
        self.tuner && self.tuner_wanted() != self.tuned.load(Ordering::SeqCst)
    }

    /// The tuner is kept and the pitch is not 1.
    fn tuner_wanted(&self) -> bool {
        self.tuner
            && self
                .mpv
                .get("pitch")
                .and_then(|p| p.parse::<f64>().ok())
                .is_some_and(|p| (p - 1.0).abs() > 1e-9)
    }

    /// Plays `locator` (a path or a URL) now, in place of whatever is playing.
    pub fn play_now(&self, locator: &str) -> Result<()> {
        self.mpv.command(&["loadfile", locator, "replace"])
    }

    /// Queues `locator` after what is playing; it starts by itself (at once, if nothing is playing).
    pub fn play_next(&self, locator: &str) -> Result<()> {
        self.mpv.command(&["loadfile", locator, "append-play"])
    }

    /// Pauses, or plays on. In exclusive mode a pause gives the sound card back (the output is opened again shared,
    /// paused), so other programs are heard while Stash is quiet; playing on takes it again.
    pub fn set_paused(&self, paused: bool) -> Result<()> {
        if paused {
            self.mpv.set("pause", "yes")?;
            self.hold_card(false);
            Ok(())
        } else {
            self.hold_card(true);
            self.mpv.set("pause", "no")
        }
    }

    /// Exclusive mode, asked for or not: held at once when something plays, otherwise when something next plays.
    pub fn set_exclusive(&self, exclusive: bool) -> Result<()> {
        self.exclusive.store(exclusive, Ordering::SeqCst);
        let paused = self.mpv.get("pause").as_deref() == Some("yes");
        let held = exclusive && !paused;
        self.mpv
            .set("audio-exclusive", if held { "yes" } else { "no" })?;
        Ok(())
    }

    /// Whether the listener asked for the sound card alone (it is held only while something plays).
    pub fn exclusive(&self) -> bool {
        self.exclusive.load(Ordering::SeqCst)
    }

    /// In exclusive mode, takes the sound card (`hold`) or gives it back, opening the output again when that changes.
    fn hold_card(&self, hold: bool) {
        if !self.exclusive() {
            return;
        }
        let want = if hold { "yes" } else { "no" };
        if self.mpv.get("audio-exclusive").as_deref() == Some(want) {
            return;
        }
        if self.mpv.set("audio-exclusive", want).is_ok() {
            // With nothing playing there is no output to open again: it opens as asked with the next track.
            let _ = self.mpv.command(&["ao-reload"]);
        }
    }

    /// Jumps to `seconds` from the start of the current track, to the sample (not to the nearest packet).
    pub fn seek_to(&self, seconds: f64) -> Result<()> {
        self.mpv
            .command(&["seek", &format!("{seconds:.3}"), "absolute+exact"])
    }

    pub fn stop(&self) -> Result<()> {
        self.mpv.command(&["stop"])
    }

    /// The audio filter list, through the `af` command (`af set`; `af clr ""` for none). With a chain playing, a list
    /// that cannot be built is refused and the old one stays; with nothing playing, nothing is checked. The tuner stays
    /// in front of `list` if it is in the list now, and stays out if it is not.
    pub fn set_filters(&self, list: Option<&str>) -> Result<()> {
        self.write_filters(list, self.tuned.load(Ordering::SeqCst))
    }

    /// [`Engine::set_filters`] at a seam (a file opens, a seek, the output opened again, or nothing plays): the tuner
    /// also goes in or comes out, as the pitch asks.
    pub fn set_filters_at_seam(&self, list: Option<&str>) -> Result<()> {
        let tuned = self.tuner_wanted();
        self.write_filters(list, tuned)?;
        self.tuned.store(tuned, Ordering::SeqCst);
        Ok(())
    }

    fn write_filters(&self, list: Option<&str>, tuned: bool) -> Result<()> {
        if tuned {
            let whole = match list.filter(|l| !l.is_empty()) {
                Some(list) => format!("{TUNER},{list}"),
                None => TUNER.to_string(),
            };
            return self.mpv.command(&["af", "set", &whole]);
        }
        match list {
            Some(list) => self.mpv.command(&["af", "set", list]),
            None => self.mpv.command(&["af", "clr", ""]),
        }
    }

    /// The audio filter list as mpv holds it ("" for none), without the tuner's entry: what [`Engine::set_filters`]
    /// was given.
    pub fn filters(&self) -> String {
        let list = self.mpv.get("af").unwrap_or_default();
        if !self.tuner {
            return list;
        }
        // mpv prints the list in the order written, so the tuner's entry (which holds no comma) comes first.
        match list.strip_prefix("@tune:") {
            Some(rest) => rest
                .split_once(',')
                .map(|(_, after)| after.to_string())
                .unwrap_or_default(),
            None => list,
        }
    }

    /// Sends `command` with `argument` to the filter `target` inside the list entry labelled `label` (`af-command`):
    /// a change while it plays, with no rebuild. Fails while the entry's graph is not built yet (right after a start
    /// or a seek).
    pub fn filter_command(
        &self,
        label: &str,
        command: &str,
        argument: &str,
        target: &str,
    ) -> Result<()> {
        self.mpv
            .command(&["af-command", label, command, argument, target])
    }

    /// The next thing the engine reports, waiting up to `timeout_seconds`.
    pub fn next_event(&self, timeout_seconds: f64) -> Event {
        self.mpv.wait_event(timeout_seconds)
    }

    /// The player itself, for properties and commands this type has no word for yet.
    pub fn mpv(&self) -> &Mpv {
        &self.mpv
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_root(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("stash-findlib-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    fn touch(p: &Path) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, b"x").unwrap();
    }

    #[test]
    fn find_library_prefers_env_then_beside_then_brew() {
        let name = library_name();
        let root = tmp_root("order");
        let (env, exe, brew) = (root.join("env"), root.join("exe"), root.join("brew"));
        touch(&env.join(name));
        touch(&exe.join(name));
        touch(&brew.join(name));
        let extra = [brew.clone()];

        // 1) STASH_MPV_LIBRARY wins over everything.
        assert_eq!(
            find_library_in(Some(env.join(name)), Some(exe.clone()), name, &extra),
            Some(env.join(name))
        );
        // 1b) A set-but-missing STASH_MPV_LIBRARY is honoured as "no library", not ignored.
        assert_eq!(
            find_library_in(Some(root.join("nope").join(name)), Some(exe.clone()), name, &extra),
            None
        );
        // 2) Next, one beside the running program.
        assert_eq!(find_library_in(None, Some(exe.clone()), name, &extra), Some(exe.join(name)));
        // 3) Next, extra system locations (on macOS, Homebrew).
        let empty_exe = root.join("empty-exe");
        std::fs::create_dir_all(&empty_exe).unwrap();
        assert_eq!(find_library_in(None, Some(empty_exe.clone()), name, &extra), Some(brew.join(name)));
        // 3b) ...also when the executable directory is unknown.
        assert_eq!(find_library_in(None, None, name, &extra), Some(brew.join(name)));
        // 4) Nothing found -> None.
        assert_eq!(find_library_in(None, Some(empty_exe), name, &[]), None);
        assert_eq!(find_library_in(None, None, name, &[]), None);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_linux_package_s_own_libmpv_comes_before_the_system_s() {
        let name = library_name();
        let root = tmp_root("carried");
        let (bin, system) = (root.join("usr").join("bin"), root.join("system"));
        std::fs::create_dir_all(&bin).unwrap();
        let both = carried_dirs(&bin);
        let carried = root.join("usr").join("lib").join("stash");
        assert_eq!(both, [carried.clone(), carried.join("pulse")]);
        touch(&system.join(name));
        let dirs = [carried.clone(), system.clone()];
        // Not there (a build run from the source tree): the system's.
        assert_eq!(find_library_in(None, Some(bin.clone()), name, &dirs), Some(system.join(name)));
        touch(&carried.join(name));
        assert_eq!(find_library_in(None, Some(bin.clone()), name, &dirs), Some(carried.join(name)));
        // One beside the program still wins.
        touch(&bin.join(name));
        assert_eq!(find_library_in(None, Some(bin.clone()), name, &dirs), Some(bin.join(name)));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn a_carried_libmpv_that_cannot_be_loaded_is_passed_over() {
        let root = tmp_root("unloadable");
        let file = root.join(library_name());
        assert!(!loads(&file), "a file that is not there");
        touch(&file);
        assert!(!loads(&file), "a file that is no library");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn library_name_matches_platform() {
        #[cfg(windows)]
        assert_eq!(library_name(), "libmpv-2.dll");
        #[cfg(target_os = "macos")]
        assert_eq!(library_name(), "libmpv.2.dylib");
        #[cfg(all(unix, not(target_os = "macos")))]
        assert_eq!(library_name(), "libmpv.so.2");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn brew_dirs_are_apple_silicon_then_intel() {
        let dirs = brew_dirs();
        assert!(dirs.iter().any(|d| d == Path::new("/opt/homebrew/lib"))); // Apple Silicon
        assert!(dirs.iter().any(|d| d == Path::new("/usr/local/lib"))); // Intel
    }

    #[cfg(windows)]
    #[test]
    fn no_system_places_on_windows() {
        assert!(brew_dirs().is_empty());
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn linux_looks_in_the_distribution_s_library_folders() {
        let dirs = brew_dirs();
        assert!(dirs.iter().any(|d| d == Path::new("/usr/lib")));
        assert!(dirs.iter().any(|d| d.to_string_lossy().ends_with("-linux-gnu")));
    }

    #[test]
    fn the_tuner_entry_is_one_labelled_entry() {
        // `Engine::filters` finds it by its label and ends it at the first comma.
        assert!(TUNER.starts_with("@tune:scaletempo2="));
        assert!(!TUNER.contains(','));
    }
}
