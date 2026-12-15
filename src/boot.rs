//! The terminals kept running, and brought back after the machine restarts
//! (Settings › General, Start at boot): a systemd service of the user's,
//! jot.service, which starts this machine's session as the machine starts,
//! before anyone logs in (with Linger on, as `loginctl enable-linger` turns
//! it on). The session brings the last one back with no window: each
//! terminal in its folder, the agents in them resumed (mux::server's
//! bring_back). A window, or the quake window, opened later only shows them.
//! Not for opening a window: that is the desktop's (login.rs).

use std::path::PathBuf;
use std::process::Command;

const UNIT: &str = "jot.service";

fn dir() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| crate::pty::home().join(".config")).join("systemd/user")
}

fn path() -> PathBuf {
    dir().join(UNIT)
}

/// This jot, by a path good after it is updated (mise keeps one).
fn exe() -> String {
    std::env::current_exe().map(|e| e.to_string_lossy().trim_end_matches(" (deleted)").to_string()).unwrap_or_else(|_| "jot".into())
}

/// The unit: the session at `sock`, run by this jot, with what a shell in it
/// needs to find (the PATH, the shell, the language) as they are now: at
/// boot there is no login to give them.
fn unit(exe: &str, sock: &str, env: &[(&str, String)]) -> String {
    let quote = |s: &str| format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"").replace('%', "%%"));
    let env: String = env.iter().filter(|(_, v)| !v.is_empty()).map(|(k, v)| format!("Environment={}\n", quote(&format!("{k}={v}")))).collect();
    format!(
        "# Written by jot (Settings › General, Start at boot): its terminals kept\n\
         # running, and brought back after a restart, with no window.\n\
         [Unit]\n\
         Description=jot: terminals, kept running and brought back after a restart\n\
         \n\
         [Service]\n\
         ExecStart={} serve {} --boot\n\
         {env}\
         Restart=on-failure\n\
         RestartSec=2\n\
         \n\
         [Install]\n\
         WantedBy=default.target\n",
        quote(exe),
        quote(sock)
    )
}

fn now() -> String {
    let env: Vec<(&str, String)> = ["PATH", "SHELL", "LANG", "LC_ALL", "EDITOR", "VISUAL"].into_iter().map(|k| (k, std::env::var(k).unwrap_or_default())).collect();
    unit(&exe(), &crate::mux::socket().to_string_lossy(), &env)
}

fn systemctl(args: &[&str]) -> std::io::Result<()> {
    let out = Command::new("systemctl").arg("--user").args(args).output()?;
    if out.status.success() {
        return Ok(());
    }
    let said = String::from_utf8_lossy(&out.stderr).trim().to_string();
    Err(std::io::Error::other(if said.is_empty() { format!("systemctl {} failed", args.join(" ")) } else { said }))
}

/// Whether it is to: the unit there and enabled.
pub fn on() -> bool {
    path().exists() && dir().join("default.target.wants").join(UNIT).exists()
}

/// Turned on: written and enabled, for the next boot (this session, started
/// by a window, runs on as it is); off: disabled and taken away. Whether
/// the machine starts it before a login (Linger), said when it does not.
pub fn set(on: bool) -> std::io::Result<Option<String>> {
    // Off kept, so that it is not turned on again (mend); on, the default.
    if on {
        crate::persist::unset_config_value("start-at-boot");
    } else {
        crate::persist::set_config_value("start-at-boot", "false");
    }
    let p = path();
    if on {
        std::fs::create_dir_all(dir())?;
        std::fs::write(&p, now())?;
        systemctl(&["daemon-reload"])?;
        systemctl(&["enable", UNIT])?;
        return Ok((!lingers()).then(|| "Terminals come back once you log in. To have them before, run: loginctl enable-linger".to_string()));
    }
    let _ = systemctl(&["disable", UNIT]);
    match std::fs::remove_file(&p) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let _ = systemctl(&["daemon-reload"]);
    Ok(None)
}

/// Whether this jot's session is the one the machine gives the user: its
/// runtime folder the login's (/run/user/UID), or none said.
fn machines_own() -> bool {
    match std::env::var_os("XDG_RUNTIME_DIR") {
        None => true,
        Some(d) => std::path::Path::new(&d) == std::path::Path::new(&format!("/run/user/{}", unsafe { libc::getuid() })),
    }
}

/// Whether the user's services start at boot, not at their login.
fn lingers() -> bool {
    let user = std::env::var("USER").unwrap_or_default();
    std::path::Path::new("/var/lib/systemd/linger").join(user).exists()
}

/// Turned on, unless it was turned off; on, written again when what it
/// says has changed (this jot elsewhere, a
/// PATH of more), for the next boot.
pub fn mend() {
    // Only the machine's own session's: a jot started with a runtime
    // folder of its own (a test's, a sandbox's) would write its socket into
    // the one unit there is, and the machine would start that at boot.
    if !machines_own() {
        crate::debuglog::log("boot: jot.service left as it is: not this machine's session's runtime folder");
        return;
    }
    let p = path();
    if !on() {
        // On unless turned off (start-at-boot = false, as Settings writes
        // it): turned on once, where systemd is.
        if crate::persist::load_config().start_at_boot && Command::new("systemctl").arg("--version").output().is_ok_and(|o| o.status.success()) {
            match set(true) {
                Ok(_) => crate::debuglog::log("boot: jot.service on, as by default"),
                Err(e) => crate::debuglog::log(format!("boot: jot.service not turned on: {e}")),
            }
        }
        return;
    }
    let want = now();
    if std::fs::read_to_string(&p).ok().as_deref() != Some(want.as_str()) && std::fs::write(&p, want).is_ok() {
        let _ = systemctl(&["daemon-reload"]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn its_unit_starts_the_session_at_boot_with_the_path_it_was_given() {
        let u = unit("/home/a b/jot", "/run/user/1000/jot-1000/session.sock", &[("PATH", "/x:/y".into()), ("LANG", String::new())]);
        assert!(u.contains("ExecStart=\"/home/a b/jot\" serve \"/run/user/1000/jot-1000/session.sock\" --boot\n"), "{u}");
        assert!(u.contains("Environment=\"PATH=/x:/y\"\n"), "{u}");
        assert!(!u.contains("LANG"), "{u}");
        assert!(u.contains("WantedBy=default.target"));
        assert!(unit("/50%/jot", "s", &[]).contains("\"/50%%/jot\""));
    }
}

/// How it stands, for Settings: whether this machine has systemd, whether
/// the service is on and running now, and whether it starts before a login.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub systemd: bool,
    pub on: bool,
    /// This session is the service's (else a window's: the service takes
    /// over at the next restart).
    pub running: bool,
    pub linger: bool,
}

/// Looked at now (a few calls to systemctl: when Settings › General opens,
/// and after something is done there, not as it is drawn).
pub fn status() -> Status {
    let systemd = Command::new("systemctl").args(["--user", "--version"]).output().is_ok_and(|o| o.status.success());
    let running = systemd && Command::new("systemctl").args(["--user", "is-active", UNIT]).output().is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == "active");
    Status { systemd, on: on(), running, linger: lingers() }
}

/// What turns on starting before a login, as it is typed: for the user
/// themselves, systemd lets them without root on most machines.
pub fn linger_command() -> String {
    format!("loginctl enable-linger {}", std::env::var("USER").unwrap_or_default())
}

/// Starting before a login turned on, as linger_command says.
pub fn enable_linger() -> std::io::Result<()> {
    let out = Command::new("loginctl").args(["enable-linger"]).output()?;
    if out.status.success() && lingers() {
        return Ok(());
    }
    let said = String::from_utf8_lossy(&out.stderr).trim().to_string();
    Err(std::io::Error::other(if said.is_empty() { "loginctl could not turn it on".to_string() } else { said }))
}
