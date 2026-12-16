//! Looking at the filesystem without hanging the window.
//!
//! The window's thread draws and takes keys; a stat on a network share
//! (NFS, SMB, sshfs…) whose server is slow or gone blocks it in the
//! kernel until the server answers, and the window with it (woodwind,
//! 2026-12-11: three hard locks, the main thread in rpc_wait_bit_killable
//! under /mnt/matterhorn). So: a path on a local disk is looked at at once,
//! as before; one on a network share is looked at by a thread of its own,
//! its answer kept a while, and until it comes the path is "not known yet"
//! (not a link, no chip, no listing).
//!
//! And so the next hang has a name: every look is timed, a slow one (over
//! SLOW) written to state/stalls.log with its path, and a watchdog thread
//! writes there when the window's thread has been busy for STALL with what
//! it was looking at when it stopped.

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// A look that took this long is written down.
const SLOW: Duration = Duration::from_millis(300);
/// The window's thread busy this long, with no frame, is a stall.
const STALL: Duration = Duration::from_secs(2);
/// In a browser every path is on another machine, and may be far: a word
/// typed is not held for whether it is a file.
const FAR: bool = cfg!(target_arch = "wasm32");
/// How long an answer about a network path is kept.
const KEEP: Duration = Duration::from_secs(if FAR { 5 } else { 20 });

/// What a path is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Meta {
    Dir,
    File,
    Missing,
    /// On a network share, not looked at yet (or still being).
    Unknown,
}

/// Filesystems that live on another machine.
const NETWORK: [&str; 14] = ["nfs", "nfs4", "cifs", "smb3", "smbfs", "fuse.sshfs", "sshfs", "9p", "ceph", "glusterfs", "davfs", "fuse.rclone", "afs", "autofs"];

struct Mounts {
    at: Instant,
    remote: Vec<PathBuf>,
}

fn mounts() -> &'static Mutex<Mounts> {
    static M: OnceLock<Mutex<Mounts>> = OnceLock::new();
    M.get_or_init(|| Mutex::new(Mounts { at: Instant::now() - Duration::from_secs(3600), remote: Vec::new() }))
}

#[cfg(test)]
fn remote_mounts() -> Vec<PathBuf> {
    let Ok(m) = mounts().lock() else { return Vec::new() };
    m.remote.clone()
}

static MOUNTS_NEXT_MS: AtomicU64 = AtomicU64::new(0);
static REMOTE_COUNT: AtomicUsize = AtomicUsize::new(usize::MAX);

/// Whether `path` is on a network share (lock-free fast path when no network
/// mounts exist and the 10-second mount cache is fresh).
pub fn is_remote(path: &Path) -> bool {
    let now_ms = base().elapsed().as_millis() as u64 + 1;
    if now_ms < MOUNTS_NEXT_MS.load(Ordering::Relaxed) && REMOTE_COUNT.load(Ordering::Relaxed) == 0 {
        return false;
    }
    let Ok(mut m) = mounts().lock() else { return false };
    if now_ms >= MOUNTS_NEXT_MS.load(Ordering::Relaxed) || m.at.elapsed() > Duration::from_secs(10) {
        m.at = Instant::now();
        m.remote = std::fs::read_to_string("/proc/mounts")
            .unwrap_or_default()
            .lines()
            .filter_map(|l| {
                let mut f = l.split_whitespace();
                let (_, point, kind) = (f.next()?, f.next()?, f.next()?);
                NETWORK.contains(&kind).then(|| PathBuf::from(point.replace("\\040", " ")))
            })
            .collect();
        REMOTE_COUNT.store(m.remote.len(), Ordering::Relaxed);
        MOUNTS_NEXT_MS.store(now_ms + 10_000, Ordering::Relaxed);
    }
    m.remote.iter().any(|r| path.starts_with(r))
}

struct Cache {
    known: HashMap<PathBuf, (Instant, Meta)>,
    asked: HashSet<PathBuf>,
}

fn cache() -> &'static Mutex<Cache> {
    static C: OnceLock<Mutex<Cache>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(Cache { known: HashMap::new(), asked: HashSet::new() }))
}

/// Looked at here and now (a local path), timed.
fn look(path: &Path) -> Meta {
    let m = timed("stat", path, || std::fs::metadata(path));
    match m {
        Ok(m) if m.is_dir() => Meta::Dir,
        Ok(_) => Meta::File,
        Err(_) => Meta::Missing,
    }
}

/// Background-thread stat without touching the main thread's watchdog `doing()` slot.
fn look_bg(path: &Path) -> Meta {
    match std::fs::metadata(path) {
        Ok(m) if m.is_dir() => Meta::Dir,
        Ok(_) => Meta::File,
        Err(_) => Meta::Missing,
    }
}

/// What `path` is: at once for a local one; for a network one, as last
/// found (looked at again apart from the window), else Unknown.
pub fn meta(path: &Path) -> Meta {
    if !path.is_absolute() || !(FAR || is_remote(path)) {
        return look(path);
    }
    let Ok(mut c) = cache().lock() else { return Meta::Unknown };
    let prev = c.known.get(path).copied();
    if let Some((at, m)) = prev {
        if at.elapsed() < KEEP {
            return m;
        }
    }
    if !c.asked.contains(path) {
        let p = path.to_path_buf();
        c.asked.insert(p.clone());
        drop(c);
        std::thread::spawn(move || {
            let m = look_bg(&p);
            if let Ok(mut c) = cache().lock() {
                c.asked.remove(&p);
                c.known.insert(p, (Instant::now(), m));
                if c.known.len() > 4000 {
                    c.known.retain(|_, (at, _)| at.elapsed() < KEEP);
                }
                drop(c);
                answered();
            }
        });
    }
    prev.map_or(Meta::Unknown, |(_, m)| m)
}

pub fn exists(path: &Path) -> bool {
    matches!(meta(path), Meta::Dir | Meta::File)
}

pub fn is_dir(path: &Path) -> bool {
    meta(path) == Meta::Dir
}

pub fn is_file(path: &Path) -> bool {
    meta(path) == Meta::File
}

/// A folder's entries, when it is on a local disk; a network folder is not
/// listed from the window's thread (None).
pub fn local_dir(dir: &Path) -> Option<std::fs::ReadDir> {
    if dir.is_absolute() && is_remote(dir) {
        return None;
    }
    timed("read_dir", dir, || std::fs::read_dir(dir)).ok()
}

/// A file's text, when it is on a local disk.
pub fn local_read(path: &Path) -> Option<String> {
    if path.is_absolute() && is_remote(path) {
        return None;
    }
    timed("read", path, || std::fs::read_to_string(path)).ok()
}

struct DoingSlot {
    active: bool,
    at: Instant,
    op_buf: [u8; 32],
    op_len: usize,
    path_buf: [u8; 512],
    path_len: usize,
}

impl DoingSlot {
    fn new() -> Self {
        Self { active: false, at: Instant::now(), op_buf: [0; 32], op_len: 0, path_buf: [0; 512], path_len: 0 }
    }

    fn format(&self) -> Option<String> {
        if !self.active {
            return None;
        }
        let op = String::from_utf8_lossy(&self.op_buf[..self.op_len]);
        let path = String::from_utf8_lossy(&self.path_buf[..self.path_len]);
        Some(format!("{op} {path} (for {:.1} s)", self.at.elapsed().as_secs_f64()))
    }
}

// What the window's thread is looking at, for the watchdog (preallocated slot: zero alloc per stat).
fn doing() -> &'static Mutex<DoingSlot> {
    static D: OnceLock<Mutex<DoingSlot>> = OnceLock::new();
    D.get_or_init(|| Mutex::new(DoingSlot::new()))
}

/// `f` run, what it looks at named for the watchdog, written down when slow.
pub fn timed<T>(op: &str, path: &Path, f: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    if let Ok(mut d) = doing().try_lock() {
        let ob = op.as_bytes();
        let ol = ob.len().min(d.op_buf.len());
        d.op_buf[..ol].copy_from_slice(&ob[..ol]);
        d.op_len = ol;
        let pb = path.as_os_str().as_encoded_bytes();
        let pl = pb.len().min(d.path_buf.len());
        d.path_buf[..pl].copy_from_slice(&pb[..pl]);
        d.path_len = pl;
        d.at = start;
        d.active = true;
    }
    let out = f();
    if let Ok(mut d) = doing().try_lock() {
        d.active = false;
    }
    let took = start.elapsed();
    if took >= SLOW {
        stall_log(&format!("slow {op} {}: {} ms", path.display(), took.as_millis()));
    }
    out
}

/// A line in state/stalls.log (always kept: it is for the rare bad day).
pub fn stall_log(line: &str) {
    let dir = crate::persist::state_dir();
    let _ = std::fs::create_dir_all(&dir);
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&now, &mut tm) };
    let stamp = format!("{}-{:02}-{:02} {:02}:{:02}:{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min, tm.tm_sec);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("stalls.log")) {
        let _ = writeln!(f, "{stamp} [{}] {line}", std::process::id());
    }
}

/// When the window's thread started on what it is doing (ms since BASE), 0
/// while it waits for events.
static BUSY_SINCE: AtomicU64 = AtomicU64::new(0);

fn base() -> Instant {
    static B: OnceLock<Instant> = OnceLock::new();
    *B.get_or_init(Instant::now)
}

/// The window's thread took up an event (busy from now, if not already).
pub fn busy() {
    let now = base().elapsed().as_millis() as u64 + 1;
    let _ = BUSY_SINCE.compare_exchange(0, now, Ordering::Relaxed, Ordering::Relaxed);
}

/// The window's thread is about to wait for events: not busy.
pub fn idle() {
    BUSY_SINCE.store(0, Ordering::Relaxed);
}

/// The watchdog: a thread that writes down when the window's thread has
/// been busy STALL or more (with what it was looking at), and how long the
/// stall lasted when it ends.
pub fn watch() {
    static STARTED: OnceLock<()> = OnceLock::new();
    if STARTED.set(()).is_err() {
        return;
    }
    let _ = base();
    std::thread::Builder::new()
        .name("watchdog".into())
        .spawn(|| {
            let mut told: Option<u64> = None;
            loop {
                std::thread::sleep(Duration::from_millis(500));
                let since = BUSY_SINCE.load(Ordering::Relaxed);
                let now = base().elapsed().as_millis() as u64 + 1;
                match (since, told) {
                    (0, Some(started)) => {
                        stall_log(&format!("the window answered again after {:.1} s", (now - started) as f64 / 1000.0));
                        told = None;
                    }
                    (s, None) if s != 0 && now - s >= STALL.as_millis() as u64 => {
                        let what = doing().lock().ok().and_then(|d| d.format()).unwrap_or_else(|| "nothing it said".into());
                        stall_log(&format!("the window has not answered for {:.1} s; it was at: {what}", (now - s) as f64 / 1000.0));
                        told = Some(s);
                    }
                    (s, Some(started)) if s != started && s != 0 => {
                        stall_log(&format!("the window answered again after {:.1} s", (now - started) as f64 / 1000.0));
                        told = None;
                    }
                    _ => {}
                }
            }
        })
        .ok();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_paths_are_looked_at_at_once() {
        assert_eq!(meta(Path::new("/")), Meta::Dir);
        assert_eq!(meta(Path::new("/proc/self/status")), Meta::File);
        assert_eq!(meta(Path::new("/nonexistent/xyz")), Meta::Missing);
        assert!(!is_remote(Path::new("/proc")));
    }
}

static WAKER: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();
static CHANGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// How the window is woken when a network path's answer comes in.
pub fn set_waker(f: Box<dyn Fn() + Send + Sync>) {
    let _ = WAKER.set(f);
}

/// Whether answers came in since last asked (what they decide drawn again).
pub fn take_changed() -> bool {
    CHANGED.swap(false, Ordering::Relaxed)
}

pub(crate) fn answered() {
    CHANGED.store(true, Ordering::Relaxed);
    if let Some(w) = WAKER.get() {
        w();
    }
}

#[cfg(test)]
mod live {
    use super::*;

    /// On a machine with a network share mounted (woodwind's /mnt/matterhorn):
    /// not looked at from the caller's thread; known a moment later.
    #[test]
    #[ignore]
    fn a_network_path_is_answered_apart() {
        let p = Path::new("/mnt/matterhorn/Plex");
        assert!(is_remote(p), "mounts: {:?}", remote_mounts());
        let first = meta(p);
        std::thread::sleep(Duration::from_millis(1500));
        assert_eq!((first, meta(p)), (Meta::Unknown, Meta::Dir));
    }
}
