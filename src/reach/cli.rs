//! `jot gate`, `jot google`, `jot reach`, `jot devices`.

use super::{google, State};

/// The command `args` names, run: its exit code (None: not one of these).
pub fn run(args: &[String]) -> Option<i32> {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    Some(match a.as_slice() {
        ["gate"] => super::gate::run(),
        ["google"] => link(),
        ["google", "out" | "off" | "unlink"] => {
            State::update(|s| s.google = None);
            println!("This machine is no longer linked to Google. Devices let in before still come in (jot devices).");
            0
        }
        ["reach"] => {
            status();
            0
        }
        ["reach", on @ ("on" | "off")] => {
            State::update(|s| s.off = *on == "off");
            println!("{}", if *on == "off" { "Devices elsewhere can no longer reach this machine." } else { "Devices elsewhere can reach this machine again." });
            0
        }
        // As the phone does it: HOST looked for (this network, then the
        // Google account's record), reached, its session's terminals told.
        ["reach", "try", host] => try_reach(host),
        ["reach", "sign-in"] => {
            let (tx, rx) = std::sync::mpsc::channel();
            super::dial::sign_in(|u| { println!("{u}"); true }, None, move || { let _ = tx.send(()); });
            while rx.recv_timeout(std::time::Duration::from_secs(400)).is_ok() {
                let s = super::dial::says();
                println!("{s}");
                if !s.contains('…') {
                    break;
                }
            }
            0
        }
        ["devices"] => {
            devices();
            0
        }
        ["devices", "remove", who] => {
            let gone = State::update(|s| {
                let n = s.devices.len();
                s.devices.retain(|d| d.name != *who && !d.id.starts_with(who));
                n - s.devices.len()
            });
            if gone == 0 {
                eprintln!("jot devices: no device {who}");
                1
            } else {
                println!("Removed: it signs in with Google again to come back.");
                0
            }
        }
        [c @ ("gate" | "google" | "reach" | "devices"), ..] => {
            eprintln!("jot {c}: see jot --help");
            2
        }
        _ => return None,
    })
}

/// `jot google`: this machine linked to the account signed in with.
fn link() -> i32 {
    println!("Sign in with Google in the browser (only your name and email are asked for)…");
    let opened = |url: &str| {
        // Printed too: over ssh, or for another browser.
        println!("{url}");
        std::env::var_os("JOT_NO_BROWSER").is_none() && browser(url)
    };
    match link_machine(opened) {
        Ok(said) => {
            println!("{said}");
            0
        }
        Err(e) => {
            eprintln!("jot google: {e}");
            1
        }
    }
}

/// The desktop's browser opened at `url`.
pub fn browser(url: &str) -> bool {
    std::process::Command::new("xdg-open").arg(url).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().is_ok_and(|s| s.success())
}

/// This machine linked to the account signed in with (`open` shows
/// Google's page), and listed for its phones: what came of it, in words.
pub fn link_machine(open: impl Fn(&str) -> bool) -> Result<String, String> {
    let id = State::id();
    let s = google::sign_in(&id, true, None, |c| (format!("{} is linked to {}.", crate::mux::hostname(), c.email), "A phone signed in as you now finds it, and reaches it from anywhere.".into()), open).map_err(|e| e.to_string())?;
    if s.refresh.is_none() {
        return Err("Google gave no way to renew the sign-in; try again".into());
    }
    let g = s.google();
    let (sub, email) = (g.sub.clone(), g.email.clone());
    State::update(|st| st.google = Some(g));
    let name = crate::mux::hostname().to_string();
    super::note(format!("linked to {email}"));
    Ok(match super::rt().block_on(super::dir::publish(&sub, &name, &id)) {
        Ok(n) => format!("Linked to {email}. A phone signed in as {email} now finds {name} ({n} machine{} listed).", if n == 1 { "" } else { "s" }),
        Err(e) => format!("Linked to {email}; not listed yet ({e}): the session's gate tries again every minute."),
    })
}

/// What linking from Settings is doing: waiting for Google, or why it
/// did not (None: nothing going on).
static LINKING: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

pub fn linking() -> Option<String> {
    LINKING.lock().unwrap().clone()
}

/// `jot google` from the window's Settings: on a thread, the browser
/// opened; `done` when it ends.
pub fn link_in_background(done: impl FnOnce() + Send + 'static) {
    *LINKING.lock().unwrap() = Some("Waiting for Google in the browser…".into());
    std::thread::spawn(move || {
        let r = link_machine(browser);
        *LINKING.lock().unwrap() = r.err();
        done();
    });
}

fn try_reach(host: &str) -> i32 {
    if std::env::var_os("JOT_REACH_AWAY").is_none() {
        super::dial::watch_home(|| {});
    }
    super::dial::look_up(|| {});
    let t = std::time::Instant::now();
    while !super::dial::knows(host) && t.elapsed().as_secs() < 15 {
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    let how = super::dial::machines().into_iter().find(|m| m.0 == host);
    println!("found: {how:?} after {:?}", t.elapsed());
    if how.is_none() {
        eprintln!("jot reach try: {host} not found");
        return 1;
    }
    // The session's hello alone, timed, first.
    match super::dial::dial(host) {
        Ok(mut s) => {
            let _ = s.set_read_timeout(Some(std::time::Duration::from_secs(60)));
            println!("hello: {:?}", crate::mux::probe_hello(&mut s));
        }
        Err(e) => println!("dial: {e}"),
    }
    let t = std::time::Instant::now();
    match crate::mux::Client::open_remote(host, |_| {}) {
        Ok(a) => {
            println!("reached {host} in {:?}: {} terminals", t.elapsed(), a.panes.len());
            0
        }
        Err(e) => {
            eprintln!("jot reach try: {e}");
            1
        }
    }
}

fn status() {
    let s = State::load();
    println!("Reach from elsewhere: {}", if s.off { "off (jot reach on)" } else { "on" });
    println!("This machine:  {} at {}", crate::mux::hostname(), State::id());
    match &s.google {
        Some(g) => println!("Google:        {} (a phone signed in as it finds and reaches this machine)", g.email),
        None => println!("Google:        not linked (jot google): reached only on this network"),
    }
    println!("Devices let in: {} (jot devices)", s.devices.len());
}

fn devices() {
    let s = State::load();
    if s.devices.is_empty() {
        println!("No devices let in from elsewhere yet.");
        return;
    }
    for d in &s.devices {
        println!("{:<24} {}…  last in {}", d.name, &d.id[..d.id.len().min(10)], when(d.seen));
    }
}

fn when(ms: u64) -> String {
    let s = crate::mux::now_ms().saturating_sub(ms) / 1000;
    match s {
        0..=59 => "just now".into(),
        60..=3599 => format!("{}m ago", s / 60),
        3600..=86399 => format!("{}h ago", s / 3600),
        _ => format!("{}d ago", s / 86400),
    }
}
