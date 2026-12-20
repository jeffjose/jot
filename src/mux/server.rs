//! `jot serve`: a session. It starts each pane's shell on a PTY of its
//! own, keeps what it prints, and passes keys and output between the
//! shells and the windows showing them. It runs on when the windows go,
//! and ends with its last pane.
//!
//! What has to go on with no window is done here: /tee writes its file,
//! and queued commands are typed at the prompt when it comes. It watches
//! the shell's marks (OSC 133) for that: A, a prompt; C, a command
//! started; D, it ended, and how. With no window, a failed command holds
//! the queue behind it and commands waiting on it (@N) go on, as the
//! window would have done.

use super::*;
use crate::pty::Local;
use std::collections::{HashMap, VecDeque};
use std::os::unix::net::UnixListener;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::Instant;

/// How much of a pane's output is kept, before the oldest half goes.
const CAP: usize = 8 << 20;

/// Starts a session's server for `path`, apart from this process: its
/// own session (setsid), so that the window's ending does not end it,
/// and not this process's child (forked twice, the one between gone at
/// once), so that it is the user's (systemd's, init's), never under what
/// started it: started by `jot bridge` it was under sshd, and a prompt
/// that looks among a shell's parents for sshd (twig's) said "(ssh)" on
/// this machine's own panes.
pub fn launch(path: &Path) -> io::Result<()> {
    let exe = std::env::current_exe()?;
    let log = crate::persist::state_dir().join("serve.log");
    let _ = std::fs::create_dir_all(crate::persist::state_dir());
    let err = std::fs::OpenOptions::new().create(true).append(true).open(log).map(std::process::Stdio::from).unwrap_or_else(|_| std::process::Stdio::null());
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("serve").arg(path).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(err);
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            match libc::fork() {
                -1 => Err(io::Error::last_os_error()),
                0 => Ok(()),
                _ => libc::_exit(0),
            }
        });
    }
    // The one between, ended at once: reaped here.
    cmd.spawn()?.wait()?;
    Ok(())
}

/// What a pane printed, as it came, the sizes it was made, and the time
/// now and then.
#[derive(Default)]
struct Log {
    entries: VecDeque<Kept>,
    /// Recycled >= 64 KB chunk buffers to avoid 4 MB allocation churn on `trim()`
    /// and repeated realloc doubling while appending chunks.
    pool: Vec<Vec<u8>>,
    bytes: usize,
    /// Number of `Kept::Bytes` entries that contain an OSC (`\x1b]`) sequence.
    osc_chunks: usize,
    /// The size before the first entry kept.
    base: (u16, u16),
    /// When the time was last put down.
    timed: Option<Instant>,
}

enum Kept {
    Bytes { buf: Vec<u8>, start: usize, has_osc: bool },
    Size(u16, u16),
    Time(u64),
}

impl Log {
    fn push(&mut self, b: &[u8], chunk_has_osc: bool) {
        // The time, a few times a second at most, so that replayed
        // commands take as long as they did.
        if self.timed.is_none_or(|t| t.elapsed() >= Duration::from_millis(250)) {
            self.timed = Some(Instant::now());
            self.entries.push_back(Kept::Time(now_ms()));
        }
        self.bytes += b.len();
        match self.entries.back_mut() {
            Some(Kept::Bytes { buf, start, has_osc }) if buf.len() - *start < 64 << 10 => {
                buf.extend_from_slice(b);
                if chunk_has_osc && !*has_osc {
                    *has_osc = true;
                    self.osc_chunks += 1;
                }
            }
            _ => {
                if chunk_has_osc {
                    self.osc_chunks += 1;
                }
                let mut buf = self.pool.pop().unwrap_or_else(|| Vec::with_capacity(b.len().max(64 << 10)));
                buf.clear();
                buf.extend_from_slice(b);
                self.entries.push_back(Kept::Bytes { buf, start: 0, has_osc: chunk_has_osc });
            }
        }
        if self.bytes > CAP {
            self.trim();
        }
    }

    fn size(&mut self, cols: u16, rows: u16) {
        if self.entries.is_empty() && self.bytes == 0 {
            self.base = (cols, rows);
        } else {
            self.entries.push_back(Kept::Size(cols, rows));
        }
    }

    fn drop_front(&mut self) -> bool {
        match self.entries.pop_front() {
            Some(Kept::Bytes { mut buf, start, has_osc }) => {
                self.bytes -= buf.len() - start;
                if has_osc {
                    self.osc_chunks = self.osc_chunks.saturating_sub(1);
                }
                if self.pool.len() < 64 && buf.capacity() >= (64 << 10) && buf.capacity() <= (256 << 10) {
                    buf.clear();
                    self.pool.push(buf);
                }
            }
            Some(Kept::Size(c, r)) => self.base = (c, r),
            Some(Kept::Time(_)) => {}
            None => return false,
        }
        true
    }

    /// The oldest half gone, then up to the next prompt (or line), so the
    /// replay starts at the start of something.
    fn trim(&mut self) {
        while self.bytes > CAP / 2 && self.drop_front() {}
        const PROMPT: &[u8] = b"\x1b]133;A";
        let cut = if self.osc_chunks > 0 {
            self.entries.iter().enumerate().find_map(|(i, e)| {
                if let Kept::Bytes { buf, start, has_osc: true } = e {
                    find(&buf[*start..], PROMPT).map(|at| (i, at))
                } else {
                    None
                }
            })
        } else {
            None
        }
        .or_else(|| {
            self.entries.iter().enumerate().find_map(|(i, e)| {
                if let Kept::Bytes { buf, start, .. } = e {
                    crate::app::finder::find_byte_fast(&buf[*start..], b'\n').map(|at| (i, at + 1))
                } else {
                    None
                }
            })
        });
        let Some((i, at)) = cut else { return };
        for _ in 0..i {
            self.drop_front();
        }
        if let Some(Kept::Bytes { buf, start, .. }) = self.entries.front_mut() {
            *start += at;
            self.bytes -= at;
            if *start >= buf.len() {
                self.drop_front();
            }
        }
    }

    fn encode(&self) -> Vec<u8> {
        let mut o = Vec::with_capacity(self.bytes + 64);
        let size = |o: &mut Vec<u8>, (c, r): (u16, u16)| {
            o.push(1);
            o.extend_from_slice(&c.to_le_bytes());
            o.extend_from_slice(&r.to_le_bytes());
        };
        size(&mut o, self.base);
        for e in &self.entries {
            match e {
                Kept::Bytes { buf, start, .. } => {
                    let slice = &buf[*start..];
                    o.push(0);
                    o.extend_from_slice(&(slice.len() as u32).to_le_bytes());
                    o.extend_from_slice(slice);
                }
                Kept::Size(c, r) => size(&mut o, (*c, *r)),
                Kept::Time(ms) => {
                    o.push(2);
                    o.extend_from_slice(&ms.to_le_bytes());
                }
            }
        }
        o
    }
}

/// A pane's /tee: its output, as plain text, to a file too.
struct Tee {
    state: TeeState,
    file: std::fs::File,
    /// The count last told to the window.
    told: u64,
}

impl Tee {
    /// What of these bytes goes to the file: all of them, or only what
    /// the command printed, from its start mark to its end mark. The
    /// second is true once the command ended.
    fn take<'a>(&mut self, bytes: &'a [u8]) -> (&'a [u8], bool) {
        if self.state.all {
            return (bytes, false);
        }
        let mut rest = bytes;
        if self.state.armed {
            let Some(at) = find(rest, b"\x1b]133;C") else { return (&[], false) };
            let end = rest[at..].iter().position(|b| *b == 0x07).map_or(rest.len(), |e| at + e + 1);
            rest = &rest[end..];
            self.state.armed = false;
        }
        match find(rest, b"\x1b]133;D") {
            Some(at) => (&rest[..at], true),
            None => (rest, false),
        }
    }
}

/// Fast subslice search: for OSC prefixes starting with `\x1b]`, anchor on `]`
/// using AVX2 `find_byte_fast` (skips millions of `\x1b[` CSI sequences at 32B/cycle).
fn find(bytes: &[u8], which: &[u8]) -> Option<usize> {
    let wlen = which.len();
    if wlen == 0 {
        return Some(0);
    }
    if bytes.len() < wlen {
        return None;
    }
    if wlen >= 2 && which[0] == 0x1b && which[1] == b']' {
        let mut i = 1;
        while let Some(rel) = crate::app::finder::find_byte_fast(&bytes[i..], b']') {
            let pos = i + rel - 1;
            if bytes[pos] == 0x1b && pos + wlen <= bytes.len() && &bytes[pos..pos + wlen] == which {
                return Some(pos);
            }
            i += rel + 1;
        }
        return None;
    }
    let first = which[0];
    let mut i = 0;
    let limit = bytes.len() - wlen + 1;
    while i < limit {
        let Some(rel) = crate::app::finder::find_byte_fast(&bytes[i..limit], first) else {
            return None;
        };
        let pos = i + rel;
        if &bytes[pos..pos + wlen] == which {
            return Some(pos);
        }
        i = pos + 1;
    }
    None
}

/// A shell mark: A, B, C, or D with the exit status if given.
enum Mark {
    Prompt,
    Started,
    Ended(Option<i32>),
}

/// The marks in `bytes`, those that end past `from` (the bytes before it
/// were seen with the last read, and their marks with them).
fn marks(bytes: &[u8], from: usize) -> Vec<Mark> {
    const OSC: &[u8] = b"\x1b]133;";
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(at) = find(&bytes[i..], OSC) {
        let start = i + at + OSC.len();
        let Some(&kind) = bytes.get(start) else { break };
        i = start;
        if start < from {
            continue;
        }
        match kind {
            b'A' => out.push(Mark::Prompt),
            b'C' => out.push(Mark::Started),
            b'D' => {
                let code = bytes[start + 1..].strip_prefix(b";").and_then(|r| {
                    let n = r.iter().take_while(|c| c.is_ascii_digit() || **c == b'-').count();
                    std::str::from_utf8(&r[..n]).ok()?.parse::<i32>().ok()
                });
                out.push(Mark::Ended(code));
            }
            _ => {}
        }
    }
    out
}

struct KeyWriter {
    tx: Sender<Vec<u8>>,
    pending: Arc<std::sync::atomic::AtomicUsize>,
    fd: std::os::fd::RawFd,
}

impl KeyWriter {
    /// Sends input to the PTY: small interactive writes go directly via
    /// non-blocking poll+write when nothing is queued, avoiding an extra
    /// thread wakeup per keystroke while preserving strict FIFO order.
    fn send(&self, bytes: Vec<u8>) {
        if bytes.is_empty() {
            return;
        }
        if bytes.len() <= 256 && self.pending.load(Ordering::Acquire) == 0 {
            let mut pfd = libc::pollfd { fd: self.fd, events: libc::POLLOUT, revents: 0 };
            if unsafe { libc::poll(&mut pfd, 1, 0) } > 0 && (pfd.revents & libc::POLLOUT) != 0 {
                let n = unsafe { libc::write(self.fd, bytes.as_ptr() as *const libc::c_void, bytes.len()) };
                if n == bytes.len() as isize {
                    return;
                }
                if n > 0 {
                    self.pending.fetch_add(1, Ordering::Release);
                    let _ = self.tx.send(bytes[n as usize..].to_vec());
                    return;
                }
            }
        }
        self.pending.fetch_add(1, Ordering::Release);
        let _ = self.tx.send(bytes);
    }
}

struct Pane {
    /// Its name for good (JOT_PANE_KEY), as it was started with; None for
    /// one handed over by jot restart, whose shell's environment has it.
    key: Option<String>,
    pty: Local,
    keys: KeyWriter,
    cmd: String,
    log: Log,
    /// Whether it reads keys one at a time, as last told.
    raw: Option<bool>,
    /// The last bytes read, for a mark split between reads.
    tail: Vec<u8>,
    /// At a prompt, nothing typed there yet by the queue.
    at_prompt: bool,
    queue: Queue,
    tee: Option<Tee>,
    /// What its program was doing, as last told.
    proc: Option<crate::pty::Proc>,
    /// The windows showing it, by their connections: any number, each a
    /// view of the same terminal.
    viewers: Vec<u64>,
    /// The names of the windows that show it, or last did.
    windows: Vec<u64>,
    /// The size each viewer gives it, and the size it has: the one typed
    /// into last.
    sizes: HashMap<u64, (u16, u16, (u32, u32))>,
    size: (u16, u16, (u32, u32)),
    /// The window typed into last, whose size it keeps (see size_for).
    owner: Option<u64>,
    /// True when `owner`'s recorded size matches `self.size` (O(1) keystroke fast path).
    owner_sized: bool,
    /// Its number, the same in every window (ToClient::Numbers): the
    /// lowest free when it started, unless renumbered.
    number: u32,
    /// The title its program set last (OSC 0 or 2), for naming it in a
    /// window that does not show it.
    title: String,
}

impl Pane {
    /// Shown in window `c` (named `name`) too: told again what it is
    /// doing.
    fn add_viewer(&mut self, c: u64, name: u64) {
        if !self.viewers.contains(&c) {
            self.viewers.push(c);
        }
        if !self.windows.contains(&name) {
            self.windows.push(name);
        }
        self.raw = None;
        self.proc = None;
        if let Some(t) = &mut self.tee {
            t.told = t.state.lines;
        }
    }

    fn held(&self, id: u64) -> Held {
        Held { pane: id, pid: self.pty.pid, cmd: self.cmd.clone(), log: self.log.encode(), tee: self.tee.as_ref().map(|t| t.state.clone()), queue: self.queue.clone() }
    }

    /// The size it has: the largest the windows showing it give, its width
    /// the widest's and its height the tallest's (tmux's "largest"). Every
    /// window then draws the one size its program writes for: one smaller
    /// wraps its lines again to its own width (the mobile client) or shows
    /// the rows by its cursor; one larger has room to spare. Typing in a
    /// window changes nothing: a terminal watched in two places at once
    /// keeps its size whichever is used (the user, 2026-12-15: "it can't be
    /// last interacted"). A phone, which only views, gives none. Whether
    /// that changed it: every window showing it is then told.
    fn size_for(&mut self, _c: u64, _afar: &[u64], typed: bool) -> bool {
        if typed {
            return false;
        }
        self.fit_largest()
    }

    /// The size made the largest of those the windows showing it give.
    fn fit_largest(&mut self) -> bool {
        let Some(s) = self.sizes.values().copied().reduce(|a, b| (a.0.max(b.0), a.1.max(b.1), (a.2 .0.max(b.2 .0), a.2 .1.max(b.2 .1)))) else { return false };
        if s.0 == self.size.0 && s.1 == self.size.1 {
            return false;
        }
        crate::debuglog::log(format!("session: pane {}: {}x{} -> {}x{}, the largest showing it", self.pty.pid, self.size.0, self.size.1, s.0, s.1));
        self.pty.resize(s.0, s.1, s.2);
        self.log.size(s.0, s.1);
        self.size = s;
        true
    }

    /// Window `c` no longer shows it: the largest of the others gives the
    /// size. Whether that changed it.
    fn drop_viewer(&mut self, c: u64, _afar: &[u64]) -> bool {
        self.viewers.retain(|v| *v != c);
        self.sizes.remove(&c);
        if self.owner == Some(c) {
            self.owner = None;
            self.owner_sized = false;
        }
        self.fit_largest()
    }

    fn size_msg(&self, pane: u64) -> ToClient {
        ToClient::Size { pane, cols: self.size.0, rows: self.size.1 }
    }
}

enum Ev {
    Conn(UnixStream),
    Said(u64, ToServer),
    Left(u64),
    Out(u64, Vec<u8>),
    Ended(u64),
    Tick,
}

struct Server {
    panes: HashMap<u64, Pane>,
    conns: HashMap<u64, super::conn::Conn>,
    /// The windows: connections that said hello.
    windows: Vec<u64>,
    /// Each window's workspaces, as it last said.
    layouts: HashMap<u64, String>,
    /// Each window's name, by its connection.
    names: HashMap<u64, u64>,
    /// The workspaces of windows that went, for the next to take up, with
    /// the window's name.
    left: Vec<(u64, String)>,
    next_pane: u64,
    /// The machine's desktop, as a window here last had it (or found on
    /// it), for panes asked for from no desktop of this machine's.
    desktop: Option<Env>,
    /// What each window said it is, for jot status.
    abouts: HashMap<u64, String>,
    /// The workspaces the session shares among the windows that can share
    /// them (Hello's caps), each with its id and rev, in their order.
    shared: Vec<crate::persist::WorkspaceSpec>,
    /// The windows that share them; and for each, the shared ones its last
    /// layout had.
    sharing: Vec<u64>,
    seen: HashMap<u64, Vec<u64>>,
    /// Which window changed each shared workspace last: its changes after
    /// it are taken, though it has not been told its own yet.
    changed_by: HashMap<u64, u64>,
    /// The windows told terminals' numbers (Hello's caps).
    numbering: Vec<u64>,
    /// The windows that close and open again when told (CAN_REOPEN,
    /// `jot restart`).
    reopening: Vec<u64>,
    /// The jot they were told to open again as, when, and which were (by
    /// their names): one back from the swap after that is told as it comes.
    reopen: Option<(String, Instant, Vec<u64>)>,
    /// The windows told each terminal's project and name (CAN_PROJECT),
    /// what each was told of each (encoded), and whether to tell them at
    /// once (a terminal named), not at the next second.
    projecting: Vec<u64>,
    told_projects: HashMap<u64, HashMap<u64, String>>,
    projects_due: bool,
    /// The windows on another machine, reached through ssh (Hello's
    /// FROM_AFAR): a terminal of this one's is sized by a window here while
    /// one shows it, not by them (their fonts and splits are their own).
    afar: Vec<u64>,
    /// Windows that asked for only the end of each terminal's log (LEAN: a
    /// phone, through a relay): sent the last 64 KB of each, not all of it.
    lean: Vec<u64>,
    /// Whether a window other than the quake window has come since the
    /// session started. Until one has, nothing is saved: the quake window
    /// opened first after the machine restarts (Ctrl Space) would save
    /// itself over the last session, which the window to come offers back.
    main_seen: bool,
}

impl Server {
    fn send(&mut self, c: u64, m: ToClient) {
        if let Some(s) = self.conns.get_mut(&c) {
            if s.write_all(&m.encode()).is_err() {
                let _ = s.shutdown(std::net::Shutdown::Both);
            }
        }
    }

    /// Window `c`, given panes, told the size each is now: a window may
    /// show it at another size than its own until typed into.
    fn tell_sizes(&mut self, c: u64, panes: &[u64]) {
        let sizes: Vec<ToClient> = panes.iter().filter_map(|id| self.panes.get(id).map(|p| p.size_msg(*id))).collect();
        for m in sizes {
            self.send(c, m);
        }
    }

    /// Said to every window showing a pane.
    fn tell(&mut self, pane: u64, m: ToClient) {
        let Some(p) = self.panes.get(&pane) else { return };
        if p.viewers.is_empty() {
            return;
        }
        let frame = m.encode();
        if p.viewers.len() <= 4 {
            let mut ids = [0u64; 4];
            let n = p.viewers.len();
            ids[..n].copy_from_slice(&p.viewers);
            for &c in &ids[..n] {
                if let Some(s) = self.conns.get_mut(&c) {
                    if s.write_all(&frame).is_err() {
                        let _ = s.shutdown(std::net::Shutdown::Both);
                    }
                }
            }
        } else {
            let viewers = p.viewers.clone();
            for c in viewers {
                if let Some(s) = self.conns.get_mut(&c) {
                    if s.write_all(&frame).is_err() {
                        let _ = s.shutdown(std::net::Shutdown::Both);
                    }
                }
            }
        }
    }

    /// Fast zero-allocation vectored output write to every viewer of `pane`.
    fn tell_output(&mut self, pane: u64, bytes: &[u8]) {
        let Some(p) = self.panes.get(&pane) else { return };
        if p.viewers.is_empty() {
            return;
        }
        let frame_len = (1 + 8 + 4 + bytes.len()) as u32;
        let mut hdr = [0u8; 17];
        hdr[0..4].copy_from_slice(&frame_len.to_le_bytes());
        hdr[4] = 3; // ToClient::Output tag
        hdr[5..13].copy_from_slice(&pane.to_le_bytes());
        hdr[13..17].copy_from_slice(&(bytes.len() as u32).to_le_bytes());
        // Stack fast path for <= 4 viewers (avoids Vec clone on every output chunk).
        if p.viewers.len() <= 4 {
            let mut ids = [0u64; 4];
            let n = p.viewers.len();
            ids[..n].copy_from_slice(&p.viewers);
            for &c in &ids[..n] {
                if let Some(s) = self.conns.get_mut(&c) {
                    if super::write_all_pair(s, &hdr, bytes).is_err() {
                        let _ = s.shutdown(std::net::Shutdown::Both);
                    }
                }
            }
        } else {
            let viewers = p.viewers.clone();
            for c in viewers {
                if let Some(s) = self.conns.get_mut(&c) {
                    if super::write_all_pair(s, &hdr, bytes).is_err() {
                        let _ = s.shutdown(std::net::Shutdown::Both);
                    }
                }
            }
        }
    }

    /// The next queued command typed at a pane's prompt, once its line
    /// editor is reading (out of line mode), so it is not echoed twice.
    fn fire(&mut self, id: u64) {
        let Some(p) = self.panes.get_mut(&id) else { return };
        if !p.at_prompt || p.queue.paused || p.queue.items.is_empty() || !p.pty.raw() {
            return;
        }
        let cmd = p.queue.items.remove(0);
        p.keys.send(format!("\x15{cmd}\r").into_bytes());
        p.at_prompt = false;
        self.tell(id, ToClient::Ran { pane: id, cmd });
    }

    fn output(&mut self, id: u64, b: &[u8]) {
        let sent_early = match self.panes.get(&id) {
            Some(p) => {
                if p.tee.is_none() {
                    self.tell_output(id, b);
                    true
                } else {
                    false
                }
            }
            None => return,
        };
        let Some(p) = self.panes.get_mut(&id) else { return };
        let b_has_osc = find(b, b"\x1b]").is_some();
        let boundary_osc = p.tail.ends_with(&[0x1b]) && b.first() == Some(&b']');
        let tail_has_esc = p.tail.contains(&0x1b);
        p.log.push(b, b_has_osc || boundary_osc);
        // Marks and window titles (both start with OSC `\x1b]`): skip scans
        // completely when no `\x1b]` is present, and scan `b` in-place (zero copy)
        // when `p.tail` has no pending ESC byte.
        let mut ended = None;
        if b_has_osc || boundary_osc || (tail_has_esc && find(&p.tail, b"\x1b]").is_some()) {
            let found = if !tail_has_esc {
                if let Some(t) = last_title(b) {
                    p.title = t;
                }
                marks(b, 0)
            } else {
                let seen = p.tail.len();
                let mut joined = std::mem::take(&mut p.tail);
                joined.extend_from_slice(b);
                let f = marks(&joined, seen);
                if let Some(t) = last_title(&joined) {
                    p.title = t;
                }
                let keep = joined.len().saturating_sub(15);
                p.tail.clear();
                p.tail.extend_from_slice(&joined[keep..]);
                f
            };
            if !tail_has_esc {
                if b.len() >= 15 {
                    p.tail.clear();
                    p.tail.extend_from_slice(&b[b.len() - 15..]);
                } else {
                    let total = p.tail.len() + b.len();
                    if total > 15 {
                        p.tail.drain(..total - 15);
                    }
                    p.tail.extend_from_slice(b);
                }
            }
            for m in found {
                match m {
                    Mark::Prompt => p.at_prompt = true,
                    Mark::Started => p.at_prompt = false,
                    Mark::Ended(exit) => ended = Some(exit),
                }
            }
        } else {
            // Keep the last <=15 bytes in `p.tail` in place (zero alloc once warmed).
            if b.len() >= 15 {
                p.tail.clear();
                p.tail.extend_from_slice(&b[b.len() - 15..]);
            } else {
                let total = p.tail.len() + b.len();
                if total > 15 {
                    p.tail.drain(..total - 15);
                }
                p.tail.extend_from_slice(b);
            }
        }
        // /tee: its part of the output to the file.
        let mut tee_end = None;
        if let Some(t) = &mut p.tee {
            let (part, done) = t.take(b);
            let text = crate::app::automate::plain(part);
            t.state.lines += text.matches('\n').count() as u64;
            use std::io::Write as _;
            if let Err(e) = t.file.write_all(text.as_bytes()) {
                tee_end = Some(e.to_string());
            } else if done {
                tee_end = Some(String::new());
            }
        }
        if let Some(error) = tee_end {
            let lines = p.tee.take().map_or(0, |t| t.state.lines);
            self.tell(id, ToClient::TeeEnd { pane: id, lines, error });
        }
        // A failed command holds the queue behind it (as the window does,
        // but before the next is typed), unless it was being restarted.
        if let Some(exit) = ended {
            let failed = super::holds_queue(exit);
            if let Some(p) = self.panes.get_mut(&id) {
                if failed && !p.queue.items.is_empty() && !p.queue.restarting {
                    p.queue.paused = true;
                }
                p.queue.restarting = false;
            }
        }
        // Commands waiting on this one, in panes no window has, go on.
        if let Some(exit) = ended {
            let failed = super::holds_queue(exit);
            for (_, other) in self.panes.iter_mut().filter(|(_, o)| o.viewers.is_empty()) {
                let (go, stay): (Vec<_>, Vec<_>) = std::mem::take(&mut other.queue.after).into_iter().partition(|(t, _)| *t == id);
                other.queue.after = stay;
                if !go.is_empty() {
                    other.queue.items.extend(go.into_iter().map(|(_, c)| c));
                    if failed {
                        other.queue.paused = true;
                    }
                }
            }
        }
        if !sent_early {
            self.tell_output(id, b);
        }
        if ended.is_some() || self.panes.get(&id).is_some_and(|p| p.at_prompt && !p.queue.items.is_empty()) {
            self.fire(id);
        }
    }

    /// A window come: the workspaces of one window that quit, and their
    /// panes, are its, with the panes no window has that no other window
    /// that quit had. The other windows' wait, each for a window of its
    /// own: how many is said with the layout (`more`), and the window
    /// opens them.
    /// Terminals for window `c`: their logs' ends alone if it asked so
    /// (LEAN), all of them otherwise.
    fn lean(&self, c: u64, mut held: Vec<Held>) -> Vec<Held> {
        if self.lean.contains(&c) {
            for h in held.iter_mut() {
                h.log = super::log_tail(&h.log, super::LEAN_TAIL);
            }
        }
        held
    }

    fn welcome(&mut self, c: u64) {
        let (quake, mut left): (Vec<_>, Vec<_>) = std::mem::take(&mut self.left).into_iter().partition(|(w, _)| super::is_quake(*w));
        let mine = (!left.is_empty()).then(|| left.remove(0));
        // A window that shares workspaces has every one the session shares,
        // and their terminals, whatever other windows show them: they wait
        // for no other window.
        let sharing = self.sharing.contains(&c);
        let shared_panes: Vec<u64> = if sharing { self.shared_panes() } else { Vec::new() };
        let waiting: Vec<u64> = left.iter().flat_map(|(_, l)| layout_ids(l)).filter(|id| !shared_panes.contains(id)).collect();
        self.left = quake;
        self.left.extend(left);
        let more = self.left.iter().filter(|(w, _)| !super::is_quake(*w)).count() as u32;
        // The quake window's panes and workspaces wait for the next one, and
        // the other windows' for theirs.
        let free = |id: &u64, p: &Pane| shared_panes.contains(id) || p.viewers.is_empty() && !p.windows.iter().any(|w| super::is_quake(*w)) && !waiting.contains(id);
        let mut held: Vec<Held> = self.panes.iter().filter(|(id, p)| free(id, p)).map(|(id, p)| p.held(*id)).collect();
        held.sort_by_key(|h| h.pane);
        let name = self.names.get(&c).copied().unwrap_or(0);
        for (_, p) in self.panes.iter_mut().filter(|(id, p)| free(id, p)) {
            p.add_viewer(c, name);
        }
        let mine = mine.and_then(|(_, l)| toml::from_str::<crate::persist::Session>(&l).ok());
        // The first window (not the quake window) since the session started,
        // with no window's workspaces to take up: told so, to offer the last
        // session as if it had started it (the quake window may have).
        let quake = super::is_quake(name);
        let first = !quake && !self.main_seen && mine.is_none() && self.shared.is_empty();
        if !quake {
            self.main_seen = true;
        }
        let layout = if sharing && (mine.is_some() || !self.shared.is_empty()) {
            // The shared ones, in their order, then any of its own the session
            // does not share (yet: shared once the window says them); shown,
            // the one it showed.
            let mut s = mine.unwrap_or_default();
            let showing = s.current_id.or_else(|| s.workspaces.get(s.current).and_then(|w| w.id));
            let ids: Vec<u64> = self.shared.iter().filter_map(|w| w.id).collect();
            let own: Vec<_> = std::mem::take(&mut s.workspaces).into_iter().filter(|w| !w.id.is_some_and(|id| ids.contains(&id))).collect();
            s.workspaces = self.shared.clone();
            s.workspaces.extend(own);
            s.current = showing.and_then(|id| s.workspaces.iter().position(|w| w.id == Some(id))).unwrap_or(0);
            s.current_id = showing.filter(|id| ids.contains(id));
            s.more = more;
            self.seen.insert(c, ids);
            toml::to_string(&s).unwrap_or_default()
        } else if let Some(mut s) = mine {
            s.more = more;
            toml::to_string(&s).unwrap_or_default()
        } else if first {
            static FIRST_SESSION_TOML: std::sync::OnceLock<String> = std::sync::OnceLock::new();
            FIRST_SESSION_TOML
                .get_or_init(|| toml::to_string(&crate::persist::Session { first: true, ..Default::default() }).unwrap_or_default())
                .clone()
        } else {
            String::new()
        };
        self.layouts.insert(c, layout.clone());
        let ids: Vec<u64> = held.iter().map(|h| h.pane).collect();
        let held = self.lean(c, held);
        self.send(c, ToClient::Welcome { layout, panes: held });
        self.tell_sizes(c, &ids);
    }

    /// A window come back after its connection dropped: the panes it had,
    /// taken from the connection it had if the session has not seen that
    /// drop yet. Its workspaces it has still; none are given.
    fn welcome_back(&mut self, c: u64, window: u64, want: &[u64]) {
        if !super::is_quake(window) {
            self.main_seen = true;
        }
        let stale: Vec<u64> = self.names.iter().filter(|(conn, w)| **w == window && **conn != c).map(|(conn, _)| *conn).collect();
        for old in stale {
            self.names.remove(&old);
            self.sharing.retain(|w| *w != old);
            self.numbering.retain(|w| *w != old);
            self.reopening.retain(|w| *w != old);
            self.projecting.retain(|w| *w != old);
            self.told_projects.remove(&old);
            self.seen.remove(&old);
            self.windows.retain(|w| *w != old);
            if let Some(l) = self.layouts.remove(&old) {
                self.layouts.insert(c, l);
            }
            if let Some(st) = self.conns.remove(&old) {
                let _ = st.shutdown(std::net::Shutdown::Both);
            }
            for p in self.panes.values_mut() {
                p.viewers.retain(|v| *v != old);
            }
        }
        if let Some(i) = self.left.iter().position(|(w, _)| *w == window) {
            let (_, l) = self.left.remove(i);
            self.layouts.insert(c, l);
        }
        let mut held = Vec::new();
        // Its own, and those it names, whatever other windows show them.
        for (id, p) in self.panes.iter_mut().filter(|(id, p)| p.windows.contains(&window) || want.contains(id)) {
            p.add_viewer(c, window);
            // Told again on the next tick, to the new window as well: what
            // runs in front, its folder, how it reads keys (told only when
            // they change, so it would wait for the next change).
            p.proc = None;
            p.raw = None;
            held.push(p.held(*id));
        }
        held.sort_by_key(|h| h.pane);
        // Its workspaces, as it last said them: a window that kept them
        // (reconnecting) passes them by; one started again (the quake window)
        // takes them up.
        let layout = self.layouts.get(&c).cloned().unwrap_or_default();
        let ids: Vec<u64> = held.iter().map(|h| h.pane).collect();
        let held = self.lean(c, held);
        self.send(c, ToClient::Welcome { layout, panes: held });
        self.tell_sizes(c, &ids);
        // Sharing: the shared workspaces as they are now, changed meanwhile
        // perhaps (or the session's newer); the ones its layout had are
        // what it has seen.
        if self.sharing.contains(&c) {
            let had = self.layouts.get(&c).and_then(|l| toml::from_str::<crate::persist::Session>(l).ok()).map(|s| s.workspaces.iter().filter_map(|w| w.id).collect::<Vec<_>>()).unwrap_or_default();
            let ids: Vec<u64> = self.shared.iter().filter_map(|w| w.id).filter(|id| had.contains(id)).collect();
            self.seen.insert(c, ids);
            self.share_to(c);
        }
    }

    /// The terminals of the workspaces the session shares, those it has.
    fn shared_panes(&self) -> Vec<u64> {
        self.shared.iter().filter_map(|w| w.layout.as_ref()).flat_map(crate::persist::ids_in_order).filter(|id| self.panes.contains_key(id)).collect()
    }

    /// The shared workspaces told to window `c`, with the terminals in them
    /// it does not have yet, now its.
    fn share_to(&mut self, c: u64) {
        let specs: Vec<String> = self.shared.iter().filter_map(|w| toml::to_string(w).ok()).collect();
        let name = self.names.get(&c).copied().unwrap_or(0);
        let mut held = Vec::new();
        for id in self.shared_panes() {
            if let Some(p) = self.panes.get_mut(&id).filter(|p| !p.viewers.contains(&c)) {
                p.add_viewer(c, name);
                held.push(p.held(id));
            }
        }
        let ids: Vec<u64> = held.iter().map(|h| h.pane).collect();
        let held = self.lean(c, held);
        self.send(c, ToClient::Workspaces { specs, held });
        self.tell_sizes(c, &ids);
    }

    /// Window `c`'s workspaces, as it says them, taken into those the
    /// session shares: one it made, added after the one before it; one it
    /// changed (its layout's shape and sizes, its name or colors), changed, unless
    /// changed since by another (it had not seen that yet, and it is its
    /// echo); one it had and has no more, closed. Folders and focus
    /// are each window's own, and change nothing shared. Every window
    /// that shares them is told, when they change.
    fn take_shared(&mut self, c: u64, text: &str) {
        let Ok(session) = toml::from_str::<crate::persist::Session>(text) else { return };
        let before = self.seen.get(&c).cloned().unwrap_or_default();
        let mut now = Vec::new();
        let mut changed = false;
        let mut after: Option<u64> = None;
        for ws in session.workspaces.iter().filter(|w| w.shareable()) {
            let Some(id) = ws.id else { continue };
            now.push(id);
            let rev = ws.rev.unwrap_or(0);
            match self.shared.iter().position(|s| s.id == Some(id)) {
                Some(i) => {
                    let current = self.shared[i].rev.unwrap_or(0);
                    if rev < current && self.changed_by.get(&id) != Some(&c) {
                        crate::debuglog::log(format!("session: window {c}: {} rev {rev}, older than the list's {current}: not taken", ws.name));
                    }
                    if rev >= current || self.changed_by.get(&id) == Some(&c) {
                        let moved = ws.shared_shape() != self.shared[i].shared_shape();
                        if moved {
                            crate::debuglog::log(format!("session: window {c}: {} rev {rev} (the list's {current}), changed: taken", ws.name));
                        }
                        let mut w = ws.clone();
                        w.rev = Some(if moved { current + 1 } else { current });
                        self.shared[i] = w;
                        if moved {
                            self.changed_by.insert(id, c);
                        }
                        changed |= moved;
                    }
                }
                // New, made in this window.
                None if !before.contains(&id) => {
                    let mut w = ws.clone();
                    w.rev = Some(1);
                    let at = after.and_then(|a| self.shared.iter().position(|s| s.id == Some(a))).map_or(self.shared.len(), |i| i + 1);
                    self.shared.insert(at, w);
                    crate::debuglog::log(format!("session: window {c}: {} new, shared", ws.name));
                    self.changed_by.insert(id, c);
                    changed = true;
                }
                // Closed in another window since it said it last.
                None => {}
            }
            after = Some(id);
        }
        // Closed in this window.
        for id in before.iter().filter(|id| !now.contains(id)) {
            if let Some(i) = self.shared.iter().position(|s| s.id == Some(*id)) {
                crate::debuglog::log(format!("session: window {c}: {} gone from its layout: closed", self.shared[i].name));
                self.shared.remove(i);
                changed = true;
            }
        }
        // Moved in this window (a tab dragged, Move left): its workspaces in
        // the list in its order, in the places they had among the others.
        let slots: Vec<usize> = (0..self.shared.len()).filter(|&i| self.shared[i].id.is_some_and(|id| now.contains(&id))).collect();
        let order: Vec<u64> = slots.iter().filter_map(|&i| self.shared[i].id).collect();
        let want: Vec<u64> = now.iter().copied().filter(|id| order.contains(id)).collect();
        if order != want {
            let moved: Vec<_> = want.iter().filter_map(|id| self.shared.iter().find(|s| s.id == Some(*id)).cloned()).collect();
            for (i, w) in slots.into_iter().zip(moved) {
                self.shared[i] = w;
            }
            crate::debuglog::log(format!("session: window {c}: workspaces moved"));
            changed = true;
        }
        self.seen.insert(c, now);
        if changed {
            crate::debuglog::log(format!("session: shared workspaces changed by window {c}: {}", self.shared.len()));
            for w in self.sharing.clone() {
                self.share_to(w);
            }
        }
    }

    /// Its workspaces window `c` does not show: those of the other
    /// windows (said to be shown elsewhere), those of windows gone, and
    /// its panes in no workspace, as one.
    fn listing(&self, c: u64) -> ToClient {
        use crate::persist::{ids_in_order, Session, Spec, WorkspaceSpec};
        let mut workspaces = Vec::new();
        let mut named: Vec<u64> = Vec::new();
        // The quake window's workspace is its own: another window is never
        // offered it to open, open or not (its terminals are listed, and any
        // can be taken into a workspace of another's).
        let quake = |w: u64| super::is_quake(w);
        let asker_quake = self.names.get(&c).is_some_and(|w| quake(*w));
        let asker_shares = self.sharing.contains(&c);
        let from_windows = self.layouts.iter().filter(|(w, _)| **w != c).map(|(w, l)| (l, true, self.names.get(w).is_some_and(|n| quake(*n))));
        let from_left = self.left.iter().map(|(name, l)| (l, false, quake(*name)));
        for (text, elsewhere, theirs) in from_windows.chain(from_left) {
            let kept = theirs && !asker_quake;
            let Ok(session) = toml::from_str::<Session>(text) else { continue };
            for ws in session.workspaces {
                let Some(layout) = &ws.layout else { continue };
                let ids: Vec<u64> = ids_in_order(layout).into_iter().filter(|id| self.panes.contains_key(id)).collect();
                // Gone, or this window's already (a shared one, in its bar).
                let shared = asker_shares && ws.id.is_some_and(|id| self.shared.iter().any(|s| s.id == Some(id)));
                if shared || ids.is_empty() || ids.iter().all(|id| self.panes.get(id).is_some_and(|p| p.viewers.contains(&c))) {
                    named.extend(&ids);
                    continue;
                }
                named.extend(&ids);
                // Shown elsewhere only if its panes are a live window's.
                let shown = kept || elsewhere && ids.iter().any(|id| self.panes.get(id).is_some_and(|p| p.viewers.iter().any(|v| *v != c)));
                workspaces.push(Listed { spec: toml::to_string(&ws).unwrap_or_default(), panes: ids, elsewhere: shown, label: String::new(), running: false });
            }
        }
        let mut loose: Vec<u64> = self.panes.iter().filter(|(id, p)| p.viewers.is_empty() && !named.contains(id)).map(|(id, _)| *id).collect();
        loose.sort();
        // Panes in no workspace, each on its own: what it runs, or where.
        for id in loose {
            let Some(p) = self.panes.get(&id) else { continue };
            let proc = p.pty.proc();
            let label = if proc.busy && !proc.fg.is_empty() { proc.fg.clone() } else { crate::persist::shorten(std::path::Path::new(&proc.cwd)) };
            let spec = Spec::Pane { cmd: String::new(), cwd: None, empty: false, id: Some(id), host: None, key: None };
            let ws = WorkspaceSpec { layout: Some(spec), ..Default::default() };
            workspaces.push(Listed { spec: toml::to_string(&ws).unwrap_or_default(), panes: vec![id], elsewhere: false, label, running: proc.busy });
        }
        // What each terminal runs now, and where: one another window shows
        // named as it is.
        let procs = self.panes.iter().map(|(id, p)| {
            let proc = p.pty.proc();
            (*id, proc.fg.clone(), proc.busy, crate::persist::shorten(std::path::Path::new(&proc.cwd)))
        }).collect();
        let titles = self.panes.iter().filter(|(_, p)| !p.title.trim().is_empty()).map(|(id, p)| (*id, p.title.clone())).collect();
        ToClient::Listing { workspaces, procs, titles }
    }

    /// Panes window `c` takes to show: those no other window has. Their
    /// workspace, if a window gone left it, is the taker's now.
    fn take(&mut self, c: u64, panes: &[u64]) -> ToClient {
        let window = self.names.get(&c).copied().unwrap_or(0);
        let mut held = Vec::new();
        // Shown here too, whatever other windows show them.
        for id in panes {
            let Some(p) = self.panes.get_mut(id) else { continue };
            p.add_viewer(c, window);
            // Told again on the next tick, to the new window as well: what
            // runs in front, its folder, how it reads keys (told only when
            // they change, so it would wait for the next change).
            p.proc = None;
            p.raw = None;
            held.push(p.held(*id));
        }
        // Shared terminals are in every sharing window's layout, and take
        // no window gone's workspace with them.
        let shared = self.shared_panes();
        let taken: Vec<u64> = held.iter().map(|h| h.pane).filter(|id| !shared.contains(id)).collect();
        // The quake window's kept for it: shown here as Quake, they are still its.
        self.left.retain(|(w, l)| {
            super::is_quake(*w) ||
            toml::from_str::<crate::persist::Session>(l).map_or(true, |s| !s.workspaces.iter().any(|w| w.layout.as_ref().is_some_and(|l| crate::persist::ids_in_order(l).iter().any(|id| taken.contains(id)))))
        });
        ToClient::Taken { panes: self.lean(c, held) }
    }

    /// Every window's workspaces, and those left, as one session, and each
    /// window's on its own as well: saved, to be offered back after the
    /// machine restarts, each window as it was. The quake window's go with
    /// the first window's (it is placed by its settings).
    fn save(&self) {
        if !self.main_seen {
            return;
        }
        if let Some(mut s) = self.saved() {
            self.add_keys(&mut s);
            s.resume = self.resumes();
            crate::persist::save_session(&s);
        }
    }

    /// What each pane's program is resumed with after a restart (an agent's
    /// session: see resume.rs), by the pane's key.
    fn resumes(&self) -> std::collections::BTreeMap<String, String> {
        let rules = crate::resume::rules(&crate::persist::load_config().resume);
        let mut out = std::collections::BTreeMap::new();
        for p in self.panes.values() {
            let Some(key) = p.key.clone().or_else(|| pane_key(p.pty.pid)) else { continue };
            let pgrp = p.pty.pgrp();
            if let Some(cmd) = crate::resume::of_pane(p.pty.pid, pgrp, &key, &rules) {
                out.insert(key, cmd);
            }
        }
        out
    }

    /// Each of this machine's panes in it with its name for good, as its
    /// shell has it: a window does not know them.
    fn add_keys(&self, s: &mut crate::persist::Session) {
        use crate::persist::Spec;
        fn walk(spec: &mut Spec, key: &impl Fn(u64) -> Option<String>) {
            match spec {
                Spec::Pane { id: Some(id), host: None, key: k, .. } => {
                    if let Some(found) = key(*id) {
                        *k = Some(found);
                    }
                }
                Spec::Across { v: kids, .. } | Spec::Down { h: kids, .. } => kids.iter_mut().for_each(|c| walk(c, key)),
                _ => {}
            }
        }
        let key = |id: u64| self.panes.get(&id).and_then(|p| p.key.clone().or_else(|| pane_key(p.pty.pid)));
        let one = |s: &mut crate::persist::Session| {
            // The saved layout too: it is what a restart opens (draft.rs),
            // and a pane brought back keeps its key, and its program's
            // resume (resume.rs), only by it.
            for w in s.workspaces.iter_mut() {
                for l in [w.layout.as_mut(), w.saved.as_mut()].into_iter().flatten() {
                    walk(l, &key);
                }
            }
            if let Some(r) = s.roamer.as_mut() {
                walk(&mut r.layout, &key);
            }
            for p in s.popouts.iter_mut() {
                walk(p, &key);
            }
        };
        one(s);
        for w in s.windows.iter_mut() {
            one(w);
        }
    }

    /// The session as saved (see save).
    fn saved(&self) -> Option<crate::persist::Session> {
        use crate::persist::Session;
        // The shared workspaces once, from the session's list; each window's
        // layout less them, what it showed of them by its id.
        let ids: Vec<u64> = self.shared.iter().filter_map(|w| w.id).collect();
        let own = |text: &str| -> Option<Session> {
            let mut s = toml::from_str::<Session>(text).ok()?;
            let showing = s.workspaces.get(s.current).and_then(|w| w.id).filter(|id| ids.contains(id));
            let current = s.current;
            let mut kept = 0;
            let mut at = 0;
            s.workspaces = std::mem::take(&mut s.workspaces)
                .into_iter()
                .enumerate()
                .filter(|(i, w)| {
                    let keep = !w.id.is_some_and(|id| ids.contains(&id));
                    if keep {
                        if *i == current {
                            at = kept;
                        }
                        kept += 1;
                    }
                    keep
                })
                .map(|(_, w)| w)
                .collect();
            s.current = at;
            s.current_id = showing.or(s.current_id.filter(|id| ids.contains(id)));
            Some(s)
        };
        // With the shared ones before its own, as a window that restores
        // them all has them.
        let with_shared = |mut s: Session| -> Session {
            let n = self.shared.len();
            s.current = s.current_id.and_then(|id| ids.iter().position(|i| *i == id)).unwrap_or(s.current + n);
            let mut all = self.shared.clone();
            all.extend(std::mem::take(&mut s.workspaces));
            s.workspaces = all;
            s
        };
        let open = self.layouts.iter().map(|(c, l)| (self.names.get(c).copied().unwrap_or(0), l));
        let all: Vec<((u64, bool), Session)> = open.map(|(w, l)| (w, l, true)).chain(self.left.iter().map(|(w, l)| (*w, l, false))).filter_map(|(w, l, open)| own(l).map(|s| ((w, open), s))).collect();
        // Each workspace once, and no window with nothing of its own.
        let all: Vec<(u64, Session)> = distinct(all, |i, (_, open)| i == 0 || *open).into_iter().map(|((w, _), s)| (w, s)).collect();
        if all.is_empty() && self.shared.is_empty() {
            return None;
        }
        // Every window's together (all an older jot reads): the first's, the
        // others' workspaces and pop-outs after.
        let mut s = all.first().map(|(_, s)| s.clone()).unwrap_or_default();
        for (_, o) in all.iter().skip(1) {
            s.workspaces.extend(o.workspaces.iter().cloned());
            s.popouts.extend(o.popouts.iter().cloned());
            if s.roam.is_none() {
                s.roam = o.roam.clone();
            }
            if s.roamer.is_none() {
                s.roamer = o.roamer.clone();
            }
        }
        let mut s = with_shared(s);
        // And each window on its own, to be opened as it was: the first with
        // the shared ones, which every other gets from the session.
        let mut groups: Vec<(u64, Session)> = all.iter().filter(|(w, _)| !super::is_quake(*w)).filter(|(_, s)| !s.workspaces.is_empty() || !s.popouts.is_empty() || s.roamer.is_some() || s.current_id.is_some() || s.window.is_some()).cloned().collect();
        groups.sort_by_key(|(w, _)| *w);
        if groups.len() > 1 {
            let first = groups.remove(0).1;
            let mut first = with_shared(first);
            for (_, q) in all.iter().filter(|(w, _)| *w == super::QUAKE_WINDOW) {
                first.workspaces.extend(q.workspaces.iter().cloned());
            }
            s.windows = std::iter::once(first).chain(groups.into_iter().map(|(_, s)| s)).collect();
        }
        Some(s)
    }

    fn info(&self) -> ToClient {
        let names = merge(self.layouts.values().map(String::as_str).chain(self.left.iter().map(|(_, l)| l.as_str()))).map(|s| s.workspaces.iter().map(|w| w.name.clone()).filter(|n| !n.is_empty()).collect::<Vec<_>>().join(", ")).unwrap_or_default();
        let list = self
            .windows
            .iter()
            .map(|c| {
                // The workspace it shows now.
                let names = self.layouts.get(c).and_then(|l| toml::from_str::<crate::persist::Session>(l).ok()).and_then(|s| s.workspaces.get(s.current.min(s.workspaces.len().saturating_sub(1))).map(|w| w.name.clone())).unwrap_or_default();
                let panes = self.panes.values().filter(|p| p.viewers.contains(c)).count() as u32;
                (self.abouts.get(c).cloned().unwrap_or_default(), names, panes)
            })
            .collect();
        let free = self.panes.values().filter(|p| p.viewers.is_empty()).count() as u32;
        ToClient::Info { attached: !self.windows.is_empty(), panes: self.panes.len() as u32, names, version: crate::version(), windows: self.windows.len() as u32, free, list, detail: self.detail() }
    }

    /// The desktop window `c`'s new pane is given: the window's own,
    /// when it is on one; else this machine's, when it has one (a window
    /// on another machine, through `jot bridge`, has none of its own).
    fn desktop(&mut self, c: u64) -> Env {
        match self.conns.get(&c).and_then(|k| desktop_of(k.stream())) {
            Some((false, env)) => {
                self.desktop = Some(env.clone());
                return env;
            }
            // Over `ssh -X`: its own, but not the machine's.
            Some((true, env)) => return env,
            None => {}
        }
        if self.desktop.is_none() {
            self.desktop = find_desktop();
        }
        self.desktop.clone().unwrap_or_default()
    }

    /// A new pane for window `c`: its name and its shell's process id (-1 if
    /// it could not start).
    fn spawn(&mut self, tx: &Sender<Ev>, c: u64, cmd: String, cwd: String, cols: u16, rows: u16, px: (u32, u32), key: String) -> (u64, i32) {
        let pane = self.next_pane;
        self.next_pane += 1;
        let mut desktop = self.desktop(c);
        // Its name for good, in its shell's environment: the one it had
        // before a restart, else a new one. Read back from there to be
        // saved after jot restart (see pane_key); kept as well, since read
        // back at once it is not there yet (the shell not exec'd).
        let key = if valid_key(&key) { key } else { new_key() };
        if let Ok(k) = std::ffi::CString::new(key.clone()) {
            desktop.push((std::ffi::CString::from(c"JOT_PANE_KEY"), Some(k)));
        }
        let number = self.free_number();
        let pid = match Local::spawn(&cmd, Path::new(&cwd), cols, rows, px, &desktop) {
            Ok(pty) => {
                let pid = pty.pid;
                let keys = start_io(tx, pane, &pty);
                let mut log = Log::default();
                log.size(cols, rows);
                self.panes.insert(pane, Pane { key: Some(key.clone()), pty, keys, cmd, log, raw: None, tail: Vec::new(), at_prompt: false, queue: Queue::default(), tee: None, proc: None, viewers: vec![c], windows: vec![self.names.get(&c).copied().unwrap_or(0)], sizes: HashMap::from([(c, (cols, rows, px))]), size: (cols, rows, px), owner: Some(c), owner_sized: true, number, title: String::new() });
                pid
            }
            Err(e) => {
                eprintln!("jot serve: could not start a shell: {e}");
                -1
            }
        };
        (pane, pid)
    }

    fn tee(&mut self, pane: u64, state: TeeState) {
        let Some(p) = self.panes.get_mut(&pane) else { return };
        let path = PathBuf::from(&state.path);
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        match std::fs::OpenOptions::new().create(true).append(true).open(&path) {
            Ok(file) => p.tee = Some(Tee { state, file, told: 0 }),
            Err(e) => self.tell(pane, ToClient::TeeEnd { pane, lines: 0, error: e.to_string() }),
        }
    }
}

/// `jot serve PATH`: the session, until its last pane ends. With a
/// handover file, the session the server before this one (in this same
/// process) handed over: its panes and socket taken up as they were.
pub fn run(path: &Path, handover: Option<&Path>, boot: bool, stay: bool) {
    STAY.store(boot || stay, Ordering::Relaxed);
    use std::os::fd::{AsRawFd, FromRawFd};
    unsafe {
        libc::signal(libc::SIGHUP, libc::SIG_IGN);
    }
    let (tx, rx) = channel::<Ev>();
    let (mut s, listener) = match handover.map(|f| resume(f, &tx)) {
        Some(Ok((s, fd))) => (s, unsafe { UnixListener::from_raw_fd(fd) }),
        Some(Err(e)) => {
            eprintln!("jot serve: could not take up the session handed over: {e}");
            return;
        }
        // A session started afresh: the last one kept apart first, for jot
        // restore, whatever this one saves over session.toml.
        // Started by the machine: not over one running (a window's), and its
        // socket, left from before the restart, taken.
        None if boot && UnixStream::connect(path).is_ok() => {
            crate::debuglog::log("session: one runs already; not started at boot");
            return;
        }
        None => match {
            crate::persist::keep_last_session();
            if boot {
                let _ = std::fs::remove_file(path);
                // Its folder, emptied with the rest of /run by the restart,
                // is there only once a window has made it: none has yet.
                if let Some(dir) = path.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
            }
            UnixListener::bind(path)
        } {
            Ok(l) => (Server { panes: HashMap::new(), conns: HashMap::new(), windows: Vec::new(), layouts: HashMap::new(), names: HashMap::new(), left: Vec::new(), next_pane: 1, desktop: None, abouts: HashMap::new(), shared: Vec::new(), sharing: Vec::new(), seen: HashMap::new(), changed_by: HashMap::new(), numbering: Vec::new(), reopening: Vec::new(), reopen: None, projecting: Vec::new(), told_projects: HashMap::new(), projects_due: true, afar: Vec::new(), lean: Vec::new(), main_seen: false }, l),
            Err(e) => {
                eprintln!("jot serve: {}: {e}", path.display());
                // Said as a failure: jot.service tries again.
                std::process::exit(1);
            }
        },
    };
    // At boot, the last session back, its terminals with no window.
    // What is always open with it, or alone (keep.rs).
    if boot && handover.is_none() {
        let config = crate::persist::load_config();
        let last = (config.restore != "never").then(|| std::fs::read_to_string(crate::persist::last_session_path()).ok()).flatten().and_then(|t| toml::from_str(&t).ok());
        if let Some(last) = crate::keep::with_kept(last, &config) {
            s.bring_back(&tx, last);
        }
    }
    // The config's workspaces always open, looked after from here on. A
    // session started afresh by a window has them from the window.
    let mut keeper = Keeper::default();
    if handover.is_none() {
        keeper.known = crate::keep::read().unwrap_or_default().iter().flat_map(pairs).filter(|(d, _)| d.is_dir()).collect();
    }
    // What each pane's program is resumed with, as last looked at.
    let mut resumed = std::collections::BTreeMap::new();
    let listener_fd = listener.as_raw_fd();
    {
        let tx = tx.clone();
        std::thread::spawn(move || {
            for s in listener.incoming().flatten() {
                if tx.send(Ev::Conn(s)).is_err() {
                    break;
                }
            }
        });
    }
    {
        let tx = tx.clone();
        std::thread::spawn(move || {
            while tx.send(Ev::Tick).is_ok() {
                std::thread::sleep(Duration::from_millis(100));
            }
        });
    }
    let mut next_conn = 0u64;
    let started = Instant::now();
    let mut ticks: u64 = 0;
    // jot in a browser: the machine's own session's only, not one by
    // another socket (a test's).
    let mut web = (path == super::socket()).then(crate::webhost::Host::default);
    // Its door for devices elsewhere (reach/gate.rs): the machine's own
    // session's only, as the browser's.
    let mut gate = (path == super::socket()).then(crate::reach::gate::Host::default);
    let mut pending_ev: Option<Ev> = None;
    let mut coalesce_buf: Vec<u8> = Vec::new();
    let mut tick_ids: Vec<u64> = Vec::new();
    while let Some(ev) = pending_ev.take().or_else(|| rx.recv().ok()) {
        match ev {
            Ev::Conn(stream) => {
                super::tune_socket(&stream);
                next_conn += 1;
                let c = next_conn;
                let Ok(r) = stream.try_clone() else { continue };
                s.conns.insert(c, super::conn::Conn::new(stream));
                let tx = tx.clone();
                std::thread::spawn(move || {
                    use std::io::BufRead;
                    let mut r = io::BufReader::with_capacity(64 * 1024, r);
                    loop {
                        // Fast zero-intermediate-alloc path for ToServer::Input (tag 2)
                        // when the complete frame is already in BufReader (every keystroke!).
                        let buf = match r.fill_buf() {
                            Ok([]) | Err(_) => break,
                            Ok(b) => b,
                        };
                        if buf.len() >= 17 && buf[4] == 2 {
                            let len = u32::from_le_bytes(buf[0..4].try_into().unwrap()) as usize;
                            let pane = u64::from_le_bytes(buf[5..13].try_into().unwrap());
                            let blen = u32::from_le_bytes(buf[13..17].try_into().unwrap()) as usize;
                            if len >= 13 && 1 + 12 + blen == len && 17 + blen <= buf.len() {
                                let bytes = buf[17..17 + blen].to_vec();
                                r.consume(17 + blen);
                                if tx.send(Ev::Said(c, ToServer::Input { pane, bytes })).is_err() {
                                    return;
                                }
                                continue;
                            }
                        }
                        let Ok(f) = read_frame(&mut r) else { break };
                        match ToServer::decode(&f) {
                            Ok(m) => {
                                if tx.send(Ev::Said(c, m)).is_err() {
                                    return;
                                }
                            }
                            Err(_) => break,
                        }
                    }
                    let _ = tx.send(Ev::Left(c));
                });
            }
            // `jot start`: in no window. The last session first, when nothing
            // has brought it back yet, as at boot.
            Ev::Said(c, ToServer::Start { cmd, cwd, name }) => {
                if !s.main_seen {
                    let config = crate::persist::load_config();
                    let last = (config.restore != "never" && s.panes.is_empty()).then(|| std::fs::read_to_string(crate::persist::last_session_path()).ok()).flatten().and_then(|t| toml::from_str(&t).ok());
                    if let Some(last) = crate::keep::with_kept(last, &config) {
                        s.bring_back(&tx, last);
                    }
                    s.main_seen = true;
                }
                let dir = crate::keep::clean(Path::new(&cwd));
                let w = crate::keep::Keep { name: name.clone(), ..crate::keep::Keep::new(&cwd, "") };
                // Named: a workspace of its own, not beside the folder's.
                let here = if name.is_empty() { s.terminals_in(&dir) } else { Vec::new() };
                let run = format!("{cmd}; exec env JOT_RESUMED=1 \"$SHELL\"");
                let pane = s.open_beside(&tx, &w, &dir, &run, &here);
                let pid = pane.and_then(|p| s.panes.get(&p)).map_or(0, |p| p.pty.pid);
                crate::debuglog::log(format!("session: jot start in {cwd}: {cmd}"));
                for w in s.sharing.clone() {
                    s.share_to(w);
                }
                s.save();
                s.send(c, ToClient::Spawned { pane: pane.unwrap_or(0), pid });
            }
            Ev::Said(c, ToServer::Peek) => {
                let info = s.info();
                s.send(c, info);
                if let Some(st) = s.conns.remove(&c) {
                    let _ = st.shutdown(std::net::Shutdown::Both);
                }
            }
            // `jot restart`: each window that can, told to close and
            // open again as the jot at `exe`.
            Ev::Said(_, ToServer::Reopen { exe }) => {
                crate::debuglog::log(format!("session: reopening the windows here as {exe}"));
                let mut told = Vec::new();
                // Not windows on other machines (their own jot and session).
                let here: Vec<u64> = s.reopening.iter().copied().filter(|w| !s.afar.contains(w)).collect();
                for w in here {
                    told.extend(s.names.get(&w));
                    s.send(w, ToClient::Reopen { exe: exe.clone() });
                }
                s.reopen = Some((exe, Instant::now(), told));
            }
            // `jot restart`: what the panes printed meanwhile passed on
            // first, then the server swapped for the jot installed now.
            Ev::Said(c, ToServer::Restart { exe }) => {
                // No terminal read from here on: what each had read comes, the
                // rest waits in it. (It went on as long as any printed.)
                crate::pty::HOLD.store(true, Ordering::Release);
                while let Ok(ev) = rx.recv_timeout(Duration::from_millis(30)) {
                    match ev {
                        Ev::Out(id, b) => s.output(id, &b),
                        Ev::Ended(id) => {
                            s.tell(id, ToClient::Exit { pane: id });
                            s.panes.remove(&id);
                        }
                        // A window that connected meanwhile reaches the new
                        // server instead, as it tries again.
                        _ => {}
                    }
                }
                crate::pty::reap();
                s.send(c, ToClient::Restarting);
                let e = s.handover(&exe, listener_fd, path);
                crate::pty::HOLD.store(false, Ordering::Release);
                eprintln!("jot serve: could not restart as {exe}: {e}");
            }
            Ev::Said(c, ToServer::Hello { proto, window, again, want, about, caps }) => {
                if proto != PROTO {
                    s.send(c, ToClient::Refused { why: format!("protocol {PROTO} here, {proto} in the window") });
                    if let Some(st) = s.conns.remove(&c) {
                        let _ = st.shutdown(std::net::Shutdown::Both);
                    }
                    continue;
                }
                if !s.windows.contains(&c) {
                    s.windows.push(c);
                }
                s.names.insert(c, window);
                s.abouts.insert(c, about);
                if caps & super::CAN_NUMBER != 0 && !s.numbering.contains(&c) {
                    s.numbering.push(c);
                }
                if caps & super::CAN_REOPEN != 0 && !s.reopening.contains(&c) {
                    s.reopening.push(c);
                }
                if caps & super::LEAN != 0 && !s.lean.contains(&c) {
                    s.lean.push(c);
                }
                if caps & super::FROM_AFAR != 0 && !s.afar.contains(&c) {
                    s.afar.push(c);
                }
                if caps & super::CAN_PROJECT != 0 && !s.projecting.contains(&c) {
                    s.projecting.push(c);
                    s.projects_due = true;
                }
                if caps & super::CAN_SHARE != 0 && !s.sharing.contains(&c) {
                    s.sharing.push(c);
                }
                if again {
                    s.welcome_back(c, window, &want);
                    // Back from the swap after the others were told.
                    let can = caps & super::CAN_REOPEN != 0 && caps & super::FROM_AFAR == 0;
                    let late = s.reopen.as_mut().filter(|(_, at, told)| can && at.elapsed() < Duration::from_secs(90) && !told.contains(&window)).map(|(exe, _, told)| {
                        told.push(window);
                        exe.clone()
                    });
                    if let Some(exe) = late {
                        s.send(c, ToClient::Reopen { exe });
                    }
                } else {
                    s.welcome(c);
                }
                s.tell_numbers(Some(c));
            }
            Ev::Said(c, m) if s.windows.contains(&c) => match m {
                ToServer::Spawn { cmd, cwd, cols, rows, px, key } => {
                    let (pane, pid) = s.spawn(&tx, c, cmd, cwd, cols, rows, px, key);
                    s.send(c, ToClient::Spawned { pane, pid });
                    s.tell_numbers(None);
                }
                // Typed into from a window: the size that window gives it, first.
                ToServer::Input { pane, bytes } => {
                    if let Some(p) = s.panes.get_mut(&pane) {
                        let resized = p.size_for(c, &s.afar, true);
                        p.keys.send(bytes);
                        if resized {
                            let m = p.size_msg(pane);
                            s.tell(pane, m);
                        }
                    }
                }
                ToServer::Resize { pane, cols, rows, px } => {
                    if let Some(p) = s.panes.get_mut(&pane) {
                        p.sizes.insert(c, (cols, rows, px));
                        if p.owner == Some(c) {
                            p.owner_sized = false;
                        }
                        if p.size_for(c, &s.afar, false) {
                            let m = p.size_msg(pane);
                            s.tell(pane, m);
                        } else if p.size != (cols, rows, px) {
                            // Not its to give (another window was typed into
                            // last, or a window here gives it): told the size
                            // it is, to draw it at that.
                            let m = p.size_msg(pane);
                            s.send(c, m);
                        }
                    }
                }
                ToServer::Close { pane } => {
                    // Dropped: its shell hung up on. Said in the log, with whose
                    // window: a terminal ended by a window is otherwise not seen.
                    // Always said (serve.log): a shell ended by a window is
                    // otherwise not seen, and a wrong one is found out only
                    // after the fact.
                    if let Some(p) = s.panes.get(&pane) {
                        let shows = p.viewers.contains(&c);
                        crate::debuglog::always(format!("session: pane {pane} ({}, pid {}) ended by window {:x} ({}){}", p.pty.proc().fg, p.pty.pid, s.names.get(&c).copied().unwrap_or(0), s.abouts.get(&c).map_or("", String::as_str), if shows { "" } else { ", which did not show it" }));
                    }
                    s.panes.remove(&pane);
                    s.tell_numbers(None);
                }
                ToServer::Layout { text } => {
                    if s.sharing.contains(&c) {
                        s.take_shared(c, &text);
                    }
                    s.layouts.insert(c, text);
                    s.save();
                }
                ToServer::Tee { pane, tee } => s.tee(pane, tee),
                ToServer::TeeStop { pane } => {
                    if let Some(t) = s.panes.get_mut(&pane).and_then(|p| p.tee.take()) {
                        s.send(c, ToClient::TeeEnd { pane, lines: t.state.lines, error: String::new() });
                    }
                }
                ToServer::Queue { pane, queue } => {
                    if let Some(p) = s.panes.get_mut(&pane) {
                        p.queue = queue;
                    }
                    s.fire(pane);
                }
                ToServer::Signal { pane, sig, job } => {
                    if let Some(p) = s.panes.get(&pane) {
                        let who = if job { unsafe { libc::tcgetpgrp(p.pty.fd) } } else { p.pty.pid };
                        // Never the server's own group, nor every process.
                        if who > 1 {
                            unsafe { libc::kill(-who, sig) };
                        }
                    }
                }
                ToServer::List => {
                    let listing = s.listing(c);
                    s.send(c, listing);
                }
                ToServer::Take { panes } => {
                    let taken = s.take(c, &panes);
                    s.send(c, taken);
                    s.tell_sizes(c, &panes);
                }
                ToServer::Release { pane } => {
                    // Let go: no longer one of the window's, to be given back
                    // when it reaches the session again (only what it shows
                    // is).
                    let name = s.names.get(&c).copied();
                    if let Some(p) = s.panes.get_mut(&pane) {
                        p.windows.retain(|w| Some(*w) != name);
                        if p.drop_viewer(c, &s.afar) {
                            let m = p.size_msg(pane);
                            s.tell(pane, m);
                        }
                    }
                }
                // A window's renumbering (a row moved in its sidebar): taken,
                // and told to every window.
                ToServer::Renumber { numbers } => {
                    s.renumber(&numbers);
                    s.tell_numbers(None);
                }
                // A terminal named by a window on another machine: kept as a
                // window here keeps the names given in it (this machine's
                // names file), every window told.
                ToServer::Name { pane, name } => {
                    let mut names = crate::persist::load_term_names();
                    names.retain(|(h, sid, _)| !(h.is_empty() && *sid == pane));
                    if !name.trim().is_empty() {
                        names.push((String::new(), pane, name.trim().to_string()));
                    }
                    crate::persist::save_term_names(&names);
                    s.projects_due = true;
                }
                ToServer::Hello { .. } | ToServer::Peek | ToServer::Restart { .. } | ToServer::Reopen { .. } | ToServer::Start { .. } => {}
            },
            Ev::Said(..) => {}
            Ev::Left(c) => {
                s.conns.remove(&c);
                if let Some(i) = s.windows.iter().position(|w| *w == c) {
                    s.windows.remove(i);
                    // Its panes and workspaces, for the next window; none if
                    // all its panes ended.
                    let mut any = false;
                    let mut resized = Vec::new();
                    for (id, p) in s.panes.iter_mut().filter(|(_, p)| p.viewers.contains(&c)) {
                        if p.drop_viewer(c, &s.afar) {
                            resized.push(p.size_msg(*id));
                        }
                        any = true;
                    }
                    for m in resized {
                        if let ToClient::Size { pane, .. } = m {
                            s.tell(pane, m);
                        }
                    }
                    let name = s.names.remove(&c).unwrap_or(0);
                    let about = s.abouts.remove(&c).unwrap_or_default();
                    s.sharing.retain(|w| *w != c);
                    s.numbering.retain(|w| *w != c);
                    s.reopening.retain(|w| *w != c);
                    s.projecting.retain(|w| *w != c);
                    s.afar.retain(|w| *w != c);
                    s.lean.retain(|w| *w != c);
                    s.told_projects.remove(&c);
                    s.seen.remove(&c);
                    // A browser's tab leaves nothing to open again: it comes back
                    // as a tab, with the workspaces the session shares.
                    if let Some(l) = s.layouts.remove(&c).filter(|_| any && !about.ends_with(" · browser")) {
                        s.left.push((name, l));
                    }
                    s.save();
                    if s.panes.is_empty() && s.windows.is_empty() && !stays() {
                        break;
                    }
                }
            }
            Ev::Out(id, b) => {
                // Coalesce immediately-available output chunks for the same pane
                // up to 256 KB using a persistent buffer (zero reallocs under burst).
                const COALESCE_CAP: usize = 256 * 1024;
                if b.len() < COALESCE_CAP {
                    match rx.try_recv() {
                        Ok(Ev::Out(next_id, next_b)) if next_id == id => {
                            coalesce_buf.clear();
                            coalesce_buf.extend_from_slice(&b);
                            coalesce_buf.extend_from_slice(&next_b);
                            while coalesce_buf.len() < COALESCE_CAP {
                                match rx.try_recv() {
                                    Ok(Ev::Out(nid, nb)) if nid == id => coalesce_buf.extend_from_slice(&nb),
                                    Ok(other) => {
                                        pending_ev = Some(other);
                                        break;
                                    }
                                    Err(_) => break,
                                }
                            }
                            s.output(id, &coalesce_buf);
                        }
                        Ok(other) => {
                            pending_ev = Some(other);
                            s.output(id, &b);
                        }
                        Err(_) => s.output(id, &b),
                    }
                } else {
                    s.output(id, &b);
                }
            }
            Ev::Ended(id) => {
                s.tell(id, ToClient::Exit { pane: id });
                s.panes.remove(&id);
                s.tell_numbers(None);
                crate::pty::reap();
                if s.panes.is_empty() && s.windows.is_empty() && !stays() {
                    break;
                }
            }
            Ev::Tick => {
                if let Some(w) = web.as_mut().filter(|_| ticks % 10 == 0) {
                    w.check();
                }
                if let Some(g) = gate.as_mut().filter(|_| ticks % 10 == 0) {
                    g.check();
                }
                crate::pty::reap();
                tick_ids.clear();
                tick_ids.extend(s.panes.keys().copied());
                for &id in &tick_ids {
                    let (want_fire, mode, proc, lines) = {
                        let Some(p) = s.panes.get_mut(&id) else { continue };
                        let want_fire = p.at_prompt && !p.queue.paused && !p.queue.items.is_empty();
                        if p.viewers.is_empty() {
                            (want_fire, None, None, None)
                        } else {
                            let raw = p.pty.raw();
                            let mode = (p.raw != Some(raw)).then(|| {
                                p.raw = Some(raw);
                                ToClient::Mode { pane: id, raw }
                            });
                            let now = p.pty.proc();
                            let proc = (p.proc.as_ref() != Some(&now)).then(|| {
                                p.proc = Some(now.clone());
                                ToClient::Proc { pane: id, proc: now }
                            });
                            let lines = p.tee.as_mut().filter(|t| t.told != t.state.lines).map(|t| {
                                t.told = t.state.lines;
                                ToClient::TeeLines { pane: id, lines: t.state.lines }
                            });
                            (want_fire, mode, proc, lines)
                        }
                    };
                    if want_fire {
                        s.fire(id);
                    }
                    for m in [mode, proc, lines].into_iter().flatten() {
                        s.tell(id, m);
                    }
                }
                // Each terminal's project and name, as this machine has them,
                // to the windows that show them: once a second, what changed.
                ticks += 1;
                if s.projects_due || ticks % 10 == 0 {
                    s.projects_due = false;
                    s.tell_projects();
                }
                if ticks % 20 == 19 && s.main_seen {
                    s.keep(&tx, &mut keeper);
                }
                // An agent started, or on to another conversation, since the
                // session was last saved (a layout changed): saved now. Not
                // for one gone, which may be the machine going down.
                if ticks % 100 == 99 {
                    let now = s.resumes();
                    if now.iter().any(|(k, c)| resumed.get(k) != Some(c)) {
                        s.save();
                    }
                    resumed = now;
                }
                // Started but never taken up: nothing to keep it, but a
                // browser that may come.
                if !stays() && !web.as_ref().is_some_and(|w| w.on()) && s.windows.is_empty() && s.panes.is_empty() && started.elapsed() > Duration::from_secs(30) {
                    break;
                }
            }
        }
    }
    let _ = std::fs::remove_file(path);
    // Its last terminal ended, with no window: the session is over. With
    // jot in the browser on, one starts afresh in its place, for there to
    // be something at that address.
    if web.is_some_and(|w| w.on()) {
        use std::os::unix::process::CommandExt;
        let exe = std::env::current_exe().map(|e| e.to_string_lossy().trim_end_matches(" (deleted)").to_string()).unwrap_or_else(|_| "jot".into());
        crate::debuglog::log("session: over; one afresh, for the browser");
        let e = std::process::Command::new(exe).arg("serve").arg(path).exec();
        crate::debuglog::log(format!("session: not started afresh: {e}"));
    }
}

/// Sessions' workspaces, one after another: several windows' layouts as
/// one. None when there are none.
fn merge<'a>(texts: impl Iterator<Item = &'a str>) -> Option<crate::persist::Session> {
    let mut out: Option<crate::persist::Session> = None;
    for s in texts.filter_map(|t| toml::from_str::<crate::persist::Session>(t).ok()) {
        match &mut out {
            None => out = Some(s),
            Some(o) => {
                o.workspaces.extend(s.workspaces);
                o.popouts.extend(s.popouts);
                if o.roam.is_none() {
                    o.roam = s.roam;
                }
                if o.roamer.is_none() {
                    o.roamer = s.roamer;
                }
            }
        }
    }
    out
}

/// What a pane's programs need of the desktop: the display, the session's
/// bus and what kind it is. The session has them as whatever started it
/// had them, and that may have been an SSH login (`jot bridge`, a
/// `jot restart` over SSH), with none: a pane is given the machine's own.
const DESKTOP: [&str; 8] = ["DISPLAY", "WAYLAND_DISPLAY", "XAUTHORITY", "XDG_SESSION_TYPE", "XDG_CURRENT_DESKTOP", "XDG_SESSION_DESKTOP", "DESKTOP_SESSION", "DBUS_SESSION_BUS_ADDRESS"];

type Env = Vec<(std::ffi::CString, Option<std::ffi::CString>)>;

/// A pane's name for good: 16 hex digits (anything else asked for is not
/// taken, and a new one given).
fn valid_key(key: &str) -> bool {
    key.len() == 16 && key.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn new_key() -> String {
    let mut b = [0u8; 8];
    let got = unsafe { libc::getrandom(b.as_mut_ptr().cast(), b.len(), 0) };
    if got != b.len() as isize {
        // No randomness to be had: the time and a count will do.
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0);
        b = (t ^ N.fetch_add(1, std::sync::atomic::Ordering::Relaxed).rotate_left(48) ^ std::process::id() as u64).to_le_bytes();
    }
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// The name for good a pane's shell was started with (JOT_PANE_KEY), read
/// from its environment: a jot restarted (`jot restart`) knows it as well.
fn pane_key(pid: i32) -> Option<String> {
    let raw = std::fs::read(format!("/proc/{pid}/environ")).ok()?;
    raw.split(|b| *b == 0).find_map(|kv| kv.strip_prefix(b"JOT_PANE_KEY=")).map(|v| String::from_utf8_lossy(v).into_owned()).filter(|k| valid_key(k))
}

/// A desktop, as a process's environment has it: whether it came over
/// SSH (`ssh -X`), and the names above, set or not. None off a desktop.
fn desktop_in(raw: &[u8]) -> Option<(bool, Env)> {
    let vars: HashMap<&[u8], &[u8]> = raw.split(|b| *b == 0).filter_map(|kv| kv.iter().position(|b| *b == b'=').map(|i| (&kv[..i], &kv[i + 1..]))).collect();
    let on = |k: &str| vars.get(k.as_bytes()).is_some_and(|v| !v.is_empty());
    if !on("DISPLAY") && !on("WAYLAND_DISPLAY") {
        return None;
    }
    let env = DESKTOP.iter().filter_map(|k| Some((std::ffi::CString::new(*k).ok()?, vars.get(k.as_bytes()).and_then(|v| std::ffi::CString::new(*v).ok())))).collect();
    Some((on("SSH_CONNECTION"), env))
}

/// The desktop of the process at the other end of `s`, if it is on one:
/// a window here, not `jot bridge` (a window on another machine).
fn desktop_of(s: &UnixStream) -> Option<(bool, Env)> {
    use std::os::fd::AsRawFd;
    let mut cred: libc::ucred = unsafe { std::mem::zeroed() };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    let got = unsafe { libc::getsockopt(s.as_raw_fd(), libc::SOL_SOCKET, libc::SO_PEERCRED, &mut cred as *mut _ as *mut libc::c_void, &mut len) };
    if got != 0 || cred.pid <= 0 {
        return None;
    }
    desktop_in(&std::fs::read(format!("/proc/{}/environ", cred.pid)).ok()?)
}

/// The machine's desktop, as one of this user's processes on it has it
/// (not one over SSH): the oldest, the desktop's session itself, sooner
/// than something started from it since.
fn find_desktop() -> Option<Env> {
    let uid = unsafe { libc::getuid() };
    let mut pids: Vec<u32> = std::fs::read_dir("/proc").ok()?.flatten().filter_map(|e| e.file_name().to_str()?.parse().ok()).collect();
    pids.sort_unstable();
    pids.into_iter().find_map(|pid| {
        use std::os::unix::fs::MetadataExt;
        if std::fs::metadata(format!("/proc/{pid}")).ok()?.uid() != uid {
            return None;
        }
        match desktop_in(&std::fs::read(format!("/proc/{pid}/environ")).ok()?)? {
            (false, env) => Some(env),
            _ => None,
        }
    })
}

/// A pane's terminal read on a thread of its own (its output, then its
/// end, told to the loop) and written to on another: what is typed goes
/// to the returned writer (fast direct write for small interactive input,
/// background thread for large pastes or full buffers).
fn start_io(tx: &Sender<Ev>, pane: u64, pty: &Local) -> KeyWriter {
    let tx2 = tx.clone();
    pty.read_on_thread(pane, move |out| {
        let _ = tx2.send(match out {
            crate::pty::Output::Bytes(id, b) => Ev::Out(id, b),
            _ => Ev::Ended(pane),
        });
    });
    let (keys, rx_keys) = channel::<Vec<u8>>();
    let pending = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let pending2 = pending.clone();
    // Closed on exec: a server swapped for a newer one leaves none behind.
    let fd = unsafe { libc::fcntl(pty.fd, libc::F_DUPFD_CLOEXEC, 0) };
    std::thread::spawn(move || {
        while let Ok(b) = rx_keys.recv() {
            Local::write_fd(fd, &b);
            pending2.fetch_sub(1, Ordering::Release);
        }
        unsafe { libc::close(fd) };
    });
    KeyWriter { tx: keys, pending, fd: pty.fd }
}

impl Log {
    /// A log as `encode` wrote it: its entries kept as they were.
    fn decode(bytes: &[u8]) -> Log {
        let mut log = Log::default();
        let mut first = true;
        for e in super::log_entries(bytes) {
            match e {
                super::Entry::Size(c, r) if first => log.base = (c, r),
                super::Entry::Size(c, r) => log.entries.push_back(Kept::Size(c, r)),
                super::Entry::Time(ms) => log.entries.push_back(Kept::Time(ms)),
                super::Entry::Bytes(b) => {
                    log.bytes += b.len();
                    let has_osc = find(b, b"\x1b]").is_some();
                    if has_osc {
                        log.osc_chunks += 1;
                    }
                    log.entries.push_back(Kept::Bytes { buf: b.to_vec(), start: 0, has_osc });
                }
            }
            first = false;
        }
        log
    }
}

/// What a server hands the newer one it is swapped for (`jot restart`):
/// written to a file, read by the new one before it goes on.
const HANDOVER: &str = "jot-handover-1";

/// File descriptors a handover passes: kept open across exec.
fn keep_on_exec(fd: i32, keep: bool) {
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFD);
        libc::fcntl(fd, libc::F_SETFD, if keep { flags & !libc::FD_CLOEXEC } else { flags | libc::FD_CLOEXEC });
    }
}

impl Server {
    /// The server swapped for the jot at `exe`, in this process (exec):
    /// the shells stay its children, their terminals and the socket are
    /// passed open, and what it keeps of each pane is written for the new
    /// one. The windows are told first, and reach it again. Returns only
    /// if that failed, the server going on as it was (the windows reach
    /// it again all the same).
    fn handover(&mut self, exe: &str, listener: i32, path: &Path) -> io::Error {
        // The windows, told, are let go: their workspaces kept as those of
        // windows gone, for each to take back.
        for c in std::mem::take(&mut self.windows) {
            self.send(c, ToClient::Restarting);
            if let Some(l) = self.layouts.remove(&c) {
                self.left.push((self.names.get(&c).copied().unwrap_or(0), l));
            }
        }
        // Restarting written to each before the swap ends their writers.
        let until = Instant::now() + Duration::from_millis(500);
        for st in self.conns.values() {
            st.drain(until);
        }
        for (_, st) in self.conns.drain() {
            let _ = st.shutdown(std::net::Shutdown::Both);
        }
        self.names.clear();
        self.sharing.clear();
        self.numbering.clear();
        self.reopening.clear();
        self.projecting.clear();
        self.told_projects.clear();
        self.seen.clear();
        for p in self.panes.values_mut() {
            p.viewers.clear();
            p.sizes.clear();
        }
        let mut o = Out::default();
        o.str(HANDOVER).u64(self.next_pane).u32(listener as u32).u32(self.left.len() as u32);
        for (name, l) in &self.left {
            o.u64(*name).str(l);
        }
        o.u32(self.panes.len() as u32);
        for (id, p) in &self.panes {
            o.u64(*id).u32(p.pty.fd as u32).u32(p.pty.pid as u32).str(&p.cmd).bytes(&p.log.encode()).bytes(&p.tail).u8(p.at_prompt as u8).queue(&p.queue);
            match &p.tee {
                Some(t) => o.u8(1).tee(&t.state).u64(t.told),
                None => o.u8(0),
            };
            o.u32(p.windows.len() as u32);
            for w in &p.windows {
                o.u64(*w);
            }
            o.u16(p.size.0).u16(p.size.1).u32(p.size.2 .0).u32(p.size.2 .1);
        }
        // The shared workspaces, after what an older jot reads.
        o.u32(self.shared.len() as u32);
        for w in &self.shared {
            o.str(&toml::to_string(w).unwrap_or_default());
        }
        // The terminals' numbers, after those.
        o.u32(self.panes.len() as u32);
        for (id, p) in &self.panes {
            o.u64(*id).u32(p.number);
        }
        let file = super::dir().join(format!("handover-{}", std::process::id()));
        if let Err(e) = std::fs::write(&file, &o.0) {
            return e;
        }
        let fds: Vec<i32> = std::iter::once(listener).chain(self.panes.values().map(|p| p.pty.fd)).collect();
        for fd in &fds {
            keep_on_exec(*fd, true);
        }
        let c = |s: &str| std::ffi::CString::new(s).unwrap_or_default();
        // Kept running with nothing in it, if it was (the machine's).
        let mut args = vec![c("jot"), c("serve"), c(&path.to_string_lossy()), c("--handover"), c(&file.to_string_lossy())];
        if stays() {
            args.push(c("--stay"));
        }
        let mut argv: Vec<*const libc::c_char> = args.iter().map(|a| a.as_ptr()).collect();
        argv.push(std::ptr::null());
        let exe = c(exe);
        unsafe { libc::execv(exe.as_ptr(), argv.as_ptr()) };
        let e = io::Error::last_os_error();
        for fd in &fds {
            keep_on_exec(*fd, false);
        }
        let _ = std::fs::remove_file(&file);
        e
    }
}

/// A server handed over by the one before it: its panes running, its
/// socket listening, its windows' workspaces waiting for them.
fn resume(file: &Path, tx: &Sender<Ev>) -> io::Result<(Server, i32)> {
    let bytes = std::fs::read(file)?;
    let _ = std::fs::remove_file(file);
    let mut i = In(&bytes);
    if i.str()? != HANDOVER {
        return Err(io::Error::other("not a handover this jot reads"));
    }
    let next_pane = i.u64()?;
    let listener = i.u32()? as i32;
    let mut left = Vec::new();
    for _ in 0..i.u32()? {
        left.push((i.u64()?, i.str()?));
    }
    let mut panes = HashMap::new();
    for _ in 0..i.u32()? {
        let id = i.u64()?;
        let pty = Local { fd: i.u32()? as i32, pid: i.u32()? as i32 };
        keep_on_exec(pty.fd, false);
        let (cmd, log, tail, at_prompt, queue) = (i.str()?, Log::decode(&i.bytes()?), i.bytes()?, i.u8()? != 0, i.queue()?);
        let tee = if i.u8()? != 0 { Some((i.tee()?, i.u64()?)) } else { None };
        let windows = (0..i.u32()?).map(|_| i.u64()).collect::<io::Result<Vec<_>>>()?;
        let size = (i.u16()?, i.u16()?, (i.u32()?, i.u32()?));
        // Its /tee written on to the end of its file.
        let tee = tee.and_then(|(state, told)| std::fs::OpenOptions::new().create(true).append(true).open(&state.path).ok().map(|file| Tee { state, file, told }));
        let keys = start_io(tx, id, &pty);
        panes.insert(id, Pane { key: None, pty, keys, cmd, log, raw: None, tail, at_prompt, queue, tee, proc: None, viewers: Vec::new(), windows, sizes: HashMap::new(), size, owner: None, owner_sized: false, number: 0, title: String::new() });
    }
    // The shared workspaces, from a jot that shares them.
    let shared = (0..i.u32().unwrap_or(0)).map_while(|_| i.str().ok()).filter_map(|t| toml::from_str::<crate::persist::WorkspaceSpec>(&t).ok()).collect();
    // The terminals' numbers, from a jot that numbers them; any without one
    // (from a jot before) numbered as a new one would be, in the order they
    // were made.
    for _ in 0..i.u32().unwrap_or(0) {
        let (Ok(id), Ok(n)) = (i.u64(), i.u32()) else { break };
        if let Some(p) = panes.get_mut(&id) {
            p.number = n;
        }
    }
    let mut ids: Vec<u64> = panes.keys().copied().collect();
    ids.sort();
    for id in ids {
        if panes[&id].number == 0 {
            let n = (1..).find(|n| !panes.values().any(|p| p.number == *n)).unwrap_or(1);
            if let Some(p) = panes.get_mut(&id) {
                p.number = n;
            }
        }
    }
    keep_on_exec(listener, false);
    Ok((Server { panes, conns: HashMap::new(), windows: Vec::new(), layouts: HashMap::new(), names: HashMap::new(), left, next_pane, desktop: None, abouts: HashMap::new(), shared, sharing: Vec::new(), seen: HashMap::new(), changed_by: HashMap::new(), numbering: Vec::new(), reopening: Vec::new(), reopen: None, projecting: Vec::new(), told_projects: HashMap::new(), projects_due: true, afar: Vec::new(), lean: Vec::new(), main_seen: true }, listener))
}

/// The session's names of the panes a window's layout has (its workspaces'
/// and its popped-out ones).
fn layout_ids(text: &str) -> Vec<u64> {
    let Ok(s) = toml::from_str::<crate::persist::Session>(text) else { return Vec::new() };
    s.workspaces.iter().filter_map(|w| w.layout.as_ref()).chain(s.popouts.iter()).chain(s.roamer.as_ref().map(|r| &r.layout)).flat_map(crate::persist::ids_in_order).collect()
}

impl Server {
    /// The session's state in full (jot status -v): the workspaces it
    /// shares, each window (connection, name, what it is, whether it
    /// shares, the shared ones it has seen, the workspace it shows), each
    /// terminal (who shows it, whose it is, its size), and the windows gone
    /// whose workspaces wait.
    fn detail(&self) -> String {
        use crate::persist::{shape, Session};
        let mut out = String::from("-- shared workspaces\n");
        for w in &self.shared {
            let by = w.id.and_then(|id| self.changed_by.get(&id)).map_or(String::new(), |c| format!(", last by window {c}"));
            out += &format!("   {}  id {:x} rev {}{by}\n      {}\n", w.name, w.id.unwrap_or(0), w.rev.unwrap_or(0), w.layout.as_ref().map(shape).unwrap_or_default());
        }
        out += "-- windows (connections)\n";
        for c in &self.windows {
            let name = self.names.get(c).copied().unwrap_or(0);
            let sharing = if self.sharing.contains(c) { "shares" } else { "does not share" };
            let seen = self.seen.get(c).map(|s| s.iter().map(|id| format!("{id:x}")).collect::<Vec<_>>().join(" ")).unwrap_or_default();
            out += &format!("   window {c}  name {name:x}  {}  {sharing}  seen [{seen}]\n", self.abouts.get(c).map_or("", String::as_str));
            if let Some(s) = self.layouts.get(c).and_then(|l| toml::from_str::<Session>(l).ok()) {
                for (i, w) in s.workspaces.iter().enumerate() {
                    let here = if i == s.current { " (shown)" } else { "" };
                    out += &format!("      {}  id {:x} rev {}{here}  {}\n", w.name, w.id.unwrap_or(0), w.rev.unwrap_or(0), w.layout.as_ref().map(shape).unwrap_or_default());
                }
            }
        }
        out += "-- terminals\n";
        let mut ids: Vec<&u64> = self.panes.keys().collect();
        ids.sort();
        for id in ids {
            let p = &self.panes[id];
            let viewers = p.viewers.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(",");
            let windows = p.windows.iter().map(|w| format!("{w:x}")).collect::<Vec<_>>().join(",");
            let proc = p.pty.proc();
            out += &format!("   {id}  #{}  pid {}  {}x{}  shown by [{viewers}]  windows [{windows}]  {}\n", p.number, p.pty.pid, p.size.0, p.size.1, if proc.busy { proc.fg.clone() } else { crate::persist::shorten(Path::new(&proc.cwd)) });
        }
        if !self.left.is_empty() {
            out += "-- windows gone, their workspaces waiting\n";
            for (name, l) in &self.left {
                let s = toml::from_str::<Session>(l).ok();
                let names = s.map(|s| s.workspaces.iter().map(|w| w.name.clone()).collect::<Vec<_>>().join(", ")).unwrap_or_default();
                out += &format!("   name {name:x}: {names}\n");
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    //! The session's part in sharing workspaces among windows: what it
    //! takes from a window's layout into the list it shares, and what it
    //! saves. Windows here are connection numbers with nothing on the other
    //! end: what the session would tell them goes nowhere.
    use super::*;
    use crate::persist::{Session, Spec, WorkspaceSpec};

    fn server() -> Server {
        Server { panes: HashMap::new(), conns: HashMap::new(), windows: Vec::new(), layouts: HashMap::new(), names: HashMap::new(), left: Vec::new(), next_pane: 1, desktop: None, abouts: HashMap::new(), shared: Vec::new(), sharing: Vec::new(), seen: HashMap::new(), changed_by: HashMap::new(), numbering: Vec::new(), reopening: Vec::new(), reopen: None, projecting: Vec::new(), told_projects: HashMap::new(), projects_due: true, afar: Vec::new(), lean: Vec::new(), main_seen: false }
    }

    /// A window that shares workspaces, connected as `c`.
    fn window(s: &mut Server, c: u64) {
        s.windows.push(c);
        s.sharing.push(c);
        s.names.insert(c, 100 + c);
    }

    fn pane(id: u64) -> Spec {
        Spec::Pane { cmd: String::new(), cwd: None, empty: false, id: Some(id), host: None, key: None }
    }

    fn remote(host: &str, id: u64) -> Spec {
        Spec::Pane { cmd: String::new(), cwd: None, empty: false, id: Some(id), host: Some(host.into()), key: None }
    }

    fn across(kids: Vec<Spec>, sizes: Vec<f32>) -> Spec {
        Spec::Across { v: kids, sizes }
    }

    fn ws(name: &str, id: u64, rev: u64, layout: Spec) -> WorkspaceSpec {
        WorkspaceSpec { name: name.into(), id: Some(id), rev: Some(rev), layout: Some(layout), ..Default::default() }
    }

    /// Window `c` says its workspaces (its layout), as it does after a
    /// change.
    fn says(s: &mut Server, c: u64, workspaces: Vec<WorkspaceSpec>) {
        let text = toml::to_string(&Session { workspaces, ..Default::default() }).unwrap();
        s.take_shared(c, &text);
        s.layouts.insert(c, text);
    }

    fn rev(s: &Server, id: u64) -> Option<u64> {
        s.shared.iter().find(|w| w.id == Some(id)).and_then(|w| w.rev)
    }

    fn shape(s: &Server, id: u64) -> String {
        s.shared.iter().find(|w| w.id == Some(id)).and_then(|w| w.layout.as_ref()).map(crate::persist::shape).unwrap_or_default()
    }

    #[test]
    fn a_window_s_new_workspace_is_shared() {
        let mut s = server();
        window(&mut s, 1);
        says(&mut s, 1, vec![ws("w1", 10, 0, pane(1))]);
        assert_eq!(s.shared.len(), 1);
        assert_eq!(rev(&s, 10), Some(1));
    }

    #[test]
    fn a_split_is_a_change() {
        let mut s = server();
        window(&mut s, 1);
        says(&mut s, 1, vec![ws("w1", 10, 0, pane(1))]);
        says(&mut s, 1, vec![ws("w1", 10, 1, across(vec![pane(1), pane(2)], vec![0.5, 0.5]))]);
        assert_eq!(rev(&s, 10), Some(2));
        assert_eq!(shape(&s, 10), "a(p1,p2)");
    }

    #[test]
    fn a_line_between_panes_moved_is_a_change_and_a_folder_is_not() {
        let mut s = server();
        window(&mut s, 1);
        let halves = || across(vec![pane(1), pane(2)], vec![0.5, 0.5]);
        says(&mut s, 1, vec![ws("w1", 10, 0, halves())]);
        let mut elsewhere = ws("w1", 10, 1, halves());
        elsewhere.cwd = Some("/tmp".into());
        says(&mut s, 1, vec![elsewhere]);
        assert_eq!(rev(&s, 10), Some(1), "only its folder changed: no new rev");
        says(&mut s, 1, vec![ws("w1", 10, 1, across(vec![pane(1), pane(2)], vec![0.7, 0.3]))]);
        assert_eq!(rev(&s, 10), Some(2), "every window is told");
    }

    #[test]
    fn a_rename_or_color_is_a_change() {
        let mut s = server();
        window(&mut s, 1);
        says(&mut s, 1, vec![ws("w1", 10, 0, pane(1))]);
        says(&mut s, 1, vec![ws("renamed", 10, 1, pane(1))]);
        assert_eq!(rev(&s, 10), Some(2));
        let mut colored = ws("renamed", 10, 2, pane(1));
        colored.accent = Some("teal".into());
        says(&mut s, 1, vec![colored]);
        assert_eq!(rev(&s, 10), Some(3));
    }

    #[test]
    fn a_save_is_a_change_and_the_session_keeps_what_was_saved() {
        let mut s = server();
        window(&mut s, 1);
        let split = across(vec![pane(1), pane(2)], vec![0.5, 0.5]);
        // A draft: split, saved as one pane.
        let mut draft = ws("w1", 10, 0, split.clone());
        draft.saved = Some(pane(1));
        says(&mut s, 1, vec![draft]);
        assert_eq!(rev(&s, 10), Some(1));
        // Saved as it is: the layout the same, a change all the same, for the
        // other windows to save it too.
        let mut saved = ws("w1", 10, 1, split.clone());
        saved.saved = Some(split);
        says(&mut s, 1, vec![saved]);
        assert_eq!(rev(&s, 10), Some(2));
        let kept = s.shared.iter().find(|w| w.id == Some(10)).and_then(|w| w.saved.as_ref()).map(crate::persist::shape);
        assert_eq!(kept.as_deref(), Some("a(p1,p2)"));
        // And it is told to the windows as it was said.
        let text = toml::to_string(&s.shared[0]).unwrap();
        let back: WorkspaceSpec = toml::from_str(&text).unwrap();
        assert_eq!(back.saved.as_ref().map(crate::persist::shape).as_deref(), Some("a(p1,p2)"));
    }

    #[test]
    fn a_workspace_said_by_a_jot_before_drafts_has_no_saved_layout() {
        let old = "name = \"w1\"\nid = 10\nrev = 1\n\n[layout]\ncmd = \"\"\nid = 1\n";
        let ws: WorkspaceSpec = toml::from_str(old).unwrap();
        assert!(ws.saved.is_none());
        assert_eq!(ws.layout.as_ref().map(crate::persist::shape).as_deref(), Some("p1"));
    }

    #[test]
    fn another_window_s_stale_change_is_not_taken() {
        let mut s = server();
        window(&mut s, 1);
        window(&mut s, 2);
        says(&mut s, 1, vec![ws("w1", 10, 0, pane(1))]);
        says(&mut s, 2, vec![ws("w1", 10, 1, pane(1))]);
        says(&mut s, 1, vec![ws("w1", 10, 1, across(vec![pane(1), pane(2)], vec![]))]);
        // Window 2 had not seen the split yet: what it says is its echo.
        says(&mut s, 2, vec![ws("w1", 10, 1, pane(1))]);
        assert_eq!(shape(&s, 10), "a(p1,p2)");
        assert_eq!(rev(&s, 10), Some(2));
    }

    #[test]
    fn a_window_s_changes_one_after_another_are_all_taken() {
        let mut s = server();
        window(&mut s, 1);
        says(&mut s, 1, vec![ws("w1", 10, 0, pane(1))]);
        says(&mut s, 1, vec![ws("w1", 10, 1, across(vec![pane(1), pane(2)], vec![]))]);
        // Split again before it heard back about the first: still rev 1.
        says(&mut s, 1, vec![ws("w1", 10, 1, across(vec![pane(1), pane(2), pane(3)], vec![]))]);
        assert_eq!(shape(&s, 10), "a(p1,p2,p3)");
        assert_eq!(rev(&s, 10), Some(3));
    }

    #[test]
    fn closed_in_one_window_is_closed_for_all() {
        let mut s = server();
        window(&mut s, 1);
        says(&mut s, 1, vec![ws("w1", 10, 0, pane(1)), ws("w2", 20, 0, pane(2))]);
        says(&mut s, 1, vec![ws("w1", 10, 1, pane(1))]);
        assert!(rev(&s, 20).is_none());
        assert_eq!(s.shared.len(), 1);
    }

    #[test]
    fn a_closed_workspace_said_again_by_a_window_that_had_it_stays_closed() {
        let mut s = server();
        window(&mut s, 1);
        window(&mut s, 2);
        says(&mut s, 1, vec![ws("w1", 10, 0, pane(1)), ws("w2", 20, 0, pane(2))]);
        says(&mut s, 2, vec![ws("w1", 10, 1, pane(1)), ws("w2", 20, 1, pane(2))]);
        says(&mut s, 1, vec![ws("w1", 10, 1, pane(1))]);
        // Window 2 says it once more before it hears w2 was closed.
        says(&mut s, 2, vec![ws("w1", 10, 1, pane(1)), ws("w2", 20, 1, pane(2))]);
        assert!(rev(&s, 20).is_none(), "its echo, not a new one");
    }

    #[test]
    fn a_window_that_has_not_heard_of_a_new_workspace_does_not_close_it() {
        let mut s = server();
        window(&mut s, 1);
        window(&mut s, 2);
        says(&mut s, 2, vec![ws("w1", 10, 0, pane(1))]);
        says(&mut s, 1, vec![ws("w1", 10, 1, pane(1)), ws("w2", 20, 0, pane(2))]);
        // Window 2 says its workspaces before it hears of w2.
        says(&mut s, 2, vec![ws("w1", 10, 1, pane(1))]);
        assert_eq!(rev(&s, 20), Some(1));
    }

    #[test]
    fn a_new_workspace_goes_after_the_one_before_it() {
        let mut s = server();
        window(&mut s, 1);
        says(&mut s, 1, vec![ws("w1", 10, 0, pane(1)), ws("w3", 30, 0, pane(3))]);
        says(&mut s, 1, vec![ws("w1", 10, 1, pane(1)), ws("w2", 20, 0, pane(2)), ws("w3", 30, 1, pane(3))]);
        let order: Vec<u64> = s.shared.iter().filter_map(|w| w.id).collect();
        assert_eq!(order, vec![10, 20, 30]);
    }

    /// The bug a remote terminal clicked into a local split made: the
    /// workspace, mixing machines, was taken for closed.
    #[test]
    fn a_workspace_mixing_machines_is_shared_not_closed() {
        let mut s = server();
        window(&mut s, 1);
        says(&mut s, 1, vec![ws("w1", 10, 0, across(vec![pane(1), pane(2)], vec![]))]);
        says(&mut s, 1, vec![ws("w1", 10, 1, across(vec![pane(1), remote("skyfall", 2)], vec![]))]);
        assert_eq!(rev(&s, 10), Some(2), "kept, and changed");
        assert_eq!(shape(&s, 10), "a(p1,pskyfall:2)");
    }

    #[test]
    fn a_workspace_only_of_another_machine_s_terminals_is_still_this_one_s() {
        let mut s = server();
        window(&mut s, 1);
        says(&mut s, 1, vec![ws("w1", 10, 0, remote("skyfall", 7))]);
        assert_eq!(rev(&s, 10), Some(1));
    }

    #[test]
    fn a_workspace_another_machine_is_home_to_is_not_shared_here() {
        let mut s = server();
        window(&mut s, 1);
        let mut theirs = ws("w1", 10, 0, remote("skyfall", 7));
        theirs.home = Some("skyfall".into());
        says(&mut s, 1, vec![theirs]);
        assert!(s.shared.is_empty());
    }

    #[test]
    fn a_window_that_does_not_share_changes_nothing() {
        let mut s = server();
        window(&mut s, 1);
        s.windows.push(2);
        says(&mut s, 1, vec![ws("w1", 10, 0, pane(1))]);
        // What the handler does with a layout from a window that does not
        // share: kept as its own, not taken in.
        let text = toml::to_string(&Session { workspaces: vec![ws("old", 30, 0, pane(3))], ..Default::default() }).unwrap();
        if s.sharing.contains(&2) {
            s.take_shared(2, &text);
        }
        s.layouts.insert(2, text);
        assert_eq!(s.shared.len(), 1);
    }

    #[test]
    fn saved_once_with_each_window_showing_its_own() {
        let mut s = server();
        window(&mut s, 1);
        window(&mut s, 2);
        let both = |current: usize| {
            let text = toml::to_string(&Session { current, workspaces: vec![ws("w1", 10, 1, pane(1)), ws("w2", 20, 1, pane(2))], window: Some(crate::persist::WindowState { x: 0, y: 0, w: 800, h: 600, maximized: false, font_size: 14.0 }), ..Default::default() }).unwrap();
            text
        };
        says(&mut s, 1, vec![ws("w1", 10, 0, pane(1)), ws("w2", 20, 0, pane(2))]);
        s.layouts.insert(1, both(0));
        s.layouts.insert(2, both(1));
        s.seen.insert(2, vec![10, 20]);
        let saved = s.saved().expect("something to save");
        let ids: Vec<u64> = saved.workspaces.iter().filter_map(|w| w.id).collect();
        assert_eq!(ids, vec![10, 20], "each shared workspace once");
        assert_eq!(saved.windows.len(), 2);
        assert_eq!(saved.windows[0].workspaces.len(), 2, "the first window brings them back");
        assert!(saved.windows[1].workspaces.is_empty(), "the others get them from the session");
        let shows: Vec<Option<u64>> = saved.windows.iter().map(|w| w.current_id).collect();
        assert!(shows.contains(&Some(10)) && shows.contains(&Some(20)), "each the one it showed: {shows:?}");
    }
}

impl Server {
    /// The lowest number no terminal has, for a new one.
    fn free_number(&self) -> u32 {
        (1..).find(|n| !self.panes.values().any(|p| p.number == *n)).unwrap_or(1)
    }

    /// Terminals' numbers as a window says them (each pane and its number):
    /// each taken, one another terminal had swapping with it, so each
    /// number is one terminal's.
    fn renumber(&mut self, numbers: &[(u64, u32)]) {
        for &(pane, n) in numbers {
            if n == 0 {
                continue;
            }
            let Some(was) = self.panes.get(&pane).map(|p| p.number) else { continue };
            if let Some(other) = self.panes.values_mut().find(|p| p.number == n) {
                other.number = was;
            }
            if let Some(p) = self.panes.get_mut(&pane) {
                p.number = n;
            }
        }
    }
    /// Each terminal's project and name as this machine has them (its git
    /// repositories, its projects and names files), told to each window
    /// that shows them: what it has not been told yet, or told otherwise.
    fn tell_projects(&mut self) {
        if self.projecting.is_empty() {
            return;
        }
        let names = crate::persist::load_term_names();
        let now: Vec<(u64, String)> = self
            .panes
            .iter()
            .map(|(id, p)| {
                let cwd = p.proc.as_ref().map(|pr| pr.cwd.clone()).unwrap_or_else(|| p.pty.proc().cwd);
                let given = names.iter().find(|(h, sid, _)| h.is_empty() && sid == id).map(|(_, _, n)| n.as_str());
                (*id, crate::app::told_for(*id, Path::new(&cwd), given).encode())
            })
            .collect();
        for c in self.projecting.clone() {
            let told = self.told_projects.entry(c).or_default();
            let list: Vec<(u64, String)> = now.iter().filter(|(id, t)| told.get(id) != Some(t)).cloned().collect();
            told.retain(|id, _| self.panes.contains_key(id));
            if list.is_empty() {
                continue;
            }
            told.extend(list.iter().cloned());
            self.send(c, ToClient::Projects { list });
        }
    }


    /// Every terminal's number told to window `to`, or to every window
    /// that takes them (None).
    fn tell_numbers(&mut self, to: Option<u64>) {
        let mut numbers: Vec<(u64, u32)> = self.panes.iter().map(|(id, p)| (*id, p.number)).collect();
        numbers.sort();
        let frame = ToClient::Numbers { numbers }.encode();
        match to {
            Some(c) => {
                if self.numbering.contains(&c) {
                    if let Some(s) = self.conns.get_mut(&c) {
                        if s.write_all(&frame).is_err() {
                            let _ = s.shutdown(std::net::Shutdown::Both);
                        }
                    }
                }
            }
            None => {
                for &w in &self.numbering {
                    if let Some(s) = self.conns.get_mut(&w) {
                        if s.write_all(&frame).is_err() {
                            let _ = s.shutdown(std::net::Shutdown::Both);
                        }
                    }
                }
            }
        }
    }
}

/// The last title set in `bytes` (OSC 0 or 2, ended by BEL or ST), if one
/// is whole in them.
fn last_title(bytes: &[u8]) -> Option<String> {
    let mut found = None;
    let mut i = 0;
    while let Some(at) = find(&bytes[i..], b"\x1b]") {
        let start = i + at + 2;
        let rest = &bytes[start..];
        let Some(body) = rest.strip_prefix(b"0;").or_else(|| rest.strip_prefix(b"2;")) else {
            i = start;
            continue;
        };
        let end = body.iter().position(|&c| c == 0x07 || c == 0x1b);
        match end {
            Some(e) => {
                found = Some(String::from_utf8_lossy(&body[..e]).into_owned());
                i = start + 2 + e;
            }
            None => break,
        }
    }
    found
}

#[cfg(test)]
mod title_tests {
    use super::last_title;

    #[test]
    fn the_last_title_set() {
        assert_eq!(last_title(b"x\x1b]0;one\x07y\x1b]2;woodwind > displaybug\x1b\\"), Some("woodwind > displaybug".into()));
        assert_eq!(last_title(b"plain output"), None);
        assert_eq!(last_title(b"\x1b]0;cut off"), None);
        assert_eq!(last_title(b"\x1b]7;file://host/dir\x07"), None, "not a title");
    }
}

/// Started by the machine at boot (jot.service, `jot serve PATH --boot`):
/// kept running with no window and no terminal, and across jot restart.
static STAY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Kept running with nothing in it, as a session the machine started is.
pub fn stays() -> bool {
    STAY.load(Ordering::Relaxed)
}

impl Server {
    /// The last session brought back with no window: each of this machine's
    /// terminals started again where it was, its program resumed (an agent's
    /// session), what it held above its prompt; its workspaces kept as a
    /// window that left them, for the first window to take up.
    fn bring_back(&mut self, tx: &Sender<Ev>, mut last: crate::persist::Session) {
        use crate::persist::{Session, Spec};
        let resume = std::mem::take(&mut last.resume);
        let desktop = self.desktop.clone().or_else(find_desktop).unwrap_or_default();
        // Its terminals by their names for good: one in a layout and its
        // saved shape is one terminal.
        let mut started: HashMap<String, u64> = HashMap::new();
        let mut walk = |spec: &mut Spec, s: &mut Server, moved: &mut HashMap<u64, u64>| {
            fn each(spec: &mut Spec, f: &mut dyn FnMut(&mut Spec)) {
                match spec {
                    Spec::Across { v: kids, .. } | Spec::Down { h: kids, .. } => kids.iter_mut().for_each(|k| each(k, f)),
                    _ => f(spec),
                }
            }
            each(spec, &mut |p| {
                let Spec::Pane { cmd, cwd, empty: false, id, host: None, key } = p else { return };
                let k = key.clone().filter(|k| valid_key(k)).unwrap_or_else(new_key);
                let pane = match started.get(&k) {
                    Some(pane) => *pane,
                    None => {
                        let dir = cwd.as_deref().map(crate::persist::expand).unwrap_or_else(crate::pty::home);
                        let dir = if dir.is_dir() { dir } else { crate::pty::home() };
                        // As a window would start it (App::spawn): what ran in
                        // it, then its shell, saying it was resumed.
                        let run = match resume.get(&k) {
                            Some(r) => format!("{r}; exec env JOT_RESUMED=1 \"$SHELL\""),
                            None => cmd.clone(),
                        };
                        let Some(pane) = s.start(tx, &run, &dir, cmd.clone(), &k, &desktop) else { return };
                        crate::debuglog::log(format!("session: brought back {k} in {}{}", dir.display(), if resume.contains_key(&k) { ", resumed" } else { "" }));
                        started.insert(k.clone(), pane);
                        pane
                    }
                };
                if let Some(old) = *id {
                    moved.insert(old, pane);
                }
                *id = Some(pane);
                *key = Some(k);
            });
        };
        let mut one = |s: &mut Session, me: &mut Server| {
            // Old names to new, for the pane each workspace had focus in.
            let mut moved = HashMap::new();
            for w in s.workspaces.iter_mut() {
                for l in [w.layout.as_mut(), w.saved.as_mut()].into_iter().flatten() {
                    walk(l, me, &mut moved);
                }
            }
            for p in s.popouts.iter_mut() {
                walk(p, me, &mut moved);
            }
            if let Some(r) = s.roamer.as_mut() {
                walk(&mut r.layout, me, &mut moved);
            }
            for w in s.workspaces.iter_mut() {
                w.focus = w.focus.and_then(|f| moved.get(&f).copied()).or(w.focus);
            }
        };
        // Each window's own when there were several, else the one; what
        // each held kept by its place, as a window saves it ("1-2").
        let mut windows: Vec<Session> = distinct(std::mem::take(&mut last.windows).into_iter().map(|w| ((), w)).collect(), |i, _| i == 0).into_iter().map(|(_, w)| w).collect();
        if windows.is_empty() {
            one(&mut last, self);
            for (wi, w) in last.workspaces.iter().enumerate() {
                for (pi, pane) in w.layout.iter().flat_map(crate::persist::ids_in_order).enumerate() {
                    if let Some((text, when)) = crate::persist::load_scrollback(&format!("{}-{}", wi + 1, pi + 1)) {
                        let ago = when.elapsed().map(ago).unwrap_or_default();
                        let mut b = text.into_bytes();
                        b.extend_from_slice(format!("\x1b[0m\r\n\x1b[2m── kept from the last run, {ago} ago ──\x1b[0m\r\n").as_bytes());
                        self.output(pane, &b);
                    }
                }
            }
            windows.push(last);
        } else {
            for w in windows.iter_mut() {
                one(w, self);
            }
        }
        // One window, as the first was: its workspaces in their order, the one
        // it showed and the pane it was in; any other's after them. (Its
        // windows' workspaces are shared among windows: several windows
        // opened again would each bring theirs into the first.)
        let mut all = windows.into_iter();
        if let Some(mut first) = all.next() {
            for w in all {
                first.workspaces.extend(w.workspaces);
                first.popouts.extend(w.popouts);
                if first.roamer.is_none() {
                    first.roamer = w.roamer;
                }
            }
            first.more = 0;
            if let Ok(text) = toml::to_string(&first) {
                self.left.push((1, text));
            }
        }
        // Saved from here on, as a window would have it.
        self.main_seen = true;
        crate::debuglog::log(format!("session: {} terminals brought back with no window", started.len()));
    }

    /// The config's workspaces always open (keep.rs): one added to it since,
    /// by Settings or by hand, or come with a synced file, opened; one whose
    /// folder is not there yet, when it is. Not one closed since.
    fn keep(&mut self, tx: &Sender<Ev>, k: &mut Keeper) {
        let when = std::fs::metadata(crate::persist::config_path()).and_then(|m| m.modified()).ok();
        if when != k.seen {
            // Half written, or wrong: looked at again when it changes.
            k.seen = when;
            if let Some(all) = crate::keep::read() {
                k.all = all;
                let want: Vec<_> = k.all.iter().flat_map(pairs).collect();
                k.known.retain(|p| want.contains(p));
            }
        }
        let new: Vec<_> = k.all.iter().flat_map(|w| pairs(w).into_iter().map(move |p| (w.clone(), p))).filter(|(_, p)| !k.known.contains(p)).collect();
        if new.is_empty() {
            return;
        }
        let resumes = self.resumes();
        let live = crate::keep::live();
        // Those started here: not in their folders yet, as they say it.
        let mut started: Vec<(PathBuf, u64)> = Vec::new();
        for (w, (dir, agent)) in new {
            if !crate::fsprobe::is_dir(&dir) {
                continue;
            }
            // Its terminals in a workspace, by what each has now.
            let mut here = self.terminals_in(&dir);
            here.extend(started.iter().filter(|(d, _)| *d == dir).map(|(_, id)| *id));
            let name = crate::keep::name_of(&agent);
            let runs = here.iter().any(|id| self.panes[id].key.as_ref().and_then(|k| resumes.get(k)).is_some_and(|c| crate::keep::name_of(c) == name));
            if !agent.is_empty() && !runs && crate::keep::running(&dir, &agent, &live) == Some(false) {
                // Running outside jot: opened here once that one has ended.
                continue;
            }
            k.known.push((dir.clone(), agent.clone()));
            if !runs {
                started.extend(self.keep_open(tx, &w, &dir, &agent, &here).map(|id| (dir, id)));
            }
        }
        if !started.is_empty() {
            for w in self.sharing.clone() {
                self.share_to(w);
            }
            self.save();
        }
    }

    /// The terminals whose shell is in `dir`.
    fn terminals_in(&self, dir: &Path) -> Vec<u64> {
        self.panes.iter().filter(|(_, p)| crate::keep::clean(Path::new(&p.pty.proc().cwd)) == dir).map(|(id, _)| *id).collect()
    }

    /// One of them opened. Its terminal, if one was started.
    fn keep_open(&mut self, tx: &Sender<Ev>, w: &crate::keep::Keep, dir: &Path, agent: &str, here: &[u64]) -> Option<u64> {
        let run = if agent.is_empty() { String::new() } else { format!("{}; exec env JOT_RESUMED=1 \"$SHELL\"", crate::keep::start(agent)) };
        let id = self.open_beside(tx, w, dir, &run, here)?;
        crate::debuglog::log(format!("session: {} always open: {} started", w.folder, if agent.is_empty() { "a shell" } else { agent }));
        Some(id)
    }

    /// A terminal running `run` opened with no window's doing: beside the
    /// folder's (`here`), else in a workspace of its own. A shell only
    /// (nothing to run) is not opened beside another.
    fn open_beside(&mut self, tx: &Sender<Ev>, w: &crate::keep::Keep, dir: &Path, run: &str, here: &[u64]) -> Option<u64> {
        use crate::persist::{ids_in_order, Session, Spec, WorkspaceSpec};
        let holds = |w: &WorkspaceSpec| w.roamer.is_none() && w.name != "quake" && w.layout.as_ref().is_some_and(|l| ids_in_order(l).iter().any(|id| here.contains(id)));
        let shared = self.shared.iter().position(holds);
        // Those no window has taken up (brought back at boot).
        let mut left: Vec<(usize, Session)> = self.left.iter().enumerate().filter(|(_, (w, _))| !super::is_quake(*w)).filter_map(|(i, (_, l))| Some((i, toml::from_str(l).ok()?))).collect();
        let waits = left.iter().position(|(_, s)| s.workspaces.iter().any(holds));
        if run.is_empty() && (shared.is_some() || waits.is_some()) {
            return None;
        }
        let key = new_key();
        let desktop = self.desktop.clone().or_else(find_desktop).unwrap_or_default();
        let id = self.start(tx, run, dir, String::new(), &key, &desktop)?;
        let pane = Spec::Pane { cmd: String::new(), cwd: Some(w.folder.clone()), empty: false, id: Some(id), host: None, key: Some(key.clone()) };
        let add = |w: &mut WorkspaceSpec| {
            for l in [w.layout.as_mut(), w.saved.as_mut()].into_iter().flatten() {
                crate::keep::beside(l, pane.clone());
            }
            w.rev = Some(w.rev.unwrap_or(0) + 1);
        };
        let fresh = || WorkspaceSpec { rev: Some(1), ..crate::keep::workspace(w, &key, pane.clone()) };
        if let Some(i) = shared {
            add(&mut self.shared[i]);
            // No window's change: none is let have it its way.
            if let Some(id) = self.shared[i].id {
                self.changed_by.remove(&id);
            }
            return Some(id);
        }
        let into = waits.or((self.shared.is_empty() && !left.is_empty()).then_some(0));
        match into {
            Some(n) => {
                let (i, s) = &mut left[n];
                match s.workspaces.iter_mut().find(|w| holds(w)) {
                    Some(w) => add(w),
                    None => s.workspaces.push(fresh()),
                }
                if let Ok(text) = toml::to_string(s) {
                    self.left[*i].1 = text;
                }
            }
            None => self.shared.push(fresh()),
        }
        Some(id)
    }

    /// A terminal started with no window to show it (bring_back).
    fn start(&mut self, tx: &Sender<Ev>, run: &str, cwd: &Path, cmd: String, key: &str, desktop: &Env) -> Option<u64> {
        let (cols, rows, px) = (120, 40, (0, 0));
        let mut env = desktop.clone();
        if let Ok(k) = std::ffi::CString::new(key) {
            env.push((std::ffi::CString::from(c"JOT_PANE_KEY"), Some(k)));
        }
        let pty = match Local::spawn(run, cwd, cols, rows, px, &env) {
            Ok(pty) => pty,
            Err(e) => {
                eprintln!("jot serve: could not start a shell: {e}");
                return None;
            }
        };
        let pane = self.next_pane;
        self.next_pane += 1;
        let keys = start_io(tx, pane, &pty);
        let mut log = Log::default();
        log.size(cols, rows);
        let number = self.free_number();
        self.panes.insert(pane, Pane { key: Some(key.to_string()), pty, keys, cmd, log, raw: None, tail: Vec::new(), at_prompt: false, queue: Queue::default(), tee: None, proc: None, viewers: Vec::new(), windows: Vec::new(), sizes: HashMap::new(), size: (cols, rows, px), owner: None, owner_sized: false, number, title: String::new() });
        Some(pane)
    }
}

/// The config's workspaces always open, as last read; and each folder and
/// agent of them opened, or there as the session started.
#[derive(Default)]
struct Keeper {
    seen: Option<std::time::SystemTime>,
    all: Vec<crate::keep::Keep>,
    known: Vec<(PathBuf, String)>,
}

fn pairs(k: &crate::keep::Keep) -> Vec<(PathBuf, String)> {
    k.runs().into_iter().map(|a| (k.dir(), a)).collect()
}

/// How long ago, as a pane's kept scrollback says it.
fn ago(d: Duration) -> String {
    match d.as_secs() {
        s if s < 90 => format!("{s} s"),
        s if s < 90 * 60 => format!("{} min", s / 60),
        s if s < 36 * 3600 => format!("{} h", s / 3600),
        s => format!("{} days", s / 86400),
    }
}

/// Windows' sessions, a workspace in only the first that has it (by its id:
/// windows that left again and again kept the same ones) and a window with
/// nothing of its own left out, unless `keep` says (the first; one open).
fn distinct<T>(windows: Vec<(T, crate::persist::Session)>, keep: impl Fn(usize, &T) -> bool) -> Vec<(T, crate::persist::Session)> {
    let mut seen: Vec<u64> = Vec::new();
    let mut out = Vec::new();
    for (i, (t, mut s)) in windows.into_iter().enumerate() {
        s.workspaces.retain(|w| match w.id {
            Some(id) if seen.contains(&id) => false,
            Some(id) => {
                seen.push(id);
                true
            }
            None => true,
        });
        if keep(i, &t) || !s.workspaces.is_empty() || !s.popouts.is_empty() || s.roamer.is_some() {
            out.push((t, s));
        }
    }
    out
}

#[cfg(test)]
mod distinct_tests {
    use crate::persist::{Session, WorkspaceSpec};

    #[test]
    fn a_workspace_kept_once_and_empty_windows_left_out() {
        let ws = |name: &str, id: u64| WorkspaceSpec { name: name.into(), id: Some(id), ..Default::default() };
        let main = Session { workspaces: vec![ws("jot", 1), ws("jog", 2), ws("rapid", 3)], ..Default::default() };
        let tab = Session { workspaces: vec![ws("sunny", 4), ws("salty", 5)], ..Default::default() };
        let windows = vec![main, Session::default(), Session { workspaces: vec![ws("rapid", 3)], ..Default::default() }, tab.clone(), tab.clone(), tab];
        let kept = super::distinct(windows.into_iter().map(|s| ((), s)).collect(), |i, _| i == 0);
        let names: Vec<Vec<&str>> = kept.iter().map(|(_, s)| s.workspaces.iter().map(|w| w.name.as_str()).collect()).collect();
        assert_eq!(names, vec![vec!["jot", "jog", "rapid"], vec!["sunny", "salty"]]);
    }
}

#[cfg(test)]
mod stuck_client_tests {
    //! A client that stops reading (the phone through `jot gate`, asleep)
    //! once held up the whole session: every window froze (2026-12-18).
    use super::super::{read_frame, ToClient, ToServer, PROTO};
    use std::io::Write;
    use std::os::unix::net::UnixStream;
    use std::time::{Duration, Instant};

    /// Run in a jot of its own, its runtime and state folders a temporary
    /// one's: the session saves itself, and must not over the user's.
    #[test]
    fn a_client_that_reads_nothing_holds_up_no_other() {
        let dir = std::env::temp_dir().join(format!("jot-stuck-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("state")).unwrap();
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["mux::server::stuck_client_tests::inner", "--exact", "--ignored", "--nocapture"])
            .env("XDG_RUNTIME_DIR", &dir)
            .env("XDG_STATE_HOME", dir.join("state"))
            .env("JOT_STUCK_DIR", &dir)
            .output()
            .unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let text = String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success() && text.contains("1 passed"), "{text}");
    }

    fn hello(s: &mut UnixStream, window: u64) {
        s.write_all(&ToServer::Hello { proto: PROTO, window, again: false, want: Vec::new(), about: String::new(), caps: 0 }.encode()).unwrap();
    }

    fn spawn(s: &mut UnixStream, cmd: &str, cwd: &str) {
        s.write_all(&ToServer::Spawn { cmd: cmd.into(), cwd: cwd.into(), cols: 80, rows: 24, px: (800, 480), key: String::new() }.encode()).unwrap();
    }

    #[test]
    #[ignore]
    fn inner() {
        let Some(dir) = std::env::var_os("JOT_STUCK_DIR") else { return };
        let dir = std::path::PathBuf::from(dir);
        let cwd = dir.to_string_lossy().to_string();
        let sock = dir.join("session.sock");
        let path = sock.clone();
        std::thread::spawn(move || super::run(&path, None, false, false));
        let t = Instant::now();
        while !sock.exists() && t.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(5));
        }

        // The stuck one: a terminal printing without end, never read.
        let mut stuck = UnixStream::connect(&sock).unwrap();
        hello(&mut stuck, 1);
        spawn(&mut stuck, "exec yes jot-stuck-client-flood-line", &cwd);
        std::thread::sleep(Duration::from_millis(500));

        // Another window, typing, answered all the same.
        let mut s = UnixStream::connect(&sock).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        hello(&mut s, 2);
        spawn(&mut s, "stty -echo; exec cat", &cwd);
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut pane = None;
        let mut typed = false;
        loop {
            assert!(Instant::now() < deadline, "the session did not answer");
            let f = read_frame(&mut s).expect("the session did not answer");
            match ToClient::decode(&f).unwrap() {
                ToClient::Spawned { pane: p, .. } if pane.is_none() => {
                    pane = Some(p);
                    std::thread::sleep(Duration::from_millis(200));
                    s.write_all(&ToServer::Input { pane: p, bytes: b"ping-through\n".to_vec() }.encode()).unwrap();
                    typed = true;
                }
                ToClient::Output { pane: p, bytes } if Some(p) == pane && typed => {
                    if String::from_utf8_lossy(&bytes).contains("ping-through") {
                        break;
                    }
                }
                _ => {}
            }
        }
        drop(stuck);
    }
}
