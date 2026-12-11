//! A newer jot installed (P2 on the "jot: pane header" canvas, "Where
//! restart goes"): the binary this window runs from is looked at every
//! few seconds; replaced (a build, an install) and settled, the title
//! bar's bell steps aside for "Restart to update", whose click is the
//! palette's Restart jot (`jot restart --all`): every window closed and
//! opened again as it was, the terminals running on.

use super::*;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

/// How often the binary is looked at, and how long a new one must stay
/// as it is before it is offered (not one half written).
const LOOK_EVERY: Duration = Duration::from_secs(5);
const SETTLED: Duration = Duration::from_secs(3);

/// The binary's file as last seen: which one (inode), how big, when made.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Seen {
    ino: u64,
    len: u64,
    mtime: i64,
}

#[derive(Default)]
pub struct Update {
    /// The binary's path, and the file as this window started from it.
    path: Option<PathBuf>,
    started: Option<Seen>,
    /// A different file there, and since when it has looked so.
    changed: Option<(Seen, Instant)>,
    looked: Option<Instant>,
    /// Settled: offered, with when it was made (seconds since the epoch).
    pub ready: Option<i64>,
    /// Clicked: the restart under way.
    pub restarting: bool,
}

fn seen(path: &Path) -> Option<Seen> {
    let m = std::fs::metadata(path).ok().filter(|m| m.is_file() && m.len() > 0)?;
    Some(Seen { ino: m.ino(), len: m.len(), mtime: m.mtime() })
}

impl App {
    /// Once in a while (about_to_wait): the binary looked at; a new one,
    /// settled, offered in the title bar.
    pub(super) fn update_tick(&mut self) {
        let u = &mut self.update;
        if u.ready.is_some() || u.looked.is_some_and(|t| t.elapsed() < LOOK_EVERY) {
            return;
        }
        u.looked = Some(Instant::now());
        if u.path.is_none() {
            let exe = std::env::current_exe().map(|e| PathBuf::from(e.to_string_lossy().trim_end_matches(" (deleted)"))).ok();
            u.started = exe.as_deref().and_then(seen);
            u.path = exe;
            return;
        }
        let Some(now) = u.path.as_deref().and_then(seen) else { return };
        if Some(now) == u.started {
            u.changed = None;
            return;
        }
        match u.changed {
            Some((was, since)) if was == now && since.elapsed() >= SETTLED => {
                crate::debuglog::log(format!("update: a newer jot at {}", u.path.as_ref().map(|p| p.display().to_string()).unwrap_or_default()));
                u.ready = Some(now.mtime);
                self.redraw();
            }
            Some((was, _)) if was == now => {}
            _ => u.changed = Some((now, Instant::now())),
        }
    }

    /// The pill clicked: said so, and every window restarted as the jot
    /// installed now.
    pub(super) fn update_restart(&mut self) {
        self.update.restarting = true;
        self.full = true;
        self.redraw();
        self.restart_all();
    }

    /// Its tooltip: when the new one was made, and what a restart does.
    pub(super) fn update_tip(&self) -> String {
        let built = self.update.ready.map(|t| super::jobrow::hm(t as u64)).unwrap_or_default();
        format!("A newer jot is installed  ·  built {built}\nWindows close and open again as they are;\nterminals keep running")
    }
}
