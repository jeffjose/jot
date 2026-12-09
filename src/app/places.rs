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

/// jot starting: the folders the shells' histories went into (seed) put
/// with those on file, each counted as the more of the two (not added,
/// so starting again counts none twice), and written down.
pub fn seed_from_history() {
    let mut map: std::collections::HashMap<PathBuf, (u32, u64)> = load().into_iter().map(|(n, w, p)| (p, (n, w))).collect();
    for (n, w, p) in seed(&pty::home()) {
        map.entry(p)
            .and_modify(|e| {
                e.0 = e.0.max(n);
                e.1 = e.1.max(w);
            })
            .or_insert((n, w));
    }
    let all: Vec<(u32, u64, PathBuf)> = map.into_iter().map(|(p, (n, w))| (n, w, p)).collect();
    write(&all, true);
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
    write(&all, all.len() > KEPT);
}

/// The folders written down, those that count most kept; when `prune` is set
/// (at startup or when over `KEPT`), folders that no longer exist are removed.
fn write(all: &[(u32, u64, PathBuf)], prune: bool) {
    let t = now();
    let mut all: Vec<(u32, u64, PathBuf)> = if prune {
        all.iter().filter(|(_, _, p)| p.is_dir()).cloned().collect()
    } else {
        all.to_vec()
    };
    all.sort_by(|a, b| frecency(b.0, b.1, t).total_cmp(&frecency(a.0, a.1, t)));
    all.truncate(KEPT);
    let mut text = String::with_capacity(all.len() * 48);
    use std::fmt::Write as _;
    for (n, w, p) in &all {
        let _ = writeln!(text, "{n}\t{w}\t{}", p.display());
    }
    let file = path();
    if let Some(d) = file.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let tmp = file.with_extension(format!("tmp{}.{:?}", std::process::id(), std::thread::current().id()).replace(['(', ')', ' '], ""));
    if std::fs::write(&tmp, text).is_ok() {
        let _ = std::fs::rename(&tmp, &file);
    }
}

/// The commands in a shell's history, each with when it ran if the file
/// says (tcsh's #+time, bash's #time, zsh's `: time:0;`, fish's when:).
fn history_lines(text: &str) -> Vec<(Option<u64>, String)> {
    let mut out = Vec::new();
    let mut when: Option<u64> = None;
    for l in text.lines() {
        if let Some(t) = l.strip_prefix("#+").or_else(|| l.strip_prefix('#')).and_then(|t| t.trim().parse().ok()) {
            when = Some(t);
            continue;
        }
        if let Some(t) = l.trim().strip_prefix("when:").and_then(|t| t.trim().parse().ok()) {
            if let Some(last) = out.last_mut() {
                let last: &mut (Option<u64>, String) = last;
                last.0 = Some(t);
            }
            continue;
        }
        let cmd = match l.strip_prefix(": ").and_then(|r| r.split_once(';')) {
            Some((meta, cmd)) => {
                when = meta.split(':').next().and_then(|t| t.trim().parse().ok());
                cmd
            }
            None => l.strip_prefix("- cmd: ").unwrap_or(l),
        };
        out.push((when.take(), cmd.to_string()));
    }
    out
}

/// The folders the histories in `home` went into: each cd or pushd
/// followed from home, one after another (a folder not there left out:
/// a guess gone wrong, the history being every terminal's at once), and
/// any folder written whole (/… or ~/…) in a command, or a file's. Each
/// with how many times and when last.
pub fn seed(home: &Path) -> Vec<(u32, u64, PathBuf)> {
    let files = [".history", ".bash_history", ".zsh_history", ".local/share/fish/fish_history"];
    let mut seen: std::collections::HashMap<PathBuf, (u32, u64)> = std::collections::HashMap::new();
    let mut canon_cache: std::collections::HashMap<PathBuf, Option<PathBuf>> = std::collections::HashMap::new();
    let mut dir_cache: std::collections::HashMap<PathBuf, Option<PathBuf>> = std::collections::HashMap::new();
    let mut add = |p: PathBuf, when: u64| {
        seen.entry(p)
            .and_modify(|e| {
                e.0 += 1;
                e.1 = e.1.max(when);
            })
            .or_insert((1, when));
    };
    let expand = |w: &str, cur: &Path| -> PathBuf {
        let w = w.trim_matches(|c| c == '"' || c == '\'');
        match w.strip_prefix("~/") {
            Some(rest) => home.join(rest),
            None if w == "~" || w.is_empty() => home.to_path_buf(),
            None => cur.join(w),
        }
    };
    for f in files {
        let file = home.join(f);
        let Ok(text) = std::fs::read_to_string(&file) else { continue };
        let mtime = std::fs::metadata(&file).ok().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
        let mut cur = home.to_path_buf();
        for (when, line) in history_lines(&text) {
            let when = when.unwrap_or(mtime);
            for part in line.split([';', '|', '&']) {
                let mut words = part.split_whitespace();
                let Some(first) = words.next() else { continue };
                match (first, words.next()) {
                    ("cd" | "pushd" | "z", None) => cur = home.to_path_buf(),
                    ("cd" | "pushd", Some(arg)) if arg != "-" && !arg.starts_with('-') && !arg.contains('$') => {
                        let raw = expand(arg, &cur);
                        let resolved = canon_cache.entry(raw).or_insert_with_key(|k| k.canonicalize().ok().filter(|p| p.is_dir())).clone();
                        if let Some(p) = resolved {
                            cur = p.clone();
                            if p != home {
                                add(p, when);
                            }
                        }
                    }
                    (_, second) => {
                        for w in second.into_iter().chain(words) {
                            let w = w.trim_matches(|c| c == '"' || c == '\'');
                            if !(w.starts_with('/') || w.starts_with("~/")) || w.contains('$') || w.contains('*') {
                                continue;
                            }
                            let p = expand(w, &cur);
                            let dir = dir_cache
                                .entry(p)
                                .or_insert_with_key(|k| {
                                    let m = std::fs::metadata(k).ok()?;
                                    if m.is_dir() { Some(k.clone()) } else if m.is_file() { k.parent().map(Path::to_path_buf) } else { None }
                                })
                                .clone();
                            if let Some(d) = dir.filter(|d| d != home && d != Path::new("/") && !d.starts_with("/tmp") && !d.starts_with("/proc") && !d.starts_with("/dev")) {
                                add(d, when);
                            }
                        }
                    }
                }
            }
        }
    }
    seen.into_iter().map(|(p, (n, w))| (n, w, p)).collect()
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
    use super::{frecency, seed};

    /// The histories followed: cd one after another from home, a folder
    /// not there left out, one written whole in any command taken, times
    /// and when kept; tcsh's and bash's both read.
    #[test]
    fn histories_seed_the_folders() {
        // Not under /tmp, which seeding passes over.
        let home = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("target/jot-seed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        for d in ["scripts/comfyx", "scripts/jot/src", "Downloads"] {
            std::fs::create_dir_all(home.join(d)).unwrap();
        }
        std::fs::write(home.join("Downloads/a.pdf"), "x").unwrap();
        std::fs::write(home.join(".history"), "#+100\ncd scripts\n#+200\ncd comfyx\n#+300\ncd ../jot && ls\n#+400\ncd nowhere\n#+500\ncd\n#+600\ncd ~/scripts/jot/src\n").unwrap();
        std::fs::write(home.join(".bash_history"), format!("#700\nevince {}/Downloads/a.pdf\ncd scripts\n", home.display())).unwrap();
        let got = seed(&home);
        let find = |rel: &str| got.iter().find(|(_, _, p)| *p == home.join(rel).canonicalize().unwrap()).map(|e| (e.0, e.1));
        assert_eq!(find("scripts/comfyx"), Some((1, 200)));
        assert_eq!(find("scripts/jot"), Some((1, 300)));
        assert_eq!(find("scripts/jot/src"), Some((1, 600)));
        assert_eq!(find("Downloads"), Some((1, 700)));
        assert_eq!(find("scripts").map(|e| e.0), Some(2), "from tcsh and bash");
        assert!(!got.iter().any(|(_, _, p)| p.ends_with("nowhere")));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn often_and_lately_count_most() {
        let now = 10_000_000;
        assert!(frecency(3, now - 60, now) > frecency(3, now - 3 * 86400, now));
        assert!(frecency(10, now - 30 * 86400, now) > frecency(1, now - 30 * 86400, now));
    }
}
