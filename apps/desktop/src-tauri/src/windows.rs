//! The two ways Stash shows itself: the full window, and the mini player, a small window that stays above the others
//! with the song, its cover, where it is, and the controls. The page asks for one or the other through the core
//! (`POST /api/window`), so it talks to nothing but the core; the core hands the ask here.
//!
//! Only one shows at a time: the mini player hides the full window, and the full window closes the mini player. The
//! mini player has no frame of its own; it is moved by its background, and it opens where it was last left.

use std::sync::atomic::{AtomicBool, Ordering};

use stashd::serve::View;
use tauri::utils::config::BackgroundThrottlingPolicy;
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};

pub const MAIN: &str = "main";
pub const MINI: &str = "mini";

/// What every window runs before its page: where the core is.
pub struct PageScript(pub String);

/// Shows `view`, from any thread (the core asks from its own). Says whether the ask was taken.
pub fn show(app: &AppHandle, view: View) -> bool {
    let handle = app.clone();
    app.run_on_main_thread(move || match view {
        View::Full => full(&handle),
        View::Mini => {
            if let Err(e) = mini(&handle) {
                eprintln!("the mini player did not open: {e}");
                full(&handle);
            }
        }
        // The window's own top bar (it has no system frame): its three buttons.
        View::Minimize => {
            if let Some(window) = handle.get_webview_window(MAIN) {
                let _ = window.minimize();
            }
        }
        View::Maximize => {
            if let Some(window) = handle.get_webview_window(MAIN) {
                let _ = if window.is_maximized().unwrap_or(false) {
                    window.unmaximize()
                } else {
                    window.maximize()
                };
            }
        }
        // As the frame's close button: the window's close event decides (the tray keeps it playing, or Stash ends).
        View::Close => {
            if let Some(window) = handle.get_webview_window(MAIN) {
                let _ = window.close();
            }
        }
    })
    .is_ok()
}

/// The full window, back from wherever it went (behind the mini player, in the tray, minimized).
pub fn show_main(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(MAIN) {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
    tell_shown(app);
}

/// Tells the full window's page when nobody can see it any more (minimized, in the tray, behind the mini player), and when
/// they can again: what moves only to be looked at waits meanwhile (`ui/src/lib/ui/shown.svelte.ts`). The page can't tell by
/// itself on Windows: WebView2 is kept awake there for a session's sake (`KEEP_TIMERS_RUNNING` in `main.rs`), so its page
/// never says it's hidden.
pub fn tell_shown(app: &AppHandle) {
    static SHOWN: AtomicBool = AtomicBool::new(true);
    let Some(window) = app.get_webview_window(MAIN) else { return };
    let shown = window.is_visible().unwrap_or(true) && !window.is_minimized().unwrap_or(false);
    if SHOWN.swap(shown, Ordering::Relaxed) != shown {
        let _ = window.eval(format!("window.__STASH_SHOWN__ = {shown}; window.dispatchEvent(new Event('stash-shown'));"));
    }
}

/// The full window, and the mini player closed.
pub fn full(app: &AppHandle) {
    show_main(app);
    if let Some(mini) = app.get_webview_window(MINI) {
        // Closed, not destroyed: where it was is kept for next time.
        let _ = mini.close();
    }
}

fn mini(app: &AppHandle) -> tauri::Result<()> {
    let window = match app.get_webview_window(MINI) {
        Some(window) => window,
        None => {
            let script = app.state::<PageScript>().0.clone();
            WebviewWindowBuilder::new(app, MINI, WebviewUrl::App("index.html?view=mini".into()))
                .title("Stash")
                .inner_size(400.0, 120.0)
                .min_inner_size(300.0, 112.0)
                .decorations(false)
                .always_on_top(true)
                .resizable(true)
                // As the full window: a Mac never puts its page to sleep.
                .background_throttling(BackgroundThrottlingPolicy::Disabled)
                .initialization_script(&script)
                .build()?
        }
    };
    window.show()?;
    window.set_focus()?;
    if let Some(main) = app.get_webview_window(MAIN) {
        main.hide()?;
    }
    tell_shown(app);
    Ok(())
}
