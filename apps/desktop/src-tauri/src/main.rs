//! The desktop window: a shell around the UI, with the core running inside the same program.
//!
//! The shell does two things. It starts the core's local API on a free port of this computer, and it opens a window
//! on the built UI, telling the page where the core is. The page talks to the core over that API and nothing else, so
//! this shell could be replaced by another one without touching the core or the UI.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod media_controls;
mod shortcuts;
mod sign_in;
mod tray;
mod verify;
mod windows;

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result};
use stashd::serve::{Core, Options};
use tauri::utils::config::BackgroundThrottlingPolicy;
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent};

/// A key for this run, given to the window and to no one else: the core answers the window's origin only with it, as
/// a browser gives that origin to any page at tauri.localhost.
fn run_key() -> Result<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| anyhow::anyhow!("no random numbers: {e}"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// The library to open: the one `STASH_DB` names, else `library.db` in this user's Stash data folder.
fn library_path() -> Result<PathBuf> {
    if let Some(path) = std::env::var_os("STASH_DB") {
        return Ok(PathBuf::from(path));
    }
    let base = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|home| PathBuf::from(home).join("Library/Application Support"))
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share"))
            })
    };
    let folder = base.context("this user has no data folder")?.join("Stash Test");
    std::fs::create_dir_all(&folder).with_context(|| format!("creating {}", folder.display()))?;
    Ok(folder.join("library.db"))
}

/// What WebView2 is told besides wry's own arguments: the page's timers run at their pace while the window is hidden in
/// the tray or covered. A session hosted from this computer is run by the page's script (it says each song and its place
/// to the room), and the page follows the player with timers; hidden, WebView2 would hold its timers to one a second, then
/// one a minute, and the room would fall behind.
const KEEP_TIMERS_RUNNING: &str =
    "--disable-background-timer-throttling --disable-renderer-backgrounding --disable-backgrounding-occluded-windows";

/// Gives every WebView2 of this program [`KEEP_TIMERS_RUNNING`], unless the listener set WebView2's arguments themselves.
///
/// Through the environment, not each window's builder: WebView2 adds `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS` to the
/// arguments a program passes (Microsoft's documentation of `CreateCoreWebView2EnvironmentWithOptions`: "it is appended"),
/// so wry's own (today `--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection`) stay as wry sets them, in wry
/// 0.57 and in whatever later wry passes. A builder's `additional_browser_args` would replace wry's instead, and would have
/// to be the same on every window sharing a data folder (WebView2 refuses a second environment with other options), the
/// mini player's too. This way each window gets the same arguments.
fn keep_timers_running() {
    if std::env::var_os("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS").is_none() {
        // SAFETY: the first thing `main` does, before any thread of this program (or of the window's) exists, so nothing
        // reads the environment while it is written.
        unsafe { std::env::set_var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS", KEEP_TIMERS_RUNNING) };
    }
}

fn main() -> Result<()> {
    keep_timers_running();
    // `STASH_BENCH_OUT` asks the page to measure itself and the core to write the numbers there.
    let bench_out = std::env::var_os("STASH_BENCH_OUT").map(PathBuf::from);
    let measuring = bench_out.is_some();

    // One Stash on the listener's own library: opening it again brings the open window to the front instead of a
    // second program playing over the first. A library named by `STASH_DB` (a test, a measurement) runs on its own.
    let own_library = std::env::var_os("STASH_DB").is_none();
    let db = library_path()?;
    // Where Google's sign-in for YouTube keeps its browsing data while it is open (beside the library, apart from the
    // main window's).
    let sign_in_folder = db
        .parent()
        .map(|folder| folder.join("youtube-sign-in"))
        .unwrap_or_else(|| PathBuf::from("youtube-sign-in"));
    // And a Mornye extension's verification page, the same way.
    let verify_folder = db
        .parent()
        .map(|folder| folder.join("mornye-verify"))
        .unwrap_or_else(|| PathBuf::from("mornye-verify"));

    let mut shell = tauri::Builder::default();
    if own_library {
        // First, so a second start ends before anything else of it runs (its core is never opened).
        shell = shell.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            windows::full(app);
        }));
    }
    if !measuring && own_library {
        // The window opens where it was closed, at the size it had. A measurement keeps the one size it is run at, and
        // a library of its own (a test) leaves the listener's window where it was. Never its frame: the window draws its
        // own title bar, and a frame saved by a version before it would bring the Windows one back over it (two bars).
        use tauri_plugin_window_state::StateFlags;
        let kept = StateFlags::all() - StateFlags::DECORATIONS;
        shell = shell.plugin(tauri_plugin_window_state::Builder::default().with_state_flags(kept).build());
    }
    if !measuring {
        // Shortcuts that work in any app (the listener's choice, off unless switched on in Settings).
        shell = shell.plugin(shortcuts::plugin());
        // Links the core opens in the browser (a station's page on Last.fm). The window is granted none of it: only
        // the core asks, through `with_opener`.
        shell = shell.plugin(tauri_plugin_opener::init());
    }
    shell
        .setup(move |app| {
            let core = Core::bind(Options {
                db,
                ui: None,
                port: 0,
                bench_out,
                audio: Some(stash_core::audio::Output::Device {
                    exclusive: std::env::var_os("STASH_EXCLUSIVE").is_some_and(|v| v == "1"),
                }),
                mpv: None,
                play_counts_between_seconds: None,
            })?;
            let port = core.port();
            let key = run_key()?;
            let core = core.with_key(key.clone());
            // Radio and autoplay that knows what is like what, when this build was given the address of Stash's
            // Last.fm proxy (it holds the key; see `stashd::radio`). Never in the source, and never shown.
            let core = match option_env!("STASH_LASTFM_PROXY").filter(|p| !p.trim().is_empty()) {
                Some(proxy) => core.with_similar(proxy),
                None => core,
            };
            // YouTube Music, built in: there before the listener adds any add-on. Left out of a measurement, and
            // when a check of the app asks for it (STASH_NO_YOUTUBE=1), so that neither asks YouTube anything.
            let core = if measuring || std::env::var_os("STASH_NO_YOUTUBE").is_some_and(|v| v == "1") {
                core
            } else {
                core.with_youtube(Default::default(), stash_core::reach::Reach::Internet)
            };
            // The song playing on the listener's Discord profile, under Stash's own Discord application. Another
            // application can be named when the app is built or started (STASH_DISCORD_APP; one that is no
            // application id, such as 0, leaves Discord out). Left out of a measurement.
            let discord = std::env::var("STASH_DISCORD_APP").ok();
            let discord = discord.as_deref().or(option_env!("STASH_DISCORD_APP")).unwrap_or(stashd::discord::STASH);
            let core = match stashd::discord::app_id(Some(discord)) {
                Some(app) if !measuring => core.with_discord(app),
                _ => core,
            };
            // The page may ask for the mini player (a measurement keeps the one window it measures).
            let core = if measuring {
                core
            } else {
                let handle = app.handle().clone();
                let opener = app.handle().clone();
                core.with_window(Arc::new(move |view| windows::show(&handle, view)))
                    .with_sign_in(sign_in::shell(app.handle().clone(), sign_in_folder.clone()))
                    .with_verify(verify::shell(app.handle().clone(), verify_folder.clone()))
                    .with_shortcuts(shortcuts::keys_shell(app.handle().clone(), port))
                    .with_opener(Arc::new(move |link: &str| {
                        use tauri_plugin_opener::OpenerExt;
                        // Only Last.fm's pages and the support page, whatever asks (see `stash_core::supporters::may_open`).
                        stash_core::supporters::may_open(link)
                            && opener.opener().open_url(link, None::<&str>).is_ok()
                    }))
            };
            std::thread::Builder::new()
                .name("stash-core".into())
                .spawn(move || {
                    if let Err(e) = core.run() {
                        eprintln!("the core stopped: {e:#}");
                    }
                })?;
            // Set before any of the page's own script runs.
            // macOS keeps the system's window frame (the traffic lights on the left). Windows and Linux have none: the page
            // draws its own top bar (TitleBar.svelte), with the window's three buttons. The page is told which it is.
            let native_frame = cfg!(target_os = "macos");
            let script = format!(
                "window.__STASH_CORE__ = 'http://127.0.0.1:{port}'; window.__STASH_KEY__ = '{key}'; window.__STASH_BENCH__ = {measuring}; window.__STASH_NATIVE_FRAME__ = {native_frame};"
            );
            let builder = WebviewWindowBuilder::new(app, windows::MAIN, WebviewUrl::App("index.html".into()))
                .title("Stash Test")
                .inner_size(1400.0, 900.0)
                .min_inner_size(640.0, 400.0)
                // Without a system frame the edges still resize the window, and Windows still gives it its shadow.
                .decorations(native_frame)
                .shadow(true)
                // A Mac puts a page nobody sees to sleep after eight minutes, and the session it runs with it: never this one.
                // ([`KEEP_TIMERS_RUNNING`] is the same for Windows; Linux lets its pages run.)
                .background_throttling(BackgroundThrottlingPolicy::Disabled)
                .initialization_script(&script);
            let window = builder.build()?;
            // The page inspector: every debug build has it, a release build only when built with `--features devtools`.
            #[cfg(any(debug_assertions, feature = "devtools"))]
            if std::env::var_os("STASH_DEVTOOLS").is_some_and(|v| v == "1") {
                window.open_devtools();
            }
            app.manage(windows::PageScript(script));
            if !measuring {
                media_controls::start(app.handle().clone(), &window, port);
                tray::start(app.handle(), port);
            }
            Ok(())
        })
        // Closing the window ends Stash, unless the listener chose to keep it playing in the tray (and there is one).
        // Closing the mini player brings the full window back.
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { .. } = event
                && window.label() == windows::MINI
            {
                windows::show_main(window.app_handle());
            }
            if let WindowEvent::CloseRequested { api, .. } = event
                && window.label() == windows::MAIN
            {
                let in_tray = window.app_handle().tray_by_id(tray::ID).is_some();
                if in_tray && tray::keeps_playing() {
                    api.prevent_close();
                    let _ = window.hide();
                    windows::tell_shown(window.app_handle());
                }
            }
            // Minimized (Windows says that as a size of nothing), or back.
            if let WindowEvent::Resized(_) | WindowEvent::Focused(_) = event
                && window.label() == windows::MAIN
            {
                windows::tell_shown(window.app_handle());
            }
        })
        .build(tauri::generate_context!())
        .context("running the window")?
        .run(|_app, _event| {
            // On a Mac a click on the Dock icon brings back the window that was closed into the menu bar.
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen { has_visible_windows: false, .. } = _event {
                windows::full(_app);
            }
        });
    Ok(())
}
