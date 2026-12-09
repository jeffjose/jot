//! The folders you have been in, as zoxide keeps them: each time a pane
//! of this machine comes back to its prompt in a folder it was not in
//! before, the folder is counted, with when. @ offers them, wherever the
//! pane is, so a folder gone into once is found again from anywhere
//! without the disk being searched.
//!
//! state/jot/places, one line a folder: how many times, when last
//! (seconds since 1970), the path; shared by every window here, read
//! again before each write so none loses another's.

use super::*;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// How many folders are kept: those with the best score.
const KEPT: usize = 2000;

fn path() -> PathBuf {
    std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).unwrap_or_else(|| pty::home().join(".local/state")).join("jot/places")
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The folders on file: (times, when, path).
pub fn load() -> Vec<(u32, u64, PathBuf)> {
    std::fs::read_to_string(path())
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let mut it = l.splitn(3, '\t');
            Some((it.next()?.parse().ok()?, it.next()?.parse().ok()?, PathBuf::from(it.next()?)))
        })
        .collect()
}

/// How much a folder counts: how often, worth less the longer ago, as
/// zoxide weighs them.
pub fn frecency(times: u32, when: u64, now: u64) -> f64 {
    let age = now.saturating_sub(when);
    let w = if age < 3600 {
        4.0
    } else if age < 86400 {
        2.0
    } else if age < 7 * 86400 {
        0.5
    } else {
        0.25
    };
    times as f64 * w
}

/// `dir` gone into: counted, and the file written.
pub fn visit(dir: &Path) {
    if dir == pty::home() || dir == Path::new("/") {
        return;
    }
    let mut all = load();
    let t = now();
    match all.iter_mut().find(|(_, _, p)| p == dir) {
        Some(e) => {
            e.0 += 1;
            e.1 = t;
        }
        None => all.push((1, t, dir.to_path_buf())),
    }
    all.retain(|(_, _, p)| p.is_dir());
    all.sort_by(|a, b| frecency(b.0, b.1, t).total_cmp(&frecency(a.0, a.1, t)));
    all.truncate(KEPT);
    let text: String = all.iter().map(|(n, w, p)| format!("{n}\t{w}\t{}\n", p.display())).collect();
    let file = path();
    if let Some(d) = file.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let tmp = file.with_extension(format!("tmp{}", std::process::id()));
    if std::fs::write(&tmp, text).is_ok() {
        let _ = std::fs::rename(&tmp, &file);
    }
}

impl App {
    /// A pane of this machine back at its prompt: its folder counted when
    /// it is not the one it was in at its last prompt.
    pub(super) fn place_seen(&mut self, id: PaneId) {
        if crate::mux::split_id(id).0 != 0 {
            return;
        }
        let Some(p) = self.panes.get(&id) else { return };
        if p.pty.remote() {
            return;
        }
        let Some(cwd) = p.pty.cwd() else { return };
        if self.place_last.get(&id) == Some(&cwd) {
            return;
        }
        self.place_last.insert(id, cwd.clone());
        std::thread::spawn(move || visit(&cwd));
    }
}

#[cfg(test)]
mod tests {
    use super::frecency;

    #[test]
    fn often_and_lately_count_most() {
        let now = 10_000_000;
        assert!(frecency(3, now - 60, now) > frecency(3, now - 3 * 86400, now));
        assert!(frecency(10, now - 30 * 86400, now) > frecency(1, now - 30 * 86400, now));
    }
}
