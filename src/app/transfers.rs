//! Files sent from one machine to another ("jot: send to, and machines"
//! canvas, boards 1 to 4): sent to keep (Send to), saved in the other
//! machine's Downloads folder (config.toml's downloads, ~/Downloads when not
//! said); dropped on a pane, in its drop folder (drop-folder,
//! ~/.cache/jot/drop: jot's own, not Downloads, kept over a restart), a name already
//! there kept and the new one named name-2.ext. The bytes go with rsync
//! over ssh, as jot's own connection goes (scp where rsync is missing, and
//! from one other machine to another); nothing of it on jot's session
//! protocol. While one goes, the title bar says so beside the bell (↑
//! sending, ↓ coming in, how far along); a click lists them.

use super::*;
use std::io::{Read, Write};
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex};

/// Where a file is: a machine (none: this computer) and its path there.
#[derive(Clone, Debug)]
pub(super) struct Spot {
    pub host: Option<String>,
    pub path: String,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum XState {
    Going,
    Done,
    Failed(String),
    Stopped,
}

#[derive(Clone, Debug)]
pub(super) struct Transfer {
    pub id: u64,
    pub name: String,
    /// The other machine, as jot shows it.
    pub peer: String,
    /// Coming in to this computer (↓), else going out (↑).
    pub down: bool,
    pub src: Spot,
    pub dst_host: Option<String>,
    /// The path it has where it went, once known.
    pub dest: String,
    pub bytes: u64,
    pub total: u64,
    pub pct: Option<u8>,
    /// Time left, as rsync says it.
    pub left: String,
    pub state: XState,
    pub pid: i32,
    /// A pane its path is pasted at when it is all there (a path dragged
    /// onto a pane, a file dropped on one).
    pub paste: Option<PaneId>,
    pub pasted: bool,
    /// Its path typed at the pane already, while it comes, under a ghost
    /// chip (ghost.rs): not pasted again when it is all there.
    pub typed: bool,
    /// Fetched for Copy file: on the clipboard, as a file, once it is here.
    pub clip: bool,
    pub ended: Option<Instant>,
}

/// The transfers this window started, shared with the threads that run
/// them; `gen` counts changes, so the window knows when to draw again.
#[derive(Default)]
pub(super) struct Transfers {
    pub list: Arc<Mutex<Vec<Transfer>>>,
    pub gen: Arc<AtomicU64>,
    pub seen: u64,
    pub next: u64,
    /// The list open, under the title bar's button.
    pub open: bool,
    pub hits: Vec<(Rect, XHit)>,
    pub lit: Option<XHit>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum XHit {
    Stop(u64),
    Open(u64),
    Folder(u64),
    Copy(u64),
    Again(u64),
    Panel,
}

/// A size, short: 182 KB, 41 MB, 1.2 GB.
pub(super) fn size(b: u64) -> String {
    let f = b as f64;
    if b < 1024 {
        format!("{b} B")
    } else if f < 1024.0 * 1024.0 {
        format!("{:.0} KB", f / 1024.0)
    } else if f < 1024.0 * 1024.0 * 1024.0 {
        let m = f / 1024.0 / 1024.0;
        if m < 10.0 { format!("{m:.1} MB") } else { format!("{m:.0} MB") }
    } else {
        format!("{:.1} GB", f / 1024.0 / 1024.0 / 1024.0)
    }
}

/// One of rsync's --info=progress2 lines: bytes so far, percent, time left.
pub(super) fn progress_line(line: &str) -> Option<(u64, u8, String)> {
    let f: Vec<&str> = line.split_whitespace().collect();
    let bytes: u64 = f.first()?.replace(',', "").parse().ok()?;
    let pct: u8 = f.get(1)?.strip_suffix('%')?.parse().ok()?;
    let left = f.get(3).filter(|t| t.contains(':')).map(|t| t.to_string()).unwrap_or_default();
    Some((bytes, pct.min(100), left))
}

/// "0:00:12" as "12 s left", "0:03:05" as "3 min left".
fn left_words(t: &str) -> String {
    let p: Vec<u64> = t.split(':').filter_map(|x| x.parse().ok()).collect();
    let s = match p.as_slice() {
        [h, m, s] => h * 3600 + m * 60 + s,
        [m, s] => m * 60 + s,
        _ => return String::new(),
    };
    match s {
        0 => String::new(),
        1..=59 => format!("{s} s left"),
        60..=3599 => format!("{} min left", s / 60),
        _ => format!("{} h left", s / 3600),
    }
}

/// A name `dir` has no file of yet: `name`, else name-2.ext, name-3.ext…
pub(super) fn free_name(name: &str, taken: impl Fn(&str) -> bool) -> String {
    if !taken(name) {
        return name.to_string();
    }
    let (stem, ext) = match name.rfind('.').filter(|i| *i > 0) {
        Some(i) => (&name[..i], &name[i..]),
        None => (name, ""),
    };
    (2..).map(|n| format!("{stem}-{n}{ext}")).find(|n| !taken(n)).unwrap()
}

fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// The ssh options jot's own connection uses: no prompts.
const SSH: &[&str] = &["-o", "BatchMode=yes", "-o", "ConnectTimeout=10"];

/// The folder made and a free name in it found, on `host` (none: here):
/// the full path the file will have there.
fn place(host: Option<&str>, dir: &str, name: &str) -> Result<String, String> {
    match host {
        None => {
            let dir = persist::expand(dir);
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let n = free_name(name, |n| dir.join(n).exists());
            Ok(dir.join(n).display().to_string())
        }
        Some(h) => {
            // A shell there makes the folder and finds the name, the script
            // on its input, whatever the login shell is.
            let d = match dir.strip_prefix("~/") {
                Some(rest) => format!("\"$HOME\"/{}", quote(rest)),
                None if dir == "~" => "\"$HOME\"".to_string(),
                None => quote(dir),
            };
            let (stem, ext) = match name.rfind('.').filter(|i| *i > 0) {
                Some(i) => (&name[..i], &name[i..]),
                None => (name, ""),
            };
            let script = format!(
                "d={d}; mkdir -p \"$d\" || exit 3; b={b}; e={e}; p=\"$d/$b$e\"; i=2; while [ -e \"$p\" ]; do p=\"$d/$b-$i$e\"; i=$((i+1)); done; printf '%s' \"$p\"\n",
                b = quote(stem),
                e = quote(ext)
            );
            let mut child = std::process::Command::new("ssh").args(SSH).arg(h).arg("sh -s").stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().map_err(|e| e.to_string())?;
            if let Some(mut i) = child.stdin.take() {
                let _ = i.write_all(script.as_bytes());
            }
            let out = child.wait_with_output().map_err(|e| e.to_string())?;
            let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if out.status.success() && !path.is_empty() {
                Ok(path)
            } else {
                Err(last_line(&String::from_utf8_lossy(&out.stderr)))
            }
        }
    }
}

/// A file's size and a fingerprint of what is in it, quick at any size: the
/// whole of a small file, else its size and 64 KB from its start, middle
/// and end (as imohash does), through md5sum. A folder's: the size of all
/// its files, and the md5 of its listing (each name, kind, size and time),
/// read without reading the files. Run by sh where it is, its path as $1;
/// says F or D, the size, the md5.
const FINGERPRINT: &str = concat!(
    "f=$1; if [ -d \"$f\" ]; then cd \"$f\" || exit 3; ",
    "s=$(find . -type f -printf \"%s\\n\" | awk \"{t+=\\$1} END {printf \\\"%d\\\", t}\"); ",
    "h=$(find . -printf \"%P %y %s %T@\\n\" | LC_ALL=C sort | md5sum); echo \"D $s ${h%% *}\"; exit; fi; ",
    "s=$(wc -c < \"$f\") || exit 3; s=$((s+0)); if [ $s -le 196608 ]; then h=$(md5sum < \"$f\"); ",
    "else h=$({ echo $s; head -c 65536 \"$f\"; dd if=\"$f\" bs=65536 skip=$((s/131072)) count=1 2>/dev/null; tail -c 65536 \"$f\"; } | md5sum); fi; ",
    "echo \"F $s ${h%% *}\""
);

/// What a fingerprint says of a file or a folder.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Print {
    pub folder: bool,
    pub size: u64,
    pub hash: String,
}

/// Size and fingerprint of `path` on `host` (none: here).
fn fingerprint(host: Option<&str>, path: &str) -> Option<Print> {
    use std::process::{Command, Stdio};
    let out = match host {
        None => Command::new("sh").arg("-c").arg(FINGERPRINT).arg("sh").arg(persist::expand(path)).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?,
        Some(h) => {
            // ~/ is its home there: the path without it is from there.
            let p = path.strip_prefix("~/").unwrap_or(path);
            let mut child = Command::new("ssh").args(SSH).arg(h).arg(format!("sh -s {}", quote(p))).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
            if let Some(mut i) = child.stdin.take() {
                let _ = i.write_all(format!("set -- {}\n{FINGERPRINT}\n", quote(p)).as_bytes());
            }
            child.wait_with_output().ok()?
        }
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let mut w = text.split_whitespace();
    let (kind, size, hash) = (w.next()?, w.next()?, w.next()?);
    let ok = out.status.success() && matches!(kind, "F" | "D") && hash.len() == 32 && hash.chars().all(|c| c.is_ascii_hexdigit());
    ok.then(|| Some(Print { folder: kind == "D", size: size.parse().ok()?, hash: hash.to_string() }))?
}

/// Up to `max` bytes of a file on `host`, read there (a path from ~/ is
/// from its home).
pub(super) fn read_far(host: &str, path: &str, max: usize) -> Result<Vec<u8>, String> {
    let p = path.strip_prefix("~/").unwrap_or(path);
    let out = std::process::Command::new("ssh").args(SSH).arg(host).arg(format!("head -c {max} {}", quote(p))).stdin(std::process::Stdio::null()).output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(out.stdout)
    } else {
        Err(last_line(&String::from_utf8_lossy(&out.stderr)))
    }
}

/// A dropped file's name in its drop folder: its own, with ten of its
/// fingerprint's digits (bar-3f9a1c2b7e.txt), so two files of one name
/// never meet, and one dropped again is the one already there.
pub(super) fn with_print(name: &str, hash: &str) -> String {
    let id = &hash[..hash.len().min(10)];
    match name.rfind('.').filter(|i| *i > 0) {
        Some(i) => format!("{}-{id}{}", &name[..i], &name[i..]),
        None => format!("{name}-{id}"),
    }
}

/// The folder made and the path `name` has in it, on `host` (none: here),
/// and the size of what is at that path already, if anything.
fn place_exact(host: Option<&str>, dir: &str, name: &str) -> Result<(String, Option<u64>), String> {
    match host {
        None => {
            let dir = persist::expand(dir);
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let p = dir.join(name);
            let have = std::fs::metadata(&p).ok().filter(|m| m.is_file()).map(|m| m.len());
            Ok((p.display().to_string(), have))
        }
        Some(h) => {
            let d = match dir.strip_prefix("~/") {
                Some(rest) => format!("\"$HOME\"/{}", quote(rest)),
                None if dir == "~" => "\"$HOME\"".to_string(),
                None => quote(dir),
            };
            let script = format!("d={d}; mkdir -p \"$d\" || exit 3; p=\"$d\"/{n}; if [ -f \"$p\" ]; then s=$(wc -c < \"$p\"); echo $((s+0)); else echo -; fi; printf '%s' \"$p\"\n", n = quote(name));
            let mut child = std::process::Command::new("ssh").args(SSH).arg(h).arg("sh -s").stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().map_err(|e| e.to_string())?;
            if let Some(mut i) = child.stdin.take() {
                let _ = i.write_all(script.as_bytes());
            }
            let out = child.wait_with_output().map_err(|e| e.to_string())?;
            let text = String::from_utf8_lossy(&out.stdout).to_string();
            match (out.status.success(), text.split_once('\n')) {
                (true, Some((have, path))) if !path.trim().is_empty() => Ok((path.trim().to_string(), have.trim().parse().ok())),
                _ => Err(last_line(&String::from_utf8_lossy(&out.stderr))),
            }
        }
    }
}

fn last_line(s: &str) -> String {
    s.lines().map(str::trim).filter(|l| !l.is_empty()).last().unwrap_or("it did not say why").to_string()
}

fn at(host: Option<&str>, path: &str) -> String {
    match host {
        Some(h) => format!("{h}:{path}"),
        None => path.to_string(),
    }
}

/// Runs one transfer, telling `list` how it goes.
fn run(id: u64, src: Spot, dst_host: Option<String>, dst_dir: String, name: String, drop: bool, list: Arc<Mutex<Vec<Transfer>>>, gen: Arc<AtomicU64>, wake: winit::event_loop::EventLoopProxy<()>) {
    let tell = |f: &dyn Fn(&mut Transfer)| {
        if let Ok(mut l) = list.lock() {
            if let Some(t) = l.iter_mut().find(|t| t.id == id) {
                f(t);
            }
        }
        gen.fetch_add(1, Ordering::Relaxed);
        let _ = wake.send_event(());
    };
    let fail = |why: String| tell(&|t: &mut Transfer| {
        if t.state == XState::Going {
            t.state = XState::Failed(why.clone());
        }
        t.ended = Some(Instant::now());
    });
    let peer_host = dst_host.clone().or(src.host.clone()).unwrap_or_default();
    // Dropped on a pane: named by what is in it (bar-3f9a1c2b7e.txt), and
    // not sent again when that file is there already, all of it.
    // A folder: sent whole, as one stream (rsync -rlpt, which on a second drop
    // sends only what is not there yet).
    let printed = if drop { fingerprint(src.host.as_deref(), &src.path) } else { None };
    let folder = printed.as_ref().is_some_and(|p| p.folder);
    let (dest, total) = match &printed {
        Some(Print { size, hash, folder }) => match place_exact(dst_host.as_deref(), &dst_dir, &if *folder { format!("{name}-{}", &hash[..10]) } else { with_print(&name, hash) }) {
            Ok((p, have)) if !folder && have == Some(*size) => {
                return tell(&|t: &mut Transfer| {
                    t.dest = p.clone();
                    t.total = *size;
                    t.bytes = *size;
                    t.pct = Some(100);
                    t.state = XState::Done;
                    t.ended = Some(Instant::now());
                });
            }
            Ok((p, _)) => (p, Some(*size)),
            Err(why) => return fail(format!("Can't connect to {peer_host}: {why}")),
        },
        None => {
            let dest = match place(dst_host.as_deref(), &dst_dir, &name) {
                Ok(p) => p,
                Err(why) => return fail(format!("Can't connect to {peer_host}: {why}")),
            };
            // Its size, for "12 MB of 57 MB": here, or asked of its machine.
            let total = match src.host.as_deref() {
                None => std::fs::metadata(persist::expand(&src.path)).map(|m| m.len()).ok(),
                Some(h) => {
                    let p = src.path.strip_prefix("~/").unwrap_or(&src.path);
                    std::process::Command::new("ssh").args(SSH).arg(h).arg(format!("stat -c %s {}", quote(p))).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).output().ok().and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse().ok())
                }
            };
            (dest, total)
        }
    };
    if let Some(n) = total {
        tell(&|t: &mut Transfer| t.total = n);
    }
    let d = dest.clone();
    tell(&|t: &mut Transfer| t.dest = d.clone());
    // From one other machine to another: through here, with scp, no
    // progress; else rsync, then scp if rsync is missing at either end.
    let both_away = src.host.is_some() && dst_host.is_some();
    let mut tries: Vec<Vec<String>> = Vec::new();
    let ssh = format!("ssh {}", SSH.join(" "));
    // On another machine, ~/ is its home: there, a path without it is one.
    let src_path = if src.host.is_some() { src.path.strip_prefix("~/").unwrap_or(&src.path).to_string() } else { persist::expand(&src.path).display().to_string() };
    let (from, to) = (at(src.host.as_deref(), &src_path), at(dst_host.as_deref(), &dest));
    if !both_away {
        // A folder's contents into its folder there (the slashes), its files
        // as they are: links, permissions, times (-rlpt; not owners, which
        // a copy has no use for). A file keeps its permissions and its
        // time too, so it sorts where it did (ls -t).
        let mut argv: Vec<String> = vec!["rsync".into(), "-s".into(), "--info=progress2".into()];
        argv.push(if folder { "-rlpt" } else { "-pt" }.into());
        argv.extend(["-e".into(), ssh.clone()]);
        if folder {
            argv.extend([format!("{}/", from.trim_end_matches('/')), format!("{}/", to.trim_end_matches('/'))]);
        } else {
            argv.extend([from.clone(), to.clone()]);
        }
        tries.push(argv);
    }
    let mut scp: Vec<String> = vec!["scp".into()];
    if both_away {
        scp.push("-3".into());
    }
    if folder {
        scp.push("-r".into());
    }
    // Times kept, as rsync's -t.
    scp.push("-p".into());
    scp.extend(SSH.iter().map(|s| s.to_string()));
    scp.push(from);
    scp.push(to);
    tries.push(scp);
    let mut why = String::new();
    for argv in tries {
        let child = std::process::Command::new(&argv[0]).args(&argv[1..]).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn();
        let Ok(mut child) = child else {
            why = format!("{} is not installed", argv[0]);
            continue;
        };
        let pid = child.id() as i32;
        tell(&|t: &mut Transfer| t.pid = pid);
        let err = child.stderr.take();
        let err_text = std::thread::spawn(move || {
            let mut s = String::new();
            if let Some(mut e) = err {
                let _ = e.read_to_string(&mut s);
            }
            s
        });
        if let Some(mut out) = child.stdout.take() {
            let (mut buf, mut line) = ([0u8; 4096], Vec::new());
            let mut last = Instant::now() - Duration::from_secs(1);
            while let Ok(n) = out.read(&mut buf) {
                if n == 0 {
                    break;
                }
                for &b in &buf[..n] {
                    if b == b'\r' || b == b'\n' {
                        if let Some((bytes, pct, left)) = progress_line(&String::from_utf8_lossy(&line)) {
                            if last.elapsed() >= Duration::from_millis(150) || pct == 100 {
                                last = Instant::now();
                                let words = left_words(&left);
                                tell(&|t: &mut Transfer| {
                                    t.bytes = bytes;
                                    t.pct = Some(pct);
                                    if pct > 0 && t.total == 0 {
                                        t.total = bytes * 100 / pct as u64;
                                    }
                                    t.left = words.clone();
                                });
                            }
                        }
                        line.clear();
                    } else {
                        line.push(b);
                    }
                }
            }
        }
        let status = child.wait();
        let stderr = err_text.join().unwrap_or_default();
        let stopped = list.lock().ok().and_then(|l| l.iter().find(|t| t.id == id).map(|t| t.state == XState::Stopped)).unwrap_or(false);
        if stopped {
            return tell(&|t: &mut Transfer| t.ended = Some(Instant::now()));
        }
        match status {
            Ok(s) if s.success() => {
                return tell(&|t: &mut Transfer| {
                    t.state = XState::Done;
                    t.pct = Some(100);
                    t.bytes = t.total.max(t.bytes);
                    t.ended = Some(Instant::now());
                });
            }
            Ok(s) => {
                why = last_line(&stderr);
                // rsync missing at the far end, or here: scp next.
                let missing = s.code() == Some(127) || stderr.contains("rsync: not found") || stderr.contains("rsync: command not found") || stderr.contains("connection unexpectedly closed");
                if argv[0] == "rsync" && missing {
                    continue;
                }
                break;
            }
            Err(e) => {
                why = e.to_string();
                break;
            }
        }
    }
    fail(why);
}

impl App {
    /// Sends `path` (on machine `from`) to machine `to`'s Downloads folder;
    /// with `paste`, its path is pasted at that pane when it is all there.
    pub(super) fn send_file(&mut self, from: usize, path: &str, to: usize, paste: Option<PaneId>) {
        self.send_inner(from, path, to, paste, false);
    }

    /// Copy file of a file on machine `from`: fetched into this computer's
    /// drop folder, then on the clipboard; jot's paste meanwhile waits for
    /// it (paste_when_fetched).
    pub(super) fn fetch_to_copy(&mut self, from: usize, path: &str) {
        let id = self.send_inner(from, path, 0, None, true);
        self.copied_file = None;
        self.pending_copy = Some(id);
    }

    /// jot's paste in pane `on` while Copy file's transfer `id` is on its
    /// way: its path typed there once it has all come. False when it is
    /// not on its way (done, failed, gone): the clipboard is pasted.
    pub(super) fn paste_when_fetched(&mut self, id: u64, on: PaneId) -> bool {
        let Ok(mut l) = self.transfers.list.lock() else { return false };
        let Some(t) = l.iter_mut().find(|t| t.id == id && t.state == XState::Going) else { return false };
        t.paste = Some(on);
        drop(l);
        self.transfers.gen.fetch_add(1, Ordering::Relaxed);
        self.full = true;
        self.redraw();
        true
    }

    fn send_inner(&mut self, from: usize, path: &str, to: usize, paste: Option<PaneId>, clip: bool) -> u64 {
        let host = |k: usize| self.machines.get(k).and_then(|m| m.host.clone());
        let name = path.trim_end_matches('/').rsplit('/').next().unwrap_or(path).to_string();
        let src = Spot { host: host(from), path: path.to_string() };
        let dst_host = host(to);
        // Dropped on a pane (its path typed there once it is all there): the
        // machine's drop folder; sent to keep (Send to): its Downloads.
        let dst_dir = if paste.is_some() || clip { self.drop_folder_of(to) } else { self.downloads_of(to) };
        let peer = if to == 0 { self.machine_name(from) } else { self.machine_name(to) };
        self.transfers.next += 1;
        let id = self.transfers.next;
        let t = Transfer { id, name: name.clone(), peer, down: to == 0, src: src.clone(), dst_host: dst_host.clone(), dest: String::new(), bytes: 0, total: 0, pct: None, left: String::new(), state: XState::Going, pid: 0, paste, pasted: false, typed: false, clip, ended: None };
        if let Ok(mut l) = self.transfers.list.lock() {
            l.push(t);
        }
        let (list, gen, wake) = (self.transfers.list.clone(), self.transfers.gen.clone(), self.proxy.clone());
        let drop = paste.is_some() || clip;
        std::thread::spawn(move || run(id, src, dst_host, dst_dir, name, drop, list, gen, wake));
        self.full = true;
        self.redraw();
        id
    }

    /// What changed in the transfers, taken in: the title bar drawn again,
    /// the path of one all there pasted where it was dropped.
    pub(super) fn transfers_tick(&mut self) {
        let gen = self.transfers.gen.load(Ordering::Relaxed);
        if gen == self.transfers.seen {
            return;
        }
        self.transfers.seen = gen;
        let mut paste: Vec<(PaneId, String)> = Vec::new();
        let mut waiting: Vec<PaneId> = Vec::new();
        let mut clipped: Option<(u64, String)> = None;
        let mut gave_up = false;
        // Its name where it lands known while it comes: typed now, under a
        // ghost chip, at a pane on its prompt (in vim: when all there).
        let mut ghost: Vec<(u64, PaneId, String)> = Vec::new();
        let (mut done, mut failed): (Vec<u64>, Vec<u64>) = (Vec::new(), Vec::new());
        if let Ok(mut l) = self.transfers.list.lock() {
            for t in l.iter_mut() {
                if let Some(id) = t.paste {
                    waiting.push(id);
                    if t.state == XState::Going && !t.typed && !t.dest.is_empty() && self.panes.get(&id).is_some_and(|p| !p.term.alt_screen()) {
                        t.typed = true;
                        ghost.push((t.id, id, t.dest.clone()));
                    }
                }
                match t.state {
                    XState::Done => done.push(t.id),
                    XState::Failed(_) | XState::Stopped => failed.push(t.id),
                    _ => {}
                }
                if t.state == XState::Done && !t.pasted {
                    if let Some(id) = t.paste.filter(|_| !t.typed) {
                        paste.push((id, t.dest.clone()));
                    }
                    if t.clip {
                        clipped = Some((t.id, t.dest.clone()));
                    }
                    t.pasted = true;
                }
                if t.clip && matches!(t.state, XState::Failed(_) | XState::Stopped) && self.pending_copy == Some(t.id) {
                    gave_up = true;
                }
            }
        }
        // Copy file's, all here: the file on the clipboard, if nothing else
        // was copied since.
        if let Some((id, dest)) = clipped.filter(|(id, _)| self.pending_copy == Some(*id)) {
            let _ = id;
            self.copy_file_here(std::path::PathBuf::from(dest));
        }
        if gave_up {
            self.pending_copy = None;
        }
        for (t, on, dest) in ghost {
            self.type_ghost(t, on, &dest);
        }
        if !self.ghosts.list.is_empty() {
            self.ghosts_tick(&done, &failed);
        }
        // All of it there: its path pasted where it was dropped, not sent.
        for (id, path) in paste {
            if let Some(p) = self.panes.get(&id) {
                // A space before it when a word is right there (a path dropped
                // just before), as Insert does: by what the screen has just
                // before the cursor (a path pasted is not in the line jot
                // follows key by key, nor is another machine's).
                let joined = {
                    let (x, row) = p.term.cursor_now();
                    let mut chars = Vec::new();
                    p.term.screen_row_chars(row, p.cols, &mut chars);
                    x > 0 && chars.get(x as usize - 1).is_some_and(|c| !c.is_whitespace() && *c != '\0')
                };
                let word = shell_word(&path);
                p.pty.write(&p.term.encode_paste(&if joined { format!(" {word}") } else { word }));
            }
        }
        // The headers of the panes waiting for one, and the title bar and
        // the list (drawn as their words change), drawn again.
        for id in waiting {
            if let Some(p) = self.panes.get_mut(&id) {
                p.full = true;
            }
        }
        if self.transfers.open {
            self.full = true;
        }
        self.redraw();
    }

    /// The title bar's word on the transfers: ↑ or ↓, how far along, and
    /// how many, while any goes; for a while after the last ends, its arrow
    /// and an icon, done or failed (an icon, never a letter).
    pub(super) fn transfers_said(&self) -> Option<(String, Option<char>)> {
        let l = self.transfers.list.lock().ok()?;
        let going: Vec<&Transfer> = l.iter().filter(|t| t.state == XState::Going).collect();
        if !going.is_empty() {
            let arrow = if going.iter().all(|t| t.down) { "↓" } else { "↑" };
            let (b, tot): (u64, u64) = going.iter().fold((0, 0), |(b, tot), t| (b + t.bytes, tot + t.total));
            let pct = if tot > 0 { format!(" {}%", (b * 100 / tot).min(100)) } else { String::new() };
            let n = if going.len() > 1 { format!(" · {}", going.len()) } else { String::new() };
            return Some((format!("{arrow}{pct}{n}"), None));
        }
        let last = l.iter().filter(|t| t.ended.is_some_and(|e| e.elapsed() < Duration::from_secs(180))).max_by_key(|t| t.ended)?;
        Some(match last.state {
            XState::Done => ((if last.down { "↓" } else { "↑" }).to_string(), Some(crate::canvas::icons::CHECK)),
            _ => ((if last.down { "↓" } else { "↑" }).to_string(), Some(crate::canvas::icons::DANGER)),
        })
    }

    /// A row of the list clicked.
    pub(super) fn transfers_do(&mut self, hit: XHit) {
        let get = |id: u64| self.transfers.list.lock().ok().and_then(|l| l.iter().find(|t| t.id == id).cloned());
        match hit {
            XHit::Stop(id) => {
                if let Ok(mut l) = self.transfers.list.lock() {
                    if let Some(t) = l.iter_mut().find(|t| t.id == id && t.state == XState::Going) {
                        t.state = XState::Stopped;
                        t.ended = Some(Instant::now());
                        if t.pid > 0 {
                            unsafe { libc::kill(t.pid, libc::SIGTERM) };
                        }
                    }
                }
            }
            XHit::Open(id) => {
                if let Some(t) = get(id) {
                    let _ = std::process::Command::new("xdg-open").arg(&t.dest).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn();
                }
            }
            XHit::Folder(id) => {
                if let Some(t) = get(id) {
                    let dir = t.dest.rsplit_once('/').map(|(d, _)| d.to_string()).unwrap_or_default();
                    match t.dst_host {
                        None => {
                            let _ = std::process::Command::new("xdg-open").arg(&dir).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn();
                        }
                        // On another machine: a pane there, in that folder.
                        Some(h) => {
                            self.transfers.open = false;
                            self.split_with(Dir::Across, Start { cmd: String::new(), cwd: std::path::PathBuf::from(dir), pane: None, host: Some(h), key: None });
                        }
                    }
                }
            }
            XHit::Copy(id) => {
                if let Some(t) = get(id) {
                    self.clip_set(t.dest, false);
                }
            }
            XHit::Again(id) => {
                if let Some(t) = get(id) {
                    if let Ok(mut l) = self.transfers.list.lock() {
                        l.retain(|x| x.id != id);
                    }
                    let k = |h: &Option<String>| h.as_ref().and_then(|h| self.machines.iter().position(|m| m.host.as_ref() == Some(h))).unwrap_or(0);
                    let (from, to) = (k(&t.src.host), k(&t.dst_host));
                    let id = self.send_inner(from, &t.src.path, to, t.paste, t.clip);
                    if t.clip {
                        self.pending_copy = Some(id);
                    }
                }
            }
            XHit::Panel => {}
        }
        self.transfers.gen.fetch_add(1, Ordering::Relaxed);
        self.full = true;
        self.redraw();
    }

    /// The list, under the title bar's button: newest first; one going, its
    /// name, where to, how far, Stop, a thin bar; one done, where it is,
    /// Open, Show in folder, Copy path; one that failed, why, Try again.
    pub(super) fn draw_transfers(&mut self) {
        self.transfers.hits.clear();
        if !self.transfers.open {
            return;
        }
        let Some(anchor) = self.title.hits.iter().find(|(_, h)| *h == super::titlebar::TitleHit::Transfers).map(|(r, _)| *r) else {
            self.transfers.open = false;
            return;
        };
        let list: Vec<Transfer> = self.transfers.list.lock().map(|l| l.iter().rev().cloned().collect()).unwrap_or_default();
        if list.is_empty() {
            return;
        }
        let c = self.cur_theme.chrome();
        let scale = self.scale;
        let px = |v: f32| (v * scale).round() as i32;
        let (uh, sh) = (self.fonts.ui.height, self.fonts.small.height);
        let w = px(440.0);
        let pad = px(10.0);
        let bh = sh + px(10.0);
        let row_h = pad + uh + px(8.0) + bh + pad;
        let shown = list.len().min(6);
        let h = px(6.0) * 2 + row_h * shown as i32;
        let x = (anchor.x + anchor.w - w).max(px(8.0));
        let panel = Rect { x, y: anchor.y + anchor.h + px(6.0), w, h };
        self.float_save(Rect { x: panel.x - px(2.0), y: panel.y - px(2.0), w: panel.w + px(4.0), h: panel.h + px(4.0) });
        self.canvas.panel(panel, px(10.0), c.panel, c.edge);
        let lit = self.transfers.lit;
        let mut hits = vec![(panel, XHit::Panel)];
        let lift = if self.cur_theme.dark { 0xFFFFFF } else { 0x000000 };
        let mut y = panel.y + px(6.0);
        for t in list.iter().take(shown) {
            let row = Rect { x: panel.x + px(6.0), y, w: panel.w - px(12.0), h: row_h };
            if t.state == XState::Going {
                self.canvas.round_fill(row, px(8.0), lift, 10);
            }
            let ty = row.y + pad;
            let lx = row.x + pad;
            let mut cx = match t.state {
                XState::Going => self.canvas.text(&mut self.fonts.ui, if t.down { "↓" } else { "↑" }, lx as f32, ty, c.dim, row),
                _ => {
                    let s = px(13.0);
                    self.canvas.icon_in(if t.state == XState::Done { crate::canvas::icons::CHECK } else { crate::canvas::icons::DANGER }, Rect { x: lx, y: ty + (self.fonts.ui.height - s) / 2, w: s, h: s }, s, c.dim);
                    lx + s
                }
            } + px(8.0);
            let towards = if t.down { format!("from {}", t.peer) } else { format!("to {}", t.peer) };
            // Right of the first line: how far, or how big and when.
            let right_words = match &t.state {
                XState::Going if t.total > 0 => format!("{} of {}{}", size(t.bytes), size(t.total), if t.left.is_empty() { String::new() } else { format!(" · {}", t.left) }),
                XState::Going => t.pct.map(|p| format!("{p}%")).unwrap_or_default(),
                XState::Done => format!("{} · {} ago", size(t.total.max(t.bytes)), super::commands::human(t.ended.map(|e| e.elapsed()).unwrap_or_default())),
                XState::Stopped => "stopped".into(),
                XState::Failed(_) => "failed".into(),
            };
            let mut rx = row.x + row.w - pad;
            let button = |app: &mut App, hits: &mut Vec<(Rect, XHit)>, rx: &mut i32, y: i32, label: &str, hit: XHit| {
                let bw = app.fonts.small.width(label) + px(18.0);
                let r = Rect { x: *rx - bw, y, w: bw, h: bh };
                app.canvas.round_fill(r, px(6.0), lift, if lit == Some(hit) { 40 } else { 20 });
                app.canvas.text(&mut app.fonts.small, label, (r.x + px(9.0)) as f32, y + (bh - sh) / 2, c.text, r);
                hits.push((r, hit));
                *rx = r.x - px(6.0);
            };
            if t.state == XState::Going {
                button(self, &mut hits, &mut rx, ty + (uh - bh) / 2, "Stop", XHit::Stop(t.id));
            }
            let rw = self.fonts.small.width(&right_words);
            self.canvas.text(&mut self.fonts.small, &right_words, (rx - rw) as f32, ty + (uh - sh) / 2, c.dim, row);
            let name_room = rx - rw - px(12.0) - cx - self.fonts.ui.width(&towards) - px(8.0);
            cx = self.canvas.text_fit(&mut self.fonts.ui, &t.name, cx, ty, name_room.max(px(40.0)), c.text, row) + px(8.0);
            self.canvas.text(&mut self.fonts.ui, &towards, cx as f32, ty, c.dim, row);
            // The second line.
            let ly = ty + uh + px(8.0);
            match &t.state {
                XState::Going => {
                    let track = Rect { x: lx, y: ly + bh / 2 - px(1.0), w: row.w - 2 * pad, h: px(2.0).max(2) };
                    self.canvas.fill(track, mix(c.panel, c.text, 30));
                    let pct = t.pct.unwrap_or(0) as i32;
                    self.canvas.fill(Rect { w: track.w * pct / 100, ..track }, c.dim);
                }
                XState::Done => {
                    let mut bx = row.x + row.w - pad;
                    button(self, &mut hits, &mut bx, ly, "Copy path", XHit::Copy(t.id));
                    button(self, &mut hits, &mut bx, ly, "Show in folder", XHit::Folder(t.id));
                    if t.dst_host.is_none() {
                        button(self, &mut hits, &mut bx, ly, "Open", XHit::Open(t.id));
                    }
                    self.canvas.text_fit(&mut self.fonts.small, &persist::shorten(std::path::Path::new(&t.dest)), lx, ly + (bh - sh) / 2, bx - lx - px(8.0), c.dim, row);
                }
                XState::Failed(why) => {
                    let mut bx = row.x + row.w - pad;
                    button(self, &mut hits, &mut bx, ly, "Try again", XHit::Again(t.id));
                    self.canvas.text_fit(&mut self.fonts.small, why, lx, ly + (bh - sh) / 2, bx - lx - px(8.0), c.dim, row);
                }
                XState::Stopped => {
                    let mut bx = row.x + row.w - pad;
                    button(self, &mut hits, &mut bx, ly, "Try again", XHit::Again(t.id));
                }
            }
            y += row_h;
        }
        self.damage.push(panel);
        self.transfers.hits = hits;
    }

    /// A click while the list is open: its, or it closes.
    pub(super) fn transfers_click(&mut self) -> bool {
        if !self.transfers.open {
            return false;
        }
        let (x, y) = self.pointer;
        let hit = self.transfers.hits.iter().rev().find(|(r, _)| r.contains(x, y)).map(|(_, h)| *h);
        match hit {
            Some(XHit::Panel) => true,
            Some(h) => {
                self.transfers_do(h);
                true
            }
            None => {
                self.transfers.open = false;
                self.full = true;
                self.redraw();
                // On the button: it was that click that closed it.
                self.title.hits.iter().any(|(r, h)| *h == super::titlebar::TitleHit::Transfers && r.contains(x, y))
            }
        }
    }

    pub(super) fn transfers_hover(&mut self, x: i32, y: i32) -> bool {
        if !self.transfers.open {
            return false;
        }
        let hit = self.transfers.hits.iter().rev().find(|(r, _)| r.contains(x, y)).map(|(_, h)| *h);
        let lit = hit.filter(|h| *h != XHit::Panel);
        if lit != self.transfers.lit {
            self.transfers.lit = lit;
            self.full = true;
            self.redraw();
        }
        if let Some(w) = &self.window {
            w.set_cursor(CursorIcon::Default);
        }
        hit.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rsync_progress_is_read() {
        assert_eq!(progress_line("     43,253,760  45%   12.34MB/s    0:00:04  "), Some((43253760, 45, "0:00:04".into())));
        assert_eq!(progress_line("    100,663,296 100%   30.02MB/s    0:00:03 (xfr#1, to-chk=0/1)"), Some((100663296, 100, "0:00:03".into())));
        assert_eq!(progress_line("sending incremental file list"), None);
        assert_eq!(left_words("0:00:12"), "12 s left");
        assert_eq!(left_words("0:03:05"), "3 min left");
    }

    #[test]
    fn a_name_taken_keeps_both() {
        let taken = ["shot.png", "shot-2.png", "notes"];
        let t = |n: &str| taken.contains(&n);
        assert_eq!(free_name("new.png", t), "new.png");
        assert_eq!(free_name("shot.png", t), "shot-3.png");
        assert_eq!(free_name("notes", t), "notes-2");
        assert_eq!(free_name(".bashrc", |n| n == ".bashrc"), ".bashrc-2");
        assert_eq!(size(182 * 1024), "182 KB");
        assert_eq!(size(41 * 1024 * 1024), "41 MB");
    }

    #[test]
    fn a_dropped_file_is_named_by_what_is_in_it() {
        assert_eq!(with_print("bar.txt", "3f9a1c2b7e0011223344556677889900"), "bar-3f9a1c2b7e.txt");
        assert_eq!(with_print("Makefile", "3f9a1c2b7e0011223344556677889900"), "Makefile-3f9a1c2b7e");
        assert_eq!(with_print(".bashrc", "3f9a1c2b7e0011223344556677889900"), ".bashrc-3f9a1c2b7e");
        let dir = std::env::temp_dir().join(format!("jot-print-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = |n: &str| dir.join(n).display().to_string();
        // A small file: its whole md5.
        std::fs::write(dir.join("a.txt"), "hello\n").unwrap();
        assert_eq!(fingerprint(None, &p("a.txt")), Some(Print { folder: false, size: 6, hash: "b1946ac92492d2347c6235b4d2611184".into() }));
        // The same bytes elsewhere: the same print; other bytes: another.
        std::fs::write(dir.join("b.txt"), "hello\n").unwrap();
        std::fs::write(dir.join("c.txt"), "hellO\n").unwrap();
        assert_eq!(fingerprint(None, &p("b.txt")), fingerprint(None, &p("a.txt")));
        assert_ne!(fingerprint(None, &p("c.txt")), fingerprint(None, &p("a.txt")));
        // A big one: its size and three samples, the same for a copy, and
        // another when its middle differs.
        let mut big = vec![7u8; 1 << 20];
        std::fs::write(dir.join("big1"), &big).unwrap();
        std::fs::write(dir.join("big2"), &big).unwrap();
        big[(1 << 19) + 10] = 8;
        std::fs::write(dir.join("big3"), &big).unwrap();
        let one = fingerprint(None, &p("big1")).unwrap();
        assert_eq!(one.size, 1 << 20);
        assert_eq!(fingerprint(None, &p("big2")), Some(one.clone()));
        assert_ne!(fingerprint(None, &p("big3")), Some(one));
        assert_eq!(fingerprint(None, &p("nothing-here")), None);
        // A folder: the size of its files, and a print of its listing that a
        // change of a name or a size changes.
        let sub = dir.join("sub");
        std::fs::create_dir_all(sub.join("in")).unwrap();
        std::fs::write(sub.join("x.txt"), "12345").unwrap();
        std::fs::write(sub.join("in/y.txt"), "abc").unwrap();
        let f1 = fingerprint(None, &p("sub")).unwrap();
        assert!(f1.folder);
        assert_eq!(f1.size, 8);
        assert_eq!(fingerprint(None, &p("sub")), Some(f1.clone()));
        std::fs::write(sub.join("in/y.txt"), "abcd").unwrap();
        assert_ne!(fingerprint(None, &p("sub")).map(|f| f.hash), Some(f1.hash));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

impl App {
    /// A file's Send to › (board 1): this computer when the file is on
    /// another machine, then each machine config.toml names but its own,
    /// with where it would go, or "not connected"; then Machines….
    pub(super) fn send_to_items(&self, from: usize, path: &str) -> Vec<Option<crate::palette::Item>> {
        use crate::palette::{Action, Item};
        let mut out: Vec<Option<Item>> = Vec::new();
        // (From a machine jot does not manage, nothing can be fetched.)
        if from == super::away::ELSEWHERE {
            return out;
        }
        if from != 0 {
            out.push(Some(Item { label: self.machine_name(0), hint: "this computer".into(), action: Action::SendTo(from, path.to_string(), None) }));
        }
        for spec in &self.config.machine {
            let k = self.machines.iter().position(|m| m.host.as_deref() == Some(spec.host.as_str()));
            if k == Some(from) {
                continue;
            }
            let connected = k.is_some_and(|k| self.machines[k].client.connected());
            let hint = if connected { spec.downloads().to_string() } else { "not connected".into() };
            out.push(Some(Item { label: spec.shown().to_string(), hint, action: Action::SendTo(from, path.to_string(), Some(spec.host.clone())) }));
        }
        if !out.is_empty() {
            out.push(None);
            out.push(Some(Item { label: "Machines…".into(), hint: String::new(), action: Action::MachinesSettings }));
        }
        out
    }
}

/// `path` as written from `cwd`: relative when it is under it ("src/a.rs",
/// "./a.rs" never), else as it is.
pub(super) fn relative_to(path: &std::path::Path, cwd: &std::path::Path) -> String {
    match path.strip_prefix(cwd) {
        Ok(rest) if !rest.as_os_str().is_empty() => rest.display().to_string(),
        _ => path.display().to_string(),
    }
}

/// A path written to be pasted at a prompt: spaces and the like escaped.
pub(super) fn shell_word(s: &str) -> String {
    if s.chars().all(|c| c.is_ascii_alphanumeric() || "/._-~+:@%,=".contains(c)) {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

#[cfg(test)]
mod drop_tests {
    use super::{relative_to, shell_word};
    use std::path::Path;

    #[test]
    fn a_path_under_the_panes_folder_is_relative() {
        assert_eq!(relative_to(Path::new("/home/jj/proj/src/a.rs"), Path::new("/home/jj/proj")), "src/a.rs");
        assert_eq!(relative_to(Path::new("/home/jj/other/b.rs"), Path::new("/home/jj/proj")), "/home/jj/other/b.rs");
        assert_eq!(relative_to(Path::new("/home/jj/proj"), Path::new("/home/jj/proj")), "/home/jj/proj");
        assert_eq!(shell_word("~/Downloads/shot.png"), "~/Downloads/shot.png");
        assert_eq!(shell_word("/tmp/my file.png"), "'/tmp/my file.png'");
        assert_eq!(shell_word("it's.txt"), "'it'\\''s.txt'");
    }
}
