//! The themes past jot's own (theme.rs): the thousand and more of
//! iTerm2-Color-Schemes, the collection Ghostty and others take theirs
//! from, had whole in one small file the first time they are asked for
//! (Ctrl K › Theme › More themes) and kept in the cache; nothing of it is
//! in jot. One picked is written to the `themes` folder beside config.toml,
//! as Ghostty writes a theme, so it is there without the cache, on another
//! machine with the same dotfiles too; one put there by hand is listed with
//! them.

use crate::theme::{Theme, THEMES};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock, RwLock};

/// Every release has it under this name: the newest is always here.
const FROM: &str = "https://github.com/mbadolato/iTerm2-Color-Schemes/releases/latest/download/ghostty-themes.tgz";
/// Had again, quietly, when older than this as the picker opens.
const STALE: std::time::Duration = std::time::Duration::from_secs(30 * 24 * 3600);
/// What it may grow to: it is 1.4 MB unpacked.
const MOST: usize = 32 << 20;

/// Where a theme is from.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum From {
    Jot,
    /// The themes folder: picked before, or put there.
    Kept,
    /// The collection.
    More,
}

/// What became of the last time they were asked for.
#[derive(Clone, PartialEq, Debug)]
pub enum Getting {
    No,
    Now,
    Failed(String),
}

/// All those known, jot's first, a place in it once given kept: the others
/// are only added after.
fn known() -> &'static RwLock<Vec<(&'static Theme, From)>> {
    static ALL: OnceLock<RwLock<Vec<(&'static Theme, From)>>> = OnceLock::new();
    ALL.get_or_init(|| {
        let mut v: Vec<(&'static Theme, From)> = THEMES.iter().map(|t| (t, From::Jot)).collect();
        let mut files: Vec<_> = std::fs::read_dir(folder()).into_iter().flatten().flatten().filter_map(|e| Some((e.file_name().into_string().ok()?, std::fs::read_to_string(e.path()).ok()?))).collect();
        files.sort();
        for (name, text) in files {
            if let Some(t) = read(&name, &text).filter(|t| !v.iter().any(|(o, _)| same(o.name, &t.name))) {
                v.push((t.leak(), From::Kept));
            }
        }
        RwLock::new(v)
    })
}

static GETTING: Mutex<Getting> = Mutex::new(Getting::No);

/// A theme as it is read, its name its own.
struct Read {
    name: String,
    bg: u32,
    fg: u32,
    cursor: u32,
    selection: u32,
    ansi: [u32; 16],
}

impl Read {
    /// For as long as jot runs, as its own are.
    fn leak(self) -> &'static Theme {
        let lum = |c: u32| 299 * (c >> 16 & 255) + 587 * (c >> 8 & 255) + 114 * (c & 255);
        Box::leak(Box::new(Theme { dark: lum(self.bg) < 128_000, name: Box::leak(self.name.into_boxed_str()), bg: self.bg, fg: self.fg, cursor: self.cursor, selection: self.selection, ansi: self.ansi }))
    }
}

/// The same name, whatever its case and accents ("Rosé Pine").
fn same(a: &str, b: &str) -> bool {
    let plain = |s: &str| s.trim().replace('é', "e").to_lowercase();
    plain(a) == plain(b)
}

fn folder() -> PathBuf {
    crate::persist::config_path().with_file_name("themes")
}

fn cache() -> PathBuf {
    std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| crate::pty::home().join(".cache")).join("jot/themes")
}

/// A theme as Ghostty writes one: `palette = 0=#1d1f21`, `background =
/// #…`. None when it has no ground, text or sixteen colors.
fn read(name: &str, text: &str) -> Option<Read> {
    let hex = |s: &str| {
        let s = s.trim().trim_start_matches('#');
        (s.len() == 6).then(|| u32::from_str_radix(s, 16).ok()).flatten()
    };
    if name.is_empty() || name.len() > 80 || name.starts_with('.') || name.contains(['/', '\\', '\n', '\t', '"']) {
        return None;
    }
    let (mut bg, mut fg, mut cursor, mut selection, mut ansi) = (None, None, None, None, [None; 16]);
    for l in text.lines() {
        let Some((k, v)) = l.split_once('=') else { continue };
        match k.trim() {
            "background" => bg = hex(v),
            "foreground" => fg = hex(v),
            "cursor-color" => cursor = hex(v),
            "selection-background" => selection = hex(v),
            "palette" => {
                if let Some((n, c)) = v.split_once('=') {
                    if let Some(a) = n.trim().parse::<usize>().ok().and_then(|n| ansi.get_mut(n)) {
                        *a = hex(c);
                    }
                }
            }
            _ => {}
        }
    }
    let (bg, fg) = (bg?, fg?);
    let mut colors = [0; 16];
    for (to, from) in colors.iter_mut().zip(ansi) {
        *to = from?;
    }
    Some(Read { name: name.trim().to_string(), bg, fg, cursor: cursor.unwrap_or(fg), selection: selection.unwrap_or_else(|| crate::canvas::mix(bg, fg, 50)), ansi: colors })
}

fn written(t: &Theme) -> String {
    let mut s = String::new();
    for (i, c) in t.ansi.iter().enumerate() {
        s += &format!("palette = {i}=#{c:06x}\n");
    }
    s + &format!("background = #{:06x}\nforeground = #{:06x}\ncursor-color = #{:06x}\nselection-background = #{:06x}\n", t.bg, t.fg, t.cursor, t.selection)
}

/// The files of a tar, by the last part of their names: none is written
/// anywhere under the name it came with.
fn untar(b: &[u8]) -> Vec<(String, &[u8])> {
    let mut out = Vec::new();
    let mut at = 0;
    let text = |b: &[u8]| String::from_utf8_lossy(b.split(|c| *c == 0).next().unwrap_or(&[])).into_owned();
    while let Some(head) = b.get(at..at + 512).filter(|h| h[0] != 0) {
        let Ok(size) = usize::from_str_radix(text(&head[124..136]).trim(), 8) else { break };
        let Some(body) = (at + 512).checked_add(size).and_then(|end| b.get(at + 512..end)) else { break };
        if matches!(head[156], b'0' | 0) {
            let name = text(&head[..100]);
            out.push((name.rsplit('/').next().unwrap_or("").to_string(), body));
        }
        at += 512 + size.div_ceil(512) * 512;
    }
    out
}

/// Those of an unpacked collection not known yet, added. How many it has.
fn take(tar: &[u8]) -> usize {
    let mut found: Vec<Read> = untar(tar).into_iter().filter_map(|(name, b)| read(&name, &String::from_utf8_lossy(b))).collect();
    let n = found.len();
    found.sort_by_key(|t| t.name.to_lowercase());
    let Ok(mut all) = known().write() else { return n };
    let mut have: HashSet<String> = all.iter().map(|(t, _)| t.name.replace('é', "e").to_lowercase()).collect();
    // (What jot's own were called.)
    have.extend(OLD.iter().map(|(old, _)| old.to_lowercase()));
    for t in found {
        if have.insert(t.name.to_lowercase()) {
            all.push((t.leak(), From::More));
        }
    }
    n
}

/// The collection out of the cache, read once. Whether it is there.
pub fn load() -> bool {
    static DONE: OnceLock<bool> = OnceLock::new();
    if DONE.get().is_some_and(|d| *d) {
        return true;
    }
    let there = std::fs::read(cache()).is_ok_and(|b| take(&b) > 0);
    if there {
        let _ = DONE.set(true);
    }
    there || all().iter().any(|(_, _, f)| *f == From::More)
}

pub fn getting() -> Getting {
    GETTING.lock().map(|g| g.clone()).unwrap_or(Getting::No)
}

/// Had from its address, on a thread; `done` as it is there or is not.
pub fn get(done: impl FnOnce() + Send + 'static) {
    match GETTING.lock() {
        Ok(mut g) if *g != Getting::Now => *g = Getting::Now,
        _ => return,
    }
    std::thread::spawn(move || {
        let got = fetch();
        if let Ok(mut g) = GETTING.lock() {
            *g = got.err().map_or(Getting::No, Getting::Failed);
        }
        done();
    });
}

/// Had again if what is kept is old, saying nothing either way.
pub fn freshen() {
    let old = std::fs::metadata(cache()).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|d| d > STALE));
    static ASKED: std::sync::Once = std::sync::Once::new();
    if old {
        ASKED.call_once(|| {
            std::thread::spawn(|| {
                let _ = fetch();
            });
        });
    }
}

fn fetch() -> Result<(), String> {
    use std::process::{Command, Stdio};
    let to = cache();
    let dir = to.parent().ok_or("No cache folder")?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let packed = to.with_extension(format!("{}.part", std::process::id()));
    let got = Command::new("curl").args(["-sSfL", "--proto", "=https", "--max-time", "30", "--max-filesize", "20000000", "-o"]).arg(&packed).arg(FROM).stdin(Stdio::null()).stdout(Stdio::null()).output().map_err(|_| "Needs curl".to_string())?;
    let tar = if got.status.success() { Command::new("gzip").arg("-dc").arg("--").arg(&packed).stdin(Stdio::null()).output().map_err(|_| "Needs gzip".to_string()).map(|o| o.stdout) } else { Err(String::from_utf8_lossy(&got.stderr).trim().trim_start_matches("curl: ").to_string()) };
    let _ = std::fs::remove_file(&packed);
    let tar = tar?;
    if tar.len() > MOST || take(&tar) == 0 {
        return Err("What came has no themes in it".into());
    }
    // Whole or not at all.
    let part = to.with_extension(format!("{}.new", std::process::id()));
    std::fs::write(&part, &tar).and_then(|_| std::fs::rename(&part, &to)).map_err(|e| e.to_string())
}

/// Every theme known, its place among them, and where it is from.
pub fn all() -> Vec<(usize, &'static Theme, From)> {
    known().read().map(|v| v.iter().enumerate().map(|(i, (t, f))| (i, *t, *f)).collect()).unwrap_or_default()
}

/// Jot's own and those kept, for where only a few are shown.
pub fn mine() -> Vec<(usize, &'static Theme)> {
    all().into_iter().filter(|(.., f)| *f != From::More).map(|(i, t, _)| (i, t)).collect()
}

pub fn at(i: usize) -> Option<&'static Theme> {
    known().read().ok()?.get(i).map(|(t, _)| *t)
}

/// One of the collection picked: written to the themes folder, there
/// whatever becomes of the cache.
pub fn keep(name: &str) {
    let Ok(mut all) = known().write() else { return };
    let Some((t, from)) = all.iter_mut().find(|(t, f)| *f == From::More && t.name == name) else { return };
    let dir = folder();
    if std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(dir.join(t.name), written(t))).is_ok() {
        *from = From::Kept;
    }
}

/// What jot's own were called before.
const OLD: [(&str, &str); 2] = [("Dark 2026", "Default"), ("Light 2026", "Default Light")];

/// The theme of a name: jot's, one kept, one of the collection; the first
/// of jot's when there is none of that name.
pub fn by_name(name: &str) -> &'static Theme {
    let name = name.trim();
    let name = OLD.iter().find(|(old, _)| old.eq_ignore_ascii_case(name)).map_or(name, |(_, new)| *new);
    let find = || known().read().ok().and_then(|v| v.iter().find(|(t, _)| t.name.eq_ignore_ascii_case(name)).map(|(t, _)| *t));
    if let Some(t) = find() {
        return t;
    }
    // Of the collection, the folder without it (another machine's pane):
    // looked for there once a name.
    static MISSED: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let first = MISSED.lock().is_ok_and(|mut m| {
        let new = !m.iter().any(|n| n == name);
        if new {
            m.push(name.to_string());
        }
        new
    });
    if first {
        // Kept by another window since this one started; else the cache.
        let file = (!name.contains('/')).then(|| std::fs::read_to_string(folder().join(name)).ok()).flatten();
        // (Its lock let go of before load() takes it.)
        match file.and_then(|t| read(name, &t)) {
            Some(t) => {
                if let Ok(mut all) = known().write() {
                    all.push((t.leak(), From::Kept));
                }
            }
            None => {
                load();
            }
        }
    }
    find().unwrap_or(&THEMES[0])
}

#[cfg(test)]
mod tests {
    use super::*;

    const DRACULA: &str = "palette = 0=#21222c\npalette = 1=#ff5555\npalette = 2=#50fa7b\npalette = 3=#f1fa8c\npalette = 4=#bd93f9\npalette = 5=#ff79c6\npalette = 6=#8be9fd\npalette = 7=#f8f8f2\npalette = 8=#6272a4\npalette = 9=#ff6e6e\npalette = 10=#69ff94\npalette = 11=#ffffa5\npalette = 12=#d6acff\npalette = 13=#ff92df\npalette = 14=#a4ffff\npalette = 15=#ffffff\nbackground = #282a36\nforeground = #f8f8f2\ncursor-color = #f8f8f2\nselection-background = #44475a\n";

    #[test]
    fn a_ghostty_theme_is_read_and_written_the_same() {
        let t = read("Dracula", DRACULA).unwrap().leak();
        assert_eq!((t.bg, t.ansi[4], t.selection, t.dark), (0x282A36, 0xBD93F9, 0x44475A, true));
        assert_eq!(written(t), DRACULA);
        // Not one: a color missing, a name that is a path.
        assert!(read("Half", &DRACULA.replace("palette = 7=#f8f8f2\n", "")).is_none());
        assert!(read("../x", DRACULA).is_none() && read(".hidden", DRACULA).is_none());
    }

    #[test]
    fn a_tar_s_files_are_had_by_their_last_names() {
        let mut tar = vec![0u8; 512];
        let name = b"ghostty/../../My Theme";
        tar[..name.len()].copy_from_slice(name);
        let size = format!("{:011o}", DRACULA.len());
        tar[124..135].copy_from_slice(size.as_bytes());
        tar[156] = b'0';
        tar.extend_from_slice(DRACULA.as_bytes());
        tar.resize(tar.len().div_ceil(512) * 512 + 1024, 0);
        let files = untar(&tar);
        assert_eq!(files.len(), 1);
        assert_eq!((files[0].0.as_str(), files[0].1), ("My Theme", DRACULA.as_bytes()));
        // Cut short: what is whole, no more.
        assert!(untar(&tar[..600]).is_empty());
    }

    #[test]
    fn the_old_names_are_the_defaults() {
        assert_eq!(by_name("Dark 2026").name, "Default");
        assert_eq!(by_name("light 2026").name, "Default Light");
        assert_eq!(by_name("Nord").name, "Nord");
        assert_eq!(by_name("no such theme").name, "Default");
    }
}
