//! Ctrl K's Recent kept across restarts: when you last went into each
//! terminal, in state/jot/recent, shared by every window here.
//!
//! A terminal of this machine is known by its pane's name for good (its
//! key, JOT_PANE_KEY: the same after jot restarts, after the window does,
//! and after the machine does, Restore giving each pane its key back); one
//! no pane shows, whose key the window cannot read, by its name in the
//! session as it was when it was last in a pane, while the machine has
//! not restarted since. Another machine's, by its host and its name there.
//!
//! One line a terminal: its id, when (seconds since 1970), and for this
//! machine's its name in the session and the boot it was in.

use super::*;
use std::time::{SystemTime, UNIX_EPOCH};

/// How many terminals are remembered: the most recent.
const KEPT: usize = 500;

#[derive(Default)]
pub(super) struct Recent {
    /// When each was last gone into, by id.
    pub at: HashMap<String, u64>,
    /// Each terminal's id, once known: (machine, name in its session).
    pub ids: HashMap<(usize, u64), String>,
}

struct Line {
    id: String,
    at: u64,
    sid: u64,
    boot: String,
}

fn path() -> PathBuf {
    persist::state_dir().join("recent")
}

fn boot() -> String {
    std::fs::read_to_string("/proc/sys/kernel/random/boot_id").map(|b| b.trim().to_string()).unwrap_or_default()
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn parse(text: &str) -> Vec<Line> {
    text.lines()
        .filter_map(|l| {
            let mut w = l.split('\t');
            let id = w.next()?.to_string();
            let at = w.next()?.parse().ok()?;
            let sid = w.next().and_then(|s| s.parse().ok()).unwrap_or(0);
            let boot = w.next().unwrap_or("").to_string();
            (!id.is_empty()).then_some(Line { id, at, sid, boot })
        })
        .collect()
}

/// The key a shell of this machine was started with (JOT_PANE_KEY).
fn key_of(pid: i32) -> Option<String> {
    if pid <= 0 {
        return None;
    }
    let raw = std::fs::read(format!("/proc/{pid}/environ")).ok()?;
    raw.split(|b| *b == 0).find_map(|kv| kv.strip_prefix(b"JOT_PANE_KEY=")).map(|v| String::from_utf8_lossy(v).into_owned()).filter(|k| !k.is_empty())
}

impl Recent {
    /// As the file has it: this machine's terminals no pane shows known by
    /// their name in the session, while it is the same boot.
    pub fn load() -> Recent {
        let mut r = Recent::default();
        let here = boot();
        for l in parse(&std::fs::read_to_string(path()).unwrap_or_default()) {
            if l.sid > 0 && !l.boot.is_empty() && l.boot == here {
                r.ids.insert((0, l.sid), l.id.clone());
            }
            let at = r.at.entry(l.id).or_default();
            *at = (*at).max(l.at);
        }
        r
    }
}

impl App {
    /// Terminal (`k`, `sid`)'s id for Recent, if it can be known.
    pub(super) fn recent_id(&mut self, k: usize, sid: u64) -> Option<String> {
        if k > 0 {
            let host = self.machines.get(k).and_then(|m| m.host.clone())?;
            return Some(format!("{host}:{sid}"));
        }
        // Shown in a pane here: its key, read from its shell.
        let base = crate::mux::app_id(k, sid);
        let pid = self.views(base).first().and_then(|v| self.panes.get(v)).map(|p| p.pty.pid);
        if let Some(key) = pid.and_then(key_of) {
            self.term_recent.ids.insert((k, sid), key.clone());
            return Some(key);
        }
        self.term_recent.ids.get(&(k, sid)).cloned()
    }

    /// When terminal (`k`, `sid`) was last gone into, seconds since 1970:
    /// Ctrl K's Recent, for those not gone into since the window opened.
    pub(super) fn recent_at(&self, k: usize, sid: u64) -> Option<u64> {
        let id = match self.term_recent.ids.get(&(k, sid)) {
            Some(id) => id.clone(),
            None if k > 0 => format!("{}:{sid}", self.machines.get(k)?.host.clone()?),
            None => {
                let v = *self.views(crate::mux::app_id(k, sid)).first()?;
                key_of(self.panes.get(&v)?.pty.pid)?
            }
        };
        self.term_recent.at.get(&id).copied()
    }

    /// Terminal (`k`, `sid`) gone into now: kept, in the file too (merged
    /// with what other windows wrote there).
    pub(super) fn recent_used(&mut self, k: usize, sid: u64) {
        let Some(id) = self.recent_id(k, sid) else { return };
        let t = now();
        self.term_recent.at.insert(id.clone(), t);
        let here = boot();
        let mut lines = parse(&std::fs::read_to_string(path()).unwrap_or_default());
        lines.retain(|l| l.id != id);
        lines.push(Line { id, at: t, sid: if k == 0 { sid } else { 0 }, boot: if k == 0 { here } else { String::new() } });
        for l in &lines {
            let at = self.term_recent.at.entry(l.id.clone()).or_default();
            *at = (*at).max(l.at);
        }
        lines.sort_by_key(|l| std::cmp::Reverse(l.at));
        lines.truncate(KEPT);
        let text: String = lines.iter().map(|l| format!("{}\t{}\t{}\t{}\n", l.id, l.at, l.sid, l.boot)).collect();
        let _ = std::fs::create_dir_all(persist::state_dir());
        let tmp = path().with_extension("tmp");
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(tmp, path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_read_back_as_written() {
        let l = parse("0123abcd\t1796270000\t7\tboot-1\nhost:3\t1796270100\t0\t\nbad\n");
        assert_eq!(l.len(), 2);
        assert_eq!((l[0].id.as_str(), l[0].at, l[0].sid, l[0].boot.as_str()), ("0123abcd", 1796270000, 7, "boot-1"));
        assert_eq!((l[1].id.as_str(), l[1].sid), ("host:3", 0));
    }
}
