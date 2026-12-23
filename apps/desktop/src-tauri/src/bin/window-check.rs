//! Never merged. Opens real windows with Stash's own settings and Stash's own sign-in and check windows, on a Mac and
//! on Linux, and writes down what the web view does with them:
//!
//!   window-check <what> <old|new> <file to write to> [more]
//!
//! `old` switches the fix off (CHECK_OLD, read in sign_in.rs, verify.rs and stashd's saving.rs on this branch only).
//! No one signs in anywhere: the pages are opened signed out, and the "session" one check uses is made up here and put
//! into a window that shows about:blank.

#[path = "../sign_in.rs"]
mod sign_in;
#[path = "../verify.rs"]
mod verify;
#[allow(dead_code)]
#[path = "../windows.rs"]
mod windows;

use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use stashd::serve::{Core, Options, VerifyWindow};
use tauri::utils::config::BackgroundThrottlingPolicy;
use tauri::webview::Cookie;
use tauri::{AppHandle, Manager, Url, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

static OUT: OnceLock<(Mutex<File>, Instant)> = OnceLock::new();

fn note(line: &str) {
    let (file, began) = OUT.get().expect("the file is open");
    let line = format!("{:7.1}s  {line}", began.elapsed().as_secs_f64());
    println!("{line}");
    let mut file = file.lock().unwrap();
    let _ = writeln!(file, "{line}");
    let _ = file.flush();
}

macro_rules! say { ($($arg:tt)*) => { note(&format!($($arg)*)) } }

fn old() -> bool {
    std::env::var_os("CHECK_OLD").is_some()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |i: usize| args.get(i).cloned().unwrap_or_default();
    let (what, how, file, more) = (arg(0), arg(1), arg(2), arg(3));
    if let Some(folder) = Path::new(&file).parent() {
        let _ = std::fs::create_dir_all(folder);
    }
    let _ = OUT.set((
        Mutex::new(File::create(&file).expect("the file can be written")),
        Instant::now(),
    ));
    // Before any thread is started.
    if how == "old" {
        unsafe { std::env::set_var("CHECK_OLD", "1") };
    }
    match what.as_str() {
        // The sign-in window opens where nobody signs in.
        "cookies" => unsafe { std::env::set_var("CHECK_START", sign_in::MUSIC) },
        "store" => unsafe { std::env::set_var("CHECK_START", "about:blank") },
        _ => {}
    }
    say!(
        "{what} {more} ({}) on {} {}",
        if old() {
            "WITHOUT the fix"
        } else {
            "with the fix"
        },
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    tauri::Builder::default()
        .setup(move |app| {
            let app = app.handle().clone();
            // Whatever hangs, the program ends.
            std::thread::spawn(|| {
                std::thread::sleep(Duration::from_secs(20 * 60));
                say!("GAVE UP after 20 minutes");
                std::process::exit(3);
            });
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(1));
                let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    match what.as_str() {
                        "cookies" => cookies(&app),
                        "store" => store(&app),
                        "pages" => pages(&app),
                        "timer" => timer(&app, &more),
                        "pictures" => pictures(&app),
                        "bin" => bin(),
                        "ffmpeg" => ffmpeg(),
                        other => say!("unknown check: {other}"),
                    }
                }));
                say!(
                    "{}",
                    if ran.is_ok() {
                        "done"
                    } else {
                        "FAILED (panicked)"
                    }
                );
                app.exit(0);
            });
            Ok(())
        })
        .build(tauri::generate_context!("../window-check/tauri.conf.json"))
        .expect("the program starts")
        .run(|_, event| {
            // The last window closing does not end it: only `app.exit` does.
            if let tauri::RunEvent::ExitRequested {
                api, code: None, ..
            } = event
            {
                api.prevent_exit();
            }
        });
}

/// Stash's main window, with the settings main.rs gives it, on this program's own page at Stash's own address.
fn main_window(app: &AppHandle, script: &str) -> WebviewWindow {
    let mut builder = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
        .title("Stash")
        .inner_size(1400.0, 900.0)
        .min_inner_size(640.0, 400.0)
        .decorations(cfg!(target_os = "macos"))
        .shadow(true);
    if !old() {
        builder = builder.background_throttling(BackgroundThrottlingPolicy::Disabled);
    }
    let window = builder
        .initialization_script(script)
        .build()
        .expect("the main window opens");
    loaded(&window);
    window
}

/// What the page answers to `js` (as JSON).
fn ask(window: &WebviewWindow, js: &str) -> String {
    let (tell, told) = mpsc::channel();
    let asked = window.eval_with_callback(js, move |said| {
        let _ = tell.send(said);
    });
    match asked {
        Err(e) => format!("(could not be asked: {e})"),
        Ok(()) => told
            .recv_timeout(Duration::from_secs(20))
            .unwrap_or_else(|_| "(no answer)".into()),
    }
}

/// Waits until the window's page is there. False when it takes too long.
fn loaded(window: &WebviewWindow) -> bool {
    for _ in 0..60 {
        std::thread::sleep(Duration::from_millis(500));
        if ask(window, "document.readyState").contains("complete") {
            return true;
        }
    }
    false
}

fn folder(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("window-check-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&folder);
    folder.join(name)
}

/// The names and domains of `cookies`, never a value.
fn names(cookies: &[Cookie<'static>]) -> String {
    let mut names: Vec<String> = cookies
        .iter()
        .map(|c| {
            format!(
                "{} ({}{}){}",
                c.name(),
                c.domain().unwrap_or("no domain"),
                c.path().unwrap_or(""),
                if c.value().is_empty() { " EMPTY" } else { "" }
            )
        })
        .collect();
    names.sort();
    if names.is_empty() {
        "none".into()
    } else {
        format!("{}: {}", names.len(), names.join(", "))
    }
}

// ----- (a) The cookies of YouTube Music, signed out -----

fn cookies(app: &AppHandle) {
    // Stash's own sign-in window, at YouTube Music instead of Google's sign-in (CHECK_START).
    let music: Url = sign_in::MUSIC.parse().unwrap();
    let shell = sign_in::shell(app.clone(), folder("youtube-sign-in"));
    let opened = shell(Box::new(|_| ()));
    say!("the sign-in window opened: {opened}");
    let window = app.get_webview_window(sign_in::LABEL).unwrap();
    say!("its page came: {}", loaded(&window));
    let mut told = String::new();
    for _ in 0..20 {
        std::thread::sleep(Duration::from_secs(2));
        let ways = format!(
            "all of the window's: {}\n          asked for the address (before the fix): {}\n          cookies_for (the fix): {}",
            names(&window.cookies().unwrap_or_default()),
            names(&window.cookies_for_url(music.clone()).unwrap_or_default()),
            names(&sign_in::cookies_for(&window, &music)),
        );
        if ways != told {
            say!("at {}\n          {ways}", ask(&window, "location.href"));
            told = ways;
        }
    }
    let _ = window.destroy();
    std::thread::sleep(Duration::from_secs(1));
}

// ----- (b) What the main window keeps, when another window clears its data -----

const PIN: &str = "localStorage.getItem('stash.pins')";

fn store(app: &AppHandle) {
    let main = main_window(app, "");
    ask(&main, "localStorage.setItem('stash.pins', 'kept')");
    say!(
        "the main window ({}) keeps: {}",
        ask(&main, "location.href"),
        ask(&main, PIN)
    );
    let after = |what: &str| {
        std::thread::sleep(Duration::from_secs(3));
        let now = ask(&main, PIN);
        let _ = main.reload();
        std::thread::sleep(Duration::from_secs(1));
        loaded(&main);
        let reloaded = ask(&main, PIN);
        say!("AFTER {what}, the main window has: {now}; loaded again: {reloaded}");
        ask(&main, "localStorage.setItem('stash.pins', 'kept')");
    };

    // Stash's own sign-in window, on an empty page, given a session made up here: it has to see it, wipe its data and
    // close by itself.
    let (tell, told) = mpsc::channel();
    let shell = sign_in::shell(app.clone(), folder("youtube-sign-in"));
    let opened = shell(Box::new(move |session| {
        let _ = tell.send(session);
    }));
    say!("the sign-in window opened: {opened}");
    let window = app.get_webview_window(sign_in::LABEL).unwrap();
    std::thread::sleep(Duration::from_secs(2));
    say!(
        "it shows {}, and it sees of the main window's data: {}",
        ask(&window, "location.href"),
        names(&window.cookies().unwrap_or_default())
    );
    for (name, value, domain) in [
        ("SAPISID", "of-google", ".google.com"),
        ("SAPISID", "of-a-look-alike", ".notyoutube.com"),
        ("SAPISID", "made-up", ".youtube.com"),
        ("LOGIN_INFO", "made-up", ".youtube.com"),
        ("PREF", "made-up", "music.youtube.com"),
        // Put in like this, a cookie loses the dot of its domain, and everywhere but on a Mac it is then youtube.com's
        // alone. (Set by YouTube itself, it keeps it: see the check of the cookies.)
        ("SAPISID", "made-up", "music.youtube.com"),
        ("LOGIN_INFO", "made-up", "music.youtube.com"),
    ]
    .into_iter()
    .take(if cfg!(target_os = "macos") { 5 } else { 7 })
    {
        let cookie = Cookie::build((name, value))
            .domain(domain)
            .path("/")
            .secure(true)
            .build();
        if let Err(e) = window.set_cookie(cookie) {
            say!("{name} for {domain} could not be put into the window: {e}");
        }
    }
    say!(
        "put into the window: {}",
        names(&window.cookies().unwrap_or_default())
    );
    match told.recv_timeout(Duration::from_secs(25)) {
        Ok(Some(session)) => {
            let mut parts: Vec<&str> = session.split("; ").collect();
            parts.sort();
            say!(
                "SIGNED IN: the core is handed \"{}\" (made up here)",
                parts.join("; ")
            );
        }
        Ok(None) => say!("the sign-in ended with nothing"),
        Err(_) => say!("NOT SIGNED IN: the window still waits after 25 seconds"),
    }
    std::thread::sleep(Duration::from_secs(1));
    let open = app.get_webview_window(sign_in::LABEL);
    say!("the sign-in window is still open: {}", open.is_some());
    if let Some(window) = open {
        let _ = window.destroy();
    }
    after("the sign-in");

    // The check window, as a cloud drive, an extension and the quick check of Stash's Tidal use it: a page that keeps
    // things between its steps, then goes to the address the window stops at.
    for (what, back) in [
        (
            "an app's own address, as a cloud drive's and an extension's",
            "stash-check://done?code=1#state=2",
        ),
        (
            "a page of the same site, as the quick check's",
            "https://example.com/register/done#turnstile=1",
        ),
    ] {
        say!("--- the check window, handed back at {what}");
        let (caught, was_caught) = mpsc::channel();
        let (closed, was_closed) = mpsc::channel();
        let shell = verify::shell(app.clone(), folder("mornye-verify"));
        let opened = shell(VerifyWindow {
            url: "https://example.com/".into(),
            title: "Window check".into(),
            catches: Arc::new(|to| {
                to.starts_with("stash-check://") || to.contains("/register/done#")
            }),
            caught: Arc::new(move |to| {
                let _ = caught.send(to);
            }),
            closed: Box::new(move || {
                let _ = closed.send(());
            }),
        });
        let Some(window) = app.get_webview_window(verify::LABEL).filter(|_| opened) else {
            say!("the check window did not open");
            continue;
        };
        say!("its page came: {}", loaded(&window));
        ask(
            &window,
            "document.cookie = 'step=one; path=/; secure; samesite=lax'; localStorage.setItem('step', 'one'); sessionStorage.setItem('step', 'one'); indexedDB.open('step', 1); 1",
        );
        let _ = window.navigate("https://example.com/?second".parse().unwrap());
        std::thread::sleep(Duration::from_secs(1));
        loaded(&window);
        say!(
            "its second page has of the first: {}",
            ask(
                &window,
                "`${location.search}: cookie ${document.cookie}, localStorage ${localStorage.getItem('step')}, sessionStorage ${sessionStorage.getItem('step')}, cookies on: ${navigator.cookieEnabled}`"
            )
        );
        ask(&window, &format!("location.href = '{back}'; 1"));
        say!(
            "handed back: {:?}",
            was_caught.recv_timeout(Duration::from_secs(10))
        );
        say!(
            "it closed: {}",
            was_closed.recv_timeout(Duration::from_secs(10)).is_ok()
        );
        after("the check");
    }
}

// ----- The pages the check window opens, signed out -----

fn pages(app: &AppHandle) {
    // Google's sign-in as Stash opens it: whether the page comes, and what it asks for. Nothing is typed into it.
    let shell = sign_in::shell(app.clone(), folder("youtube-sign-in"));
    shell(Box::new(|_| ()));
    if let Some(window) = app.get_webview_window(sign_in::LABEL) {
        loaded(&window);
        std::thread::sleep(Duration::from_secs(8));
        say!(
            "Google: {} | as {}",
            ask(
                &window,
                "`${document.title} | ${location.host}${location.pathname} | asks for: ${[...document.querySelectorAll('input')].filter((i) => i.type !== 'hidden').map((i) => i.type).join(',')} | says it may not be secure: ${/may not be secure/i.test(document.body.innerText)}`"
            ),
            ask(&window, "navigator.userAgent")
        );
        let _ = window.destroy();
        std::thread::sleep(Duration::from_secs(2));
    }
    for (what, url, js) in [
        (
            "Dropbox",
            "https://www.dropbox.com/login",
            "`${document.title} | ${location.host}${location.pathname} | cookies on: ${navigator.cookieEnabled} | fields: ${document.querySelectorAll('input').length}`",
        ),
        (
            "Microsoft",
            "https://login.live.com/",
            "`${document.title} | ${location.host}${location.pathname} | cookies on: ${navigator.cookieEnabled} | fields: ${document.querySelectorAll('input').length}`",
        ),
        (
            "Cloudflare's check (its public demo page)",
            "https://demo.turnstile.workers.dev/",
            "`${document.title} | passed: ${(document.querySelector('[name=cf-turnstile-response]')?.value ?? '').length > 0}`",
        ),
    ] {
        let shell = verify::shell(app.clone(), folder("mornye-verify"));
        let opened = shell(VerifyWindow {
            url: url.into(),
            title: "Window check".into(),
            catches: Arc::new(|_| false),
            caught: Arc::new(|_| ()),
            closed: Box::new(|| ()),
        });
        let Some(window) = app.get_webview_window(verify::LABEL).filter(|_| opened) else {
            say!("{what}: the window did not open");
            continue;
        };
        loaded(&window);
        std::thread::sleep(Duration::from_secs(12));
        say!(
            "{what}: {} | the window's cookies: {}",
            ask(&window, js),
            window.cookies().map(|c| c.len()).unwrap_or_default()
        );
        let _ = window.destroy();
        std::thread::sleep(Duration::from_secs(2));
    }
}

// ----- (c) A hidden window's timers -----

const HIDDEN: Duration = Duration::from_secs(9 * 60 + 30);

fn timer(app: &AppHandle, more: &str) {
    let (port, asked) = server();
    let polls = more == "polls" || more == "mini";
    let script =
        format!("window.__PORT__ = {port}; window.__TIMER__ = true; window.__POLLS__ = {polls};");
    let main = main_window(app, &script);
    app.manage(windows::PageScript(script));
    std::thread::sleep(Duration::from_secs(10));
    say!("in sight for 10 s: {}", ask(&main, "report(0, Date.now())"));
    let from = ask(&main, "Date.now()");
    let hidden = Instant::now();
    if more == "minimized" {
        let _ = main.minimize();
    } else if more == "mini" {
        // Stash's own way to the mini player: it opens, and the full window goes.
        windows::show(app, stashd::serve::View::Mini);
        std::thread::sleep(Duration::from_secs(2));
        say!(
            "the mini player is there: {}; the full window is in sight: {:?}",
            app.get_webview_window(windows::MINI).is_some(),
            main.is_visible()
        );
    } else {
        let _ = main.hide();
    }
    say!(
        "{} now, for {} s",
        if more == "minimized" {
            "minimized"
        } else {
            "hidden"
        },
        HIDDEN.as_secs()
    );
    // The page is not spoken to while it is out of sight: that could wake it. This program's own clock, meanwhile: a
    // system that puts the whole program to sleep shows here.
    let mut longest = Duration::ZERO;
    let mut last = Instant::now();
    while hidden.elapsed() < HIDDEN {
        std::thread::sleep(Duration::from_millis(500));
        longest = longest.max(last.elapsed());
        last = Instant::now();
    }
    say!("this program's own half seconds took {longest:?} at most");
    if polls {
        let times = asked.lock().unwrap();
        let polled: Vec<&Instant> = times
            .iter()
            .filter(|(path, _)| path.starts_with("/poll"))
            .map(|(_, at)| at)
            .filter(|at| **at > hidden)
            .collect();
        let gap = polled
            .windows(2)
            .map(|w| w[1].duration_since(*w[0]))
            .max()
            .unwrap_or_default();
        let last = polled.last().map(|at| at.elapsed()).unwrap_or(HIDDEN);
        say!(
            "the core was asked {} times by the hidden page; longest pause {gap:?}, last one {last:?} ago",
            polled.len()
        );
    }
    if let Some(mini) = app.get_webview_window(windows::MINI) {
        say!(
            "the mini player's own page ({}): {}",
            ask(&mini, "location.search + ' ' + document.visibilityState"),
            ask(
                &mini,
                &format!("report({from} + 5000, {from} + {})", HIDDEN.as_millis())
            )
        );
        let _ = mini.close();
    }
    let _ = main.unminimize();
    let _ = main.show();
    std::thread::sleep(Duration::from_secs(1));
    say!(
        "the page was {}; out of sight: {}",
        ask(&main, "JSON.stringify(seen)"),
        ask(
            &main,
            &format!("report({from}, {from} + {})", HIDDEN.as_millis())
        )
    );
}

// ----- (d) What a picture's request says of its page -----

fn pictures(app: &AppHandle) {
    let (port, _) = server();
    // The real core, as main.rs starts it, with the key it gives the window.
    let dir = folder("core");
    std::fs::create_dir_all(&dir).unwrap();
    let (core, key) = core(&dir);
    let main = main_window(
        app,
        &format!(
            "window.__PORT__ = {port}; window.__STASH_CORE__ = '{core}'; window.__STASH_KEY__ = '{key}';"
        ),
    );
    say!(
        "the page is at {}",
        ask(&main, "location.origin + ' | ' + location.href")
    );
    ask(
        &main,
        "pictures(`http://127.0.0.1:${window.__PORT__}/picture/`, ''); 1",
    );
    std::thread::sleep(Duration::from_secs(4));
    say!(
        "from the plain server: {}",
        ask(&main, "JSON.stringify(shown)")
    );
    // The core itself, asked for a picture on the web as an artist's page asks it (`artUrl`).
    let picture =
        "https://www.google.com/images/branding/googlelogo/2x/googlelogo_color_272x92dp.png";
    ask(
        &main,
        &format!(
            "shown = {{}}; pictures(`${{window.__STASH_CORE__}}/api/art/remote?u=${{encodeURIComponent('{picture}')}}&k=${{window.__STASH_KEY__}}`, null); 1"
        ),
    );
    std::thread::sleep(Duration::from_secs(8));
    say!("from Stash's core: {}", ask(&main, "JSON.stringify(shown)"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The core on a library of its own, answering on its own thread: its address and its key.
fn core(dir: &Path) -> (String, String) {
    let core = Core::bind(Options {
        db: dir.join("library.db"),
        ui: None,
        port: 0,
        bench_out: None,
        audio: None,
        mpv: None,
        play_counts_between_seconds: None,
    })
    .expect("the core starts")
    .with_key("check".into());
    let base = format!("http://127.0.0.1:{}", core.port());
    std::thread::spawn(move || core.run());
    (base, "check".into())
}

type Asked = Arc<Mutex<Vec<(String, Instant)>>>;

/// A small server of this program's own: a picture under `/picture/<name>`, saying what its request told of its page.
fn server() -> (u16, Asked) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let asked: Asked = Arc::default();
    let noted = Arc::clone(&asked);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let noted = Arc::clone(&noted);
            std::thread::spawn(move || answer(stream, &noted));
        }
    });
    (port, asked)
}

fn answer(mut stream: TcpStream, asked: &Asked) {
    // One pixel.
    const PIXEL: &[u8] = &[
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f,
        0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8,
        0xdf, 0xe0, 0xf0, 0x1f, 0x00, 0x07, 0x00, 0x02, 0xbf, 0x2b, 0xd7, 0xc7, 0xe2, 0x00, 0x00,
        0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut first = String::new();
    if reader.read_line(&mut first).unwrap_or(0) == 0 {
        return;
    }
    let path = first.split_whitespace().nth(1).unwrap_or("/").to_string();
    let mut told = Vec::new();
    let mut origin = String::from("*");
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
            break;
        }
        let (name, value) = line.trim().split_once(':').unwrap_or((line.trim(), ""));
        let name = name.to_ascii_lowercase();
        if name == "origin" {
            origin = value.trim().to_string();
        }
        if name == "origin" || name == "referer" || name.starts_with("sec-fetch-") {
            told.push(format!("{name}: {}", value.trim()));
        }
    }
    asked.lock().unwrap().push((path.clone(), Instant::now()));
    if path.starts_with("/picture/") {
        told.sort();
        say!(
            "{path:24} came with {}",
            if told.is_empty() {
                "NOTHING of where it is from".into()
            } else {
                told.join(" | ")
            }
        );
    }
    let _ = write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: {origin}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        PIXEL.len()
    );
    let _ = stream.write_all(PIXEL);
    let _ = stream.flush();
    let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
    let _ = stream.read(&mut [0u8; 64]);
}

// ----- Songs to the bin, through the core as the window asks it -----

fn bin() {
    let home = PathBuf::from(std::env::var_os("HOME").expect("a home folder"));
    let named = format!("window-check-{}", std::process::id());
    let music = home.join("Music").join(&named);
    std::fs::create_dir_all(&music).unwrap();
    let song = music.join(format!("{named}.wav"));
    std::fs::write(&song, silence()).unwrap();
    let dir = folder("core");
    std::fs::create_dir_all(&dir).unwrap();
    let (core, _) = core(&dir);
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(150)))
        .build()
        .into();
    let get = |path: &str| -> Value {
        agent
            .get(format!("{core}{path}"))
            .call()
            .and_then(|mut r| r.body_mut().read_json())
            .unwrap_or(Value::Null)
    };
    let post = |path: &str, body: Value| -> Result<Value, String> {
        agent
            .post(format!("{core}{path}"))
            .send_json(body)
            .and_then(|mut r| r.body_mut().read_json())
            .map_err(|e| e.to_string())
    };
    let scanned = post("/api/scan", json!({ "folder": music }));
    if let Err(e) = scanned {
        say!("the folder was not scanned: {e}");
    }
    let mut id = None;
    for _ in 0..40 {
        std::thread::sleep(Duration::from_millis(500));
        id = get("/api/tracks?offset=0&limit=5")["rows"][0]["id"].as_i64();
        if id.is_some() {
            break;
        }
    }
    let Some(id) = id else {
        say!("the song did not come into the library");
        return;
    };
    say!("the song is in the library; deleted with its file:");
    let began = Instant::now();
    let answer = post("/api/library/remove", json!({ "ids": [id], "files": true }));
    match answer {
        Ok(answer) => say!(
            "after {:?}: removed {}, moved to the bin {}",
            began.elapsed(),
            answer["removed"],
            answer["binned"]
        ),
        Err(e) => say!("NO ANSWER after {:?}: {e}", began.elapsed()),
    }
    say!("its file is still in the music folder: {}", song.exists());
    let trash = if cfg!(target_os = "macos") {
        ".Trash"
    } else {
        ".local/share/Trash/files"
    };
    match std::fs::read_dir(home.join(trash)) {
        Ok(there) => say!(
            "it is in the Trash: {}",
            there
                .flatten()
                .any(|f| f.file_name().to_string_lossy().starts_with(&named))
        ),
        Err(e) => say!("the Trash may not be looked into: {e}"),
    }
}

/// Two seconds of silence, 16-bit stereo at 44.1 kHz.
fn silence() -> Vec<u8> {
    let data: u32 = 44_100 * 4 * 2;
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&44_100u32.to_le_bytes());
    bytes.extend_from_slice(&(44_100u32 * 4).to_le_bytes());
    bytes.extend_from_slice(&4u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data.to_le_bytes());
    bytes.resize(44 + data as usize, 0);
    bytes
}

// ----- FFmpeg, as the core finds it in an app opened from the Dock -----

fn ffmpeg() {
    let path = std::env::var_os("PATH").unwrap_or_default();
    say!("the PATH this app was given: {}", path.to_string_lossy());
    let on_path = std::env::split_paths(&path)
        .map(|dir| dir.join("ffmpeg"))
        .find(|file| file.is_file());
    say!("on the PATH (all that was looked in before the fix): {on_path:?}");
    let dir = folder("core");
    std::fs::create_dir_all(&dir).unwrap();
    let (core, _) = core(&dir);
    let told: Value = ureq::get(format!("{core}/api/mornye"))
        .call()
        .and_then(|mut r| r.body_mut().read_json())
        .unwrap_or(Value::Null);
    say!("the core says (the fix): {}", told["ffmpeg"]);
}
