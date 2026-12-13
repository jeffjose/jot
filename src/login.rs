//! jot opened as you log in, with everything as it was (Settings ›
//! Startup): a file in the desktop's own startup folder (~/.config/
//! autostart, which every desktop reads, systemd's among them), so nothing
//! needs root, and the desktop is there when it runs: a systemd service of
//! the user's is started before there is a screen, or never told there is
//! one (XFCE). It runs `jot --login`, which brings the last session back
//! without asking: the workspaces, each shell in its folder, and the
//! agents that ran in them resumed (resume.rs).

use std::path::PathBuf;

fn path() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| crate::pty::home().join(".config")).join("autostart/jot.desktop")
}

/// This jot, by a path good after it is updated.
fn exe() -> String {
    std::env::current_exe().map(|e| e.to_string_lossy().trim_end_matches(" (deleted)").to_string()).unwrap_or_else(|_| "jot".into())
}

fn entry(exe: &str) -> String {
    // As the desktop entry format quotes an argument.
    let quoted: String = exe.chars().flat_map(|c| if "\"`$\\".contains(c) { vec!['\\', '\\', c] } else if c == '%' { vec!['%', '%'] } else { vec![c] }).collect();
    format!("[Desktop Entry]\nType=Application\nName=jot\nComment=Opened at login with everything as it was (Settings › Startup in jot)\nExec=\"{quoted}\" --login\nIcon=jot\nTerminal=false\nStartupWMClass=jot\nX-GNOME-Autostart-enabled=true\n")
}

/// Whether it is to. One turned off in the desktop's own settings is kept
/// by it with Hidden=true, or the like.
pub fn on() -> bool {
    std::fs::read_to_string(path()).is_ok_and(|t| enabled(&t))
}

fn enabled(text: &str) -> bool {
    !text.lines().map(|l| l.replace(' ', "")).any(|l| l == "Hidden=true" || l == "X-GNOME-Autostart-enabled=false")
}

pub fn set(on: bool) -> std::io::Result<()> {
    let p = path();
    if on {
        std::fs::create_dir_all(p.parent().unwrap_or(&p))?;
        return std::fs::write(&p, entry(&exe()));
    }
    match std::fs::remove_file(&p) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// The jot it names gone (installed another way since): this one named.
pub fn mend() {
    let p = path();
    let Some(text) = std::fs::read_to_string(&p).ok().filter(|t| enabled(t)) else { return };
    let names = text.lines().find_map(|l| l.strip_prefix("Exec=\"")).and_then(|l| l.split('"').next()).unwrap_or("");
    if !names.is_empty() && !std::path::Path::new(names).exists() {
        let _ = std::fs::write(&p, entry(&exe()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn its_entry_names_this_jot_and_is_off_when_the_desktop_says() {
        let e = entry("/home/a b/50%/jot");
        assert!(e.contains("Exec=\"/home/a b/50%%/jot\" --login\n"), "{e}");
        assert!(enabled(&e));
        assert!(!enabled(&format!("{e}Hidden=true\n")));
        assert!(!enabled(&e.replace("enabled=true", "enabled=false")));
    }
}
