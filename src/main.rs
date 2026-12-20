//! jot: a small, fast terminal for Linux, on X11 and Wayland, with
//! splits and workspaces and screen's keys.

// In a browser, what jot is built on is these (web/): std is the session's
// machine's files and processes, the rest the page.
#[cfg(target_arch = "wasm32")]
extern crate jot_web_arboard as arboard;
#[cfg(target_arch = "wasm32")]
extern crate jot_web_libc as libc;
#[cfg(target_arch = "wasm32")]
extern crate jot_web_softbuffer as softbuffer;
#[cfg(target_arch = "wasm32")]
extern crate jot_web_std as std;
#[cfg(target_arch = "wasm32")]
extern crate jot_web_winit as winit;

mod app;
mod canvas;
mod field;
mod far;
mod fsprobe;
mod emoji;
mod font;
#[cfg_attr(target_arch = "wasm32", path = "web_gpu.rs")]
mod gpu;
mod keep;
mod keys;
mod debuglog;
mod layout;
#[cfg(not(target_arch = "wasm32"))]
mod mobile;
mod login;
mod boot;
mod mux;
mod persist;
mod palette;
mod pty;
#[cfg(not(target_arch = "wasm32"))]
mod reach;
mod remote;
mod resume;
mod solar_set;
mod theme;
mod themes;
mod vt;
#[cfg(not(target_arch = "wasm32"))]
mod webhost;
mod webstate;
#[cfg(test)]
mod bench_tests;

use winit::event_loop::EventLoop;

static DEBUG: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether --debug was given, JOT_DEBUG=1, or the switch is on (`jot debug
/// on`, or Settings): each key printed as it is sent, and what jot does
/// kept in debug.log (see debuglog).
pub fn debug() -> bool {
    static FROM_ENV: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *FROM_ENV.get_or_init(|| std::env::var_os("JOT_DEBUG").is_some_and(|v| !v.is_empty() && v != "0")) || DEBUG.load(std::sync::atomic::Ordering::Relaxed) || debuglog::switched_on()
}

static RESTORED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static RESTORING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static SHOW: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static AGAIN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Opened again by `jot restart` (--again, its name in the session):
/// the same window as before, taking back its own workspaces, terminals
/// and place.
pub fn again() -> Option<u64> {
    Some(AGAIN.load(std::sync::atomic::Ordering::Relaxed)).filter(|w| *w != 0)
}

/// Opened to show a terminal another window shows (--show, its name in the
/// session): taken up, with no shell of its own.
pub fn show_pane() -> Option<u64> {
    Some(SHOW.load(std::sync::atomic::Ordering::Relaxed)).filter(|p| *p != 0)
}

/// Opened with a window of the last session to bring back (--restore):
/// brought back at once, not offered.
pub fn restoring() -> bool {
    RESTORING.load(std::sync::atomic::Ordering::Relaxed)
}

/// Opened by another window, for the workspaces of a window that quit:
/// it opens no more of them.
pub fn restored() -> bool {
    RESTORED.load(std::sync::atomic::Ordering::Relaxed)
}

/// Opened by the desktop at login (login.rs): the last session brought back
/// at once.
pub fn at_login() -> bool {
    LOGIN.load(std::sync::atomic::Ordering::Relaxed)
}

static LOGIN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static QUAKE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static QUAKE_HIDDEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The quake window started again by jot restart while it was hidden
/// (--quake-hidden): it stays so until the key shows it.
pub fn quake_hidden() -> bool {
    QUAKE_HIDDEN.load(std::sync::atomic::Ordering::Relaxed)
}

/// Whether this is the quake window (`jot --quake` started it).
pub fn quake_mode() -> bool {
    QUAKE.load(std::sync::atomic::Ordering::Relaxed)
}

const HELP: &str = "\
jot: a terminal with splits and workspaces

  jot            start, offering to restore the last session
  jot restore    the last session (kept as the session started afresh, as after
                 a reboot) in a window of its own, if its card was missed
  jot --fresh    start from the workspaces in the config
  jot -d         open the window apart from this shell (--bg): the shell back at
                 once, the window not closed with it
  jot --debug    print each key as it is sent to the program
  jot debug on | off | toggle | status
                 every jot here writes what it does to
                 ~/.local/state/jot/debug.log, from now, no restart
  jot list [--json] | open DIR | split [--down] [-- CMD] | run CMD
        | send PANE TEXT [--submit] | focus PANE | notify TEXT
                   control the running jot
  jot run --label NAME [--down] -- CMD
                   a shell beside, named NAME, CMD typed at it (again:
                   typed into it); the pane you are in stays yours
  jot wait NAME    until NAME's command ends; exits with its status
  jot capture NAME [--lines N]
                   what NAME shows, scrollback and screen, as text
  jot --quake    show or hide the quake (drop-down) terminal; bind a key to it
  jot setup      add jot and its icon to the desktop's programs
  jot ssh HOST    a window on HOST's session (jot installed there)
  jot google [out]   link this machine to your Google account (or unlink it): a
                   phone signed in as you then reaches it from anywhere
  jot reach [on | off]   whether devices elsewhere may reach this machine, and how
  jot devices [remove NAME]   the devices let in from elsewhere; one put out
  jot status      which jot runs, and how many terminals and windows (-v: all of it)
  jot start [--in DIR] [--name WORKSPACE] CMD
                   CMD in a terminal of jot's, with no window needed: over ssh,
                   it runs on once you are gone (jot start agy)
  jot sessions    the agents running (claude, agy), and the workspaces always open
  jot resume-as CMD  run in a pane (by a program's hook): what it is resumed with after a restart
  jot restart     after an update: the session, every window and the quake window started again as this jot,
                   each as it was, every pane kept running (Ctrl K, Restart jot)
  jot kill        end the session and every pane in it
  jot serve SOCK  a session (started by jot itself)
  jot --version

Keys:
  Alt v / Alt s        split right / split down
  Alt h j k l          move to the pane left, down, up or right
  Ctrl t               new pane to the right
  Ctrl w, Alt x        close pane
  Ctrl Shift t         reopen closed pane
  Alt Shift f          focus pane / show all
  Alt Shift m          multi: type into every pane
  Alt ;                pane command line: run, queue behind what runs, or (beside a REPL) run beside it
                       (Ctrl Enter there: stop what runs, run this now)
  Ctrl r               restart the running command (Ctrl Shift r: kill it first)
  Alt Shift o          move pane to a new window, and back
  Alt Shift r          move pane into the roamer, and back
  Alt arrows, Alt =    resize pane, equalize pane sizes
  Alt 1-9              go to workspace
  Alt PgUp / PgDn      the workspace before / after
  Alt , / Alt .        the terminal before / after in this pane (those no pane shows)
  Alt '                show another terminal in this pane
  Ctrl n, Alt Shift n  new workspace, in this pane's folder
  Alt `                the roamer: up, in it, away
  Alt Shift `          the roamer on to its next side
  Alt p                scroll mode (also /scroll, /grep)
  Ctrl f               find in pane (Enter: previous match, Shift Enter: next)
  Ctrl k               go to workspace, pane or folder
  Ctrl p               command palette
  Ctrl ,               settings
  Ctrl Shift c / v     copy / paste (selecting copies; middle click pastes)
  Shift PageUp/Down    scroll up / down a page
  Ctrl = - 0           zoom in, out, reset

Closing the window leaves its panes running; starting jot again takes them up,
screens and scrollback as they were. Ctrl P, Quit and end all panes, ends them.

Settings and workspaces: ~/.config/jot/config.toml";

pub fn version() -> String {
    let sha = option_env!("VERGEN_GIT_SHA").filter(|s| !s.is_empty() && !s.starts_with("VERGEN"));
    match sha {
        Some(sha) => format!("jot {} ({sha})", env!("CARGO_PKG_VERSION")),
        None => format!("jot {}", env!("CARGO_PKG_VERSION")),
    }
}

fn main() {
    // The `jot` command: a request to the jot running.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| remote::COMMANDS.contains(&a.as_str())) {
        std::process::exit(remote::client(&args));
    }
    if args.first().is_some_and(|a| a == "debug") {
        std::process::exit(debuglog::command(&args));
    }
    if args.first().is_some_and(|a| a == "setup") {
        return setup();
    }
    // `jot mobile [HOST]`: the mobile client in a phone-sized window, to
    // try it (on Android it is the app itself).
    #[cfg(not(target_arch = "wasm32"))]
    if args.first().is_some_and(|a| a == "mobile") {
        vt::set_up();
        let event_loop = EventLoop::<()>::with_user_event().build().expect("no display to open a window on");
        return mobile::run(event_loop, args.get(1).cloned());
    }
    // `jot --quake`: the quake window, shown or hidden (started if none is).
    if args.first().is_some_and(|a| a == "--quake") {
        std::process::exit(remote::quake());
    }
    // `jot serve PATH`: a session, started by a window.
    if args.first().is_some_and(|a| a == "serve") {
        let Some(path) = args.get(1) else { return eprintln!("jot serve: which socket?") };
        let handover = args.iter().position(|a| a == "--handover").and_then(|i| args.get(i + 1)).map(std::path::Path::new);
        let has = |flag: &str| args.iter().any(|a| a == flag);
        return mux::server::run(std::path::Path::new(path), handover, has("--boot"), has("--stay"));
    }
    // `jot web-host PORT`: jot in a browser, given by this machine's
    // session (started by jot serve).
    #[cfg(not(target_arch = "wasm32"))]
    if args.first().is_some_and(|a| a == "web-host") {
        std::process::exit(webhost::run(args.get(1).and_then(|p| p.parse().ok()).unwrap_or(0)));
    }
    // The session: what it holds, or ended.
    if args.first().is_some_and(|a| a == "status" || a == "kill" || a == "restart") {
        std::process::exit(mux::command(&args));
    }
    // `jot restore`: the last session, as kept when this one started afresh,
    // opened in a window of its own.
    if args.first().is_some_and(|a| a == "restore") {
        std::process::exit(restore_last());
    }
    // `jot start COMMAND`: run in the session, not in this shell.
    if args.first().is_some_and(|a| a == "start") {
        std::process::exit(mux::start_command(&args));
    }
    // `jot sessions`: the agents running, and the workspaces always open.
    if args.first().is_some_and(|a| a == "sessions") {
        std::process::exit(keep::command());
    }
    // `jot resume-as COMMAND`: what this pane's program is resumed with
    // after a restart (see resume.rs); `--clear`, no longer.
    if args.first().is_some_and(|a| a == "resume-as") {
        let command = args[1..].join(" ");
        let told = if command.is_empty() || command == "--clear" { None } else { Some(command.as_str()) };
        if let Err(e) = resume::tell(told) {
            eprintln!("jot resume-as: {e}");
            std::process::exit(1);
        }
        return;
    }
    // `jot bridge`: run by ssh, from a window on another machine.
    if args.first().is_some_and(|a| a == "bridge") {
        std::process::exit(mux::bridge());
    }
    // Reaching this machine from elsewhere (reach/): its door (started by
    // the session), its Google account, whether it is open, who came in.
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(code) = reach::cli::run(&args) {
        std::process::exit(code);
    }
    // `jot ssh HOST`: a window on HOST's session.
    let host = match args.first().map(String::as_str) {
        Some("ssh") => match args.get(1) {
            Some(h) => Some(h.clone()),
            None => {
                eprintln!("jot ssh: which machine?");
                std::process::exit(2);
            }
        },
        _ => None,
    };
    let mut fresh = false;
    let mut bg = false;
    // `--restore FILE`: a window of the last session, opened by the window
    // that restored it, its workspaces in FILE (taken away once read).
    let mut restore_from: Option<std::path::PathBuf> = None;
    let mut args = std::env::args().skip(if host.is_some() { 3 } else { 1 });
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--fresh" => fresh = true,
            "-d" | "--bg" => bg = true,
            "--quake-window" => QUAKE.store(true, std::sync::atomic::Ordering::Relaxed),
            "--quake-hidden" => QUAKE_HIDDEN.store(true, std::sync::atomic::Ordering::Relaxed),
            "--login" => LOGIN.store(true, std::sync::atomic::Ordering::Relaxed),
            "--debug" => DEBUG.store(true, std::sync::atomic::Ordering::Relaxed),
            "--restored" => RESTORED.store(true, std::sync::atomic::Ordering::Relaxed),
            "--again" => {
                RESTORED.store(true, std::sync::atomic::Ordering::Relaxed);
                let w = args.next().and_then(|w| u64::from_str_radix(&w, 16).ok()).unwrap_or(0);
                AGAIN.store(w, std::sync::atomic::Ordering::Relaxed);
            }
            "--show" => {
                RESTORED.store(true, std::sync::atomic::Ordering::Relaxed);
                let pane = args.next().and_then(|p| p.parse().ok()).unwrap_or(0);
                SHOW.store(pane, std::sync::atomic::Ordering::Relaxed);
            }
            "--restore" => {
                RESTORED.store(true, std::sync::atomic::Ordering::Relaxed);
                restore_from = args.next().map(std::path::PathBuf::from);
            }
            "-V" | "--version" => return println!("{}", version()),
            // When the commit this jot is of was made (seconds since the
            // epoch), asked of a newer jot by the one running (update.rs).
            "--made-at" => return println!("{}", option_env!("JOT_COMMIT_TIME").unwrap_or("")),
            "-h" | "--help" => return println!("{HELP}"),
            other => {
                eprintln!("jot: unknown option {other}\n\n{HELP}");
                std::process::exit(2);
            }
        }
    }
    // --bg: the window opened apart from the shell it was typed in (as
    // `jot &` would, without the job), the shell given back at once.
    if bg && std::env::var_os("JOT_DETACHED").is_none() {
        detach();
    }
    if !quake_mode() {
        login::mend();
    }
    // The quake window too: some use only it.
    boot::mend();
    let config = persist::load_config();
    // The quake window has its own panes; the last session saved is the main
    // window's.
    // A window opened by another has the workspaces it is given, if any:
    // the last session is not offered again.
    let session = match &restore_from {
        Some(path) => {
            let text = std::fs::read_to_string(path).unwrap_or_default();
            let _ = std::fs::remove_file(path);
            toml::from_str::<persist::Session>(&text).ok()
        }
        None if fresh || quake_mode() || restored() => None,
        // With the workspaces always open among it (keep.rs).
        None => keep::with_kept(persist::load_session(), &config),
    };
    RESTORING.store(restore_from.is_some(), std::sync::atomic::Ordering::Relaxed);
    vt::set_up();
    app::catch_end_signals();
    let event_loop = EventLoop::<()>::with_user_event().build().expect("no display to open a window on");
    let mut app = app::App::new(event_loop.create_proxy(), config, if host.is_some() { None } else { session }, host);
    event_loop.run_app(&mut app).expect("event loop");
    // The window closed, what it keeps saved: the process ends now, nothing
    // torn down first. Freeing the GPU, the window and every pane's terminal
    // took a beat or two, for nothing: the panes run on in the session,
    // which takes the closed connection as the window gone.
    crate::debuglog::log("quit: event loop done");
    std::process::exit(0);
}

/// jot on Android (android/README.md): Android's NativeActivity loads
/// libjot.so and calls this. The mobile client (src/mobile), a thin client
/// of its own on the session of the machine named in JOT_HOST (woodwind).
#[cfg(target_os = "android")]
#[no_mangle]
fn android_main(android: winit::platform::android::activity::AndroidApp) {
    use winit::platform::android::EventLoopBuilderExtAndroid;
    // iroh and the crates under it tell every packet at info: warnings
    // only from them.
    let filter = android_logger::FilterBuilder::new().parse("info,iroh=warn,iroh_relay=warn,iroh_dns=warn,noq=warn,noq_proto=warn,swarm_discovery=error,portmapper=warn,netwatch=warn,pkarr=warn,mainline=warn,hickory_proto=warn,hickory_resolver=warn").build();
    android_logger::init_once(android_logger::Config::default().with_max_level(log::LevelFilter::Info).with_tag("jot").with_filter(filter));
    std::panic::set_hook(Box::new(|p| log::error!("panic: {p}")));
    // jot keeps its files where the app may write: its own folder.
    let data = android.internal_data_path().unwrap_or_else(|| std::path::PathBuf::from("/data/local/tmp"));
    for (var, sub) in [("HOME", ""), ("XDG_CONFIG_HOME", "config"), ("XDG_STATE_HOME", "state"), ("XDG_CACHE_HOME", "cache"), ("XDG_DATA_HOME", "share"), ("XDG_RUNTIME_DIR", "run")] {
        let dir = data.join(sub);
        let _ = std::fs::create_dir_all(&dir);
        // SAFETY: before any thread of jot's starts.
        unsafe { std::env::set_var(var, &dir) };
    }
    let host = std::env::var("JOT_HOST").unwrap_or_else(|_| "woodwind".into());
    log::info!("jot {} on Android, a window on {host}'s session", version());
    vt::set_up();
    // Kept for what the client asks of Android through Java (the clipboard,
    // opening links).
    let _ = mobile::platform::ANDROID.set(android.clone());
    let event_loop = EventLoop::<()>::with_user_event().with_android_app(android).build().expect("event loop");
    mobile::run(event_loop, Some(host));
}

/// `jot setup`: jot in the desktop's list of programs, with its icon,
/// for the user who runs it.
fn setup() {
    let data = std::env::var_os("XDG_DATA_HOME").map(std::path::PathBuf::from).unwrap_or_else(|| pty::home().join(".local/share"));
    let exe = std::env::current_exe().map(|e| e.display().to_string()).unwrap_or_else(|_| "jot".into());
    let desktop = include_str!("../assets/jot.desktop").replace("Exec=jot", &format!("Exec={exe}"));
    let files: [(std::path::PathBuf, &[u8]); 3] = [
        (data.join("applications/jot.desktop"), desktop.as_bytes()),
        (data.join("icons/hicolor/scalable/apps/jot.svg"), include_bytes!("../assets/jot.svg")),
        (data.join("icons/hicolor/256x256/apps/jot.png"), include_bytes!("../assets/jot.png")),
    ];
    for (path, bytes) in files {
        let written = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| std::fs::write(&path, bytes));
        match written {
            Ok(()) => println!("wrote {}", path.display()),
            Err(e) => {
                eprintln!("jot: could not write {}: {e}", path.display());
                std::process::exit(1);
            }
        }
    }
    // The desktop's caches, told, where it has the tools.
    let quiet = || std::process::Stdio::null();
    let _ = std::process::Command::new("gtk-update-icon-cache").arg("-q").arg(data.join("icons/hicolor")).stdout(quiet()).stderr(quiet()).status();
    let _ = std::process::Command::new("update-desktop-database").arg("-q").arg(data.join("applications")).stdout(quiet()).stderr(quiet()).status();
    app::quake::wayland::install_extension(&data);
}

/// This jot started again apart from the shell it was typed in (its own
/// session, no terminal), with the same arguments; this one then ends,
/// giving the shell back. Its errors go to state/jot/window.log.
fn detach() -> ! {
    use std::os::unix::process::CommandExt;
    let exe = std::env::current_exe().unwrap_or_else(|_| "jot".into());
    let log = std::fs::create_dir_all(persist::state_dir()).ok().and_then(|_| std::fs::File::create(persist::state_dir().join("window.log")).ok());
    let err = log.map_or_else(std::process::Stdio::null, std::process::Stdio::from);
    let started = unsafe {
        std::process::Command::new(&exe)
            .args(std::env::args_os().skip(1))
            .env("JOT_DETACHED", "1")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(err)
            .pre_exec(|| {
                libc::setsid();
                Ok(())
            })
            .spawn()
    };
    match started {
        Ok(_) => std::process::exit(0),
        Err(e) => {
            eprintln!("jot: could not open the window apart from this shell ({e})");
            std::process::exit(1);
        }
    }
}

/// `jot restore`: the last session (persist::last_session_path, kept as
/// this session started afresh, so that what has been saved since does
/// not lose it) opened in a window of its own, as Restore on the card
/// would: its workspaces, each pane's program resumed. The window this
/// runs in, and the session's other windows, are left as they are.
fn restore_last() -> i32 {
    let kept = persist::last_session_path();
    let session = std::fs::read_to_string(&kept).ok().and_then(|t| toml::from_str::<persist::Session>(&t).ok()).filter(|s| !s.workspaces.is_empty());
    let Some(session) = session else {
        eprintln!("jot restore: no last session kept (one is kept each time the session starts afresh, as after a reboot)");
        return 1;
    };
    // A copy for the window to take (it takes its file away once read).
    let copy = persist::state_dir().join(format!("restore-{}.toml", std::process::id()));
    if let Err(e) = std::fs::copy(&kept, &copy) {
        eprintln!("jot restore: {e}");
        return 1;
    }
    use std::os::unix::process::CommandExt;
    let exe = std::env::current_exe().unwrap_or_else(|_| "jot".into());
    let started = unsafe {
        std::process::Command::new(exe)
            .arg("--restore")
            .arg(&copy)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .pre_exec(|| {
                libc::setsid();
                Ok(())
            })
            .spawn()
    };
    match started {
        Ok(_) => {
            let n = session.workspaces.len();
            println!("jot restore: the last session, {n} workspace{}, opening in a window of its own", if n == 1 { "" } else { "s" });
            0
        }
        Err(e) => {
            eprintln!("jot restore: could not open the window: {e}");
            1
        }
    }
}
