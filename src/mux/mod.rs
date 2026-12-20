//! Panes that outlive the window. Every shell runs in a `jot serve`
//! process, a session; the window is its client, over a Unix socket.
//! Closing the window leaves the session running, its shells and what they
//! run carrying on; starting jot again takes up a session no window has,
//! the panes as they were, their screens and scrollback replayed.
//!
//! The server keeps what each pane printed, as it came, with the time
//! now and then, trimmed at a prompt when it grows long, and replays it to
//! the window that attaches, so command blocks, prompts, colors and how
//! long commands took come back as they were. What must go on with no
//! window is the server's too: /tee's file, and the queue of commands
//! waiting their turn.

#[cfg_attr(target_arch = "wasm32", path = "server_web.rs")]
pub mod server;
#[cfg(not(target_arch = "wasm32"))]
mod conn;

use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Bumped when the messages change: a window and a session that differ
/// do not talk. (Hello and Refused keep their shape across versions, so
/// that the difference can be told.)
pub const PROTO: u32 = 7;

/// A pane's queue as both ends keep it: commands waiting for the prompt,
/// whether a failure has held them, and those waiting on another pane's
/// command (@N).
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Queue {
    pub items: Vec<String>,
    pub paused: bool,
    pub after: Vec<(u64, String)>,
    /// Its command's end is meant: it is being restarted (Ctrl R), or was
    /// stopped by hand (Ctrl C in the pane, /stop, /kill, a queued one sent
    /// now). Its failing then holds nothing.
    pub restarting: bool,
}

/// Whether a command's end holds the queue behind it: it failed, as a
/// build does (exit 1 to 127). Stopped by a signal (128 and over: Ctrl C
/// is 130, SIGTERM 143, SIGKILL 137) it was meant to end, and the queue
/// goes on, as it does after Ctrl C pressed in the pane (`Queue::restarting`).
pub fn holds_queue(exit: Option<i32>) -> bool {
    exit.is_some_and(|e| e > 0 && e < 128)
}

/// A pane's /tee as the session has it.
#[derive(Clone, Debug)]
pub struct TeeState {
    pub path: String,
    pub lines: u64,
    pub all: bool,
    pub armed: bool,
}

/// What the window says to the session.
pub enum ToServer {
    /// `window` names the window for as long as it is open; `again`: it
    /// is reconnecting, and wants back only the panes it had.
    /// `about`: which jot the window is and where (for jot status), added
    /// after: empty from an older window.
    /// `caps`, added after that: what the window can do (CAN_SHARE).
    Hello { proto: u32, window: u64, again: bool, want: Vec<u64>, about: String, caps: u32 },
    /// A new pane; the session names it, in Spawned.
    /// `key`, after the rest: its name for good (see Spec::Pane), empty for a new one.
    Spawn { cmd: String, cwd: String, cols: u16, rows: u16, px: (u32, u32), key: String },
    Input { pane: u64, bytes: Vec<u8> },
    Resize { pane: u64, cols: u16, rows: u16, px: (u32, u32) },
    Close { pane: u64 },
    /// The workspaces as they are, a session file's text, kept to be
    /// given to the next window.
    Layout { text: String },
    /// /tee: what the pane prints, to a file too.
    Tee { pane: u64, tee: TeeState },
    TeeStop { pane: u64 },
    /// The pane's queue as the window has it now.
    Queue { pane: u64, queue: Queue },
    /// What the session holds, without taking it up: `jot sessions`.
    Peek,
    /// A signal to a pane's job (its foreground process group), or to its
    /// shell and all it started.
    Signal { pane: u64, sig: i32, job: bool },
    /// What it holds that this window does not show: its workspaces.
    List,
    /// Those panes, to be shown in this window (no other window has them).
    Take { panes: Vec<u64> },
    /// This window no longer shows the pane; it runs on, for any window to
    /// show again.
    Release { pane: u64 },
    /// `jot restart`: the session's server swapped for the jot at `exe`
    /// (the one installed now), its panes kept running. Answered with
    /// Restarting, then the server execs it.
    Restart { exe: String },
    /// Terminals numbered as the window was told to (a row moved in the
    /// sidebar): each pane and its number. Said only to a session that told
    /// numbers (ToClient::Numbers), which knows it.
    Renumber { numbers: Vec<(u64, u32)> },
    /// `jot restart`: every window that can (CAN_REOPEN) closed and
    /// opened again as the jot at `exe`, each as it was. Said by the jot
    /// command, not a window; the session tells the windows (ToClient::Reopen).
    Reopen { exe: String },
    /// A terminal named, by a window on another machine (CAN_PROJECT): kept
    /// as this machine's windows keep the names given in them, and told to
    /// every window. Empty: its name taken back.
    Name { pane: u64, name: String },
    /// `jot start`: a command in a terminal of its own in `cwd`, in no window,
    /// beside what its folder has open, else in a workspace (`name`, else its
    /// folder's). Said by the jot command; answered with Spawned.
    Start { cmd: String, cwd: String, name: String },
}

/// A pane the session has, as it says on attaching.
pub struct Held {
    pub pane: u64,
    pub pid: i32,
    pub cmd: String,
    /// What it printed, to be replayed: see [`log_entries`].
    pub log: Vec<u8>,
    pub tee: Option<TeeState>,
    pub queue: Queue,
}

/// What the session says to the window.
pub enum ToClient {
    Welcome { layout: String, panes: Vec<Held> },
    /// Another window has it, or it speaks another protocol.
    Refused { why: String },
    Spawned { pane: u64, pid: i32 },
    Output { pane: u64, bytes: Vec<u8> },
    Exit { pane: u64 },
    /// Whether the program reads keys one at a time (ICANON off): a
    /// shell at its prompt, vim. Sent when it changes.
    Mode { pane: u64, raw: bool },
    /// A queued command typed at the pane's prompt.
    Ran { pane: u64, cmd: String },
    /// How many lines a /tee has written.
    TeeLines { pane: u64, lines: u64 },
    /// A /tee ended: stopped, its command done, or the file failed.
    TeeEnd { pane: u64, lines: u64, error: String },
    /// For Peek: whether a window has it, and its workspaces and panes.
    /// `version` and `windows` were added after: empty and 0 from an older
    /// server.
    /// `free` and `list` (each window: what it is, the workspace it shows and its
    /// panes) were added after that.
    /// `detail`, after that: the session's state in full, for jot status -v.
    Info { attached: bool, panes: u32, names: String, version: String, windows: u32, free: u32, list: Vec<(String, String, u32)>, detail: String },
    /// What a pane's program is doing, when it changes.
    Proc { pane: u64, proc: crate::pty::Proc },
    /// For List: its workspaces this window does not show.
    /// `procs`, after those: what each of its terminals runs now, and
    /// where (pane, what runs in front, whether it is busy, its folder),
    /// for naming one another window shows as it is.
    /// `titles`, after those: the title each terminal's program set last.
    Listing { workspaces: Vec<Listed>, procs: Vec<(u64, String, bool, String)>, titles: Vec<(u64, String)> },
    /// For Take: the panes, now this window's, with what they printed.
    Taken { panes: Vec<Held> },
    /// The size a pane's program writes for now, when it changes and
    /// when a window takes it: each window draws it at that size.
    Size { pane: u64, cols: u16, rows: u16 },
    /// The server is being swapped for a newer one (`jot restart`): the
    /// connection ends now, and the window reaches it again, its panes
    /// still running.
    Restarting,
    /// The session's shared workspaces (each a WorkspaceSpec, with its id
    /// and rev), in their order: sent to a window that can share them
    /// (CAN_SHARE) when it comes and whenever they change; with the
    /// terminals in them it does not have yet, now its.
    Workspaces { specs: Vec<String>, held: Vec<Held> },
    /// Each of the session's terminals and its number, the same in every
    /// window: sent to a window that knows the message (CAN_NUMBER) when it
    /// comes and whenever they change.
    Numbers { numbers: Vec<(u64, u32)> },
    /// Close and open again as the jot at `exe`, as this same window (its
    /// workspaces, terminals and place kept): `jot restart`, told to
    /// a window that can (CAN_REOPEN).
    Reopen { exe: String },
    /// Each terminal's project and name as this machine has them (a
    /// Told, encoded; see app/projects.rs), to a window that shows them
    /// (CAN_PROJECT): every one at first, then those that changed.
    Projects { list: Vec<(u64, String)> },
}

// The wire: a frame is its length (u32), then a tag, then the fields.

#[derive(Default)]
struct Out(Vec<u8>);

impl Out {
    /// Reserves 4 leading bytes for the length prefix so `frame()` patches
    /// them in place with zero extra allocation or memcpy.
    #[inline(always)]
    fn framed(cap: usize) -> Self {
        let mut v = Vec::with_capacity(cap + 4);
        v.extend_from_slice(&[0u8; 4]);
        Out(v)
    }
    #[inline(always)]
    fn u8(&mut self, v: u8) -> &mut Self {
        self.0.push(v);
        self
    }
    #[inline(always)]
    fn u16(&mut self, v: u16) -> &mut Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    #[inline(always)]
    fn u32(&mut self, v: u32) -> &mut Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    #[inline(always)]
    fn u64(&mut self, v: u64) -> &mut Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    #[inline(always)]
    fn bytes(&mut self, v: &[u8]) -> &mut Self {
        self.u32(v.len() as u32);
        self.0.extend_from_slice(v);
        self
    }
    #[inline(always)]
    fn str(&mut self, v: &str) -> &mut Self {
        self.bytes(v.as_bytes())
    }
    fn queue(&mut self, q: &Queue) -> &mut Self {
        self.u32(q.items.len() as u32);
        for i in &q.items {
            self.str(i);
        }
        self.u8(q.paused as u8).u32(q.after.len() as u32);
        for (t, c) in &q.after {
            self.u64(*t).str(c);
        }
        self.u8(q.restarting as u8)
    }
    fn held(&mut self, panes: &[Held]) -> &mut Self {
        self.u32(panes.len() as u32);
        for p in panes {
            self.u64(p.pane).u32(p.pid as u32).str(&p.cmd).bytes(&p.log);
            match &p.tee {
                Some(t) => self.u8(1).tee(t),
                None => self.u8(0),
            };
            self.queue(&p.queue);
        }
        self
    }
    fn tee(&mut self, t: &TeeState) -> &mut Self {
        self.str(&t.path).u64(t.lines).u8(t.all as u8).u8(t.armed as u8)
    }
}

struct In<'a>(&'a [u8]);

impl In<'_> {
    #[inline(always)]
    fn take(&mut self, n: usize) -> io::Result<&[u8]> {
        if self.0.len() < n {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "short frame"));
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }
    #[inline(always)]
    fn u8(&mut self) -> io::Result<u8> {
        Ok(self.take(1)?[0])
    }
    #[inline(always)]
    fn u16(&mut self) -> io::Result<u16> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    #[inline(always)]
    fn u32(&mut self) -> io::Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    #[inline(always)]
    fn u64(&mut self) -> io::Result<u64> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    #[inline(always)]
    fn bytes(&mut self) -> io::Result<Vec<u8>> {
        let n = self.u32()? as usize;
        Ok(self.take(n)?.to_vec())
    }
    #[inline(always)]
    fn str(&mut self) -> io::Result<String> {
        let n = self.u32()? as usize;
        let raw = self.take(n)?;
        Ok(match std::str::from_utf8(raw) {
            Ok(s) => s.to_owned(),
            Err(_) => String::from_utf8_lossy(raw).into_owned(),
        })
    }
    fn queue(&mut self) -> io::Result<Queue> {
        let n = self.u32()? as usize;
        let mut items = Vec::with_capacity(n.min(4096));
        for _ in 0..n {
            items.push(self.str()?);
        }
        let paused = self.u8()? != 0;
        let n = self.u32()? as usize;
        let mut after = Vec::with_capacity(n.min(4096));
        for _ in 0..n {
            after.push((self.u64()?, self.str()?));
        }
        Ok(Queue { items, paused, after, restarting: self.u8()? != 0 })
    }
    fn held(&mut self) -> io::Result<Vec<Held>> {
        let n = self.u32()? as usize;
        let mut panes = Vec::with_capacity(n.min(4096));
        for _ in 0..n {
            let (pane, pid, cmd, log) = (self.u64()?, self.u32()? as i32, self.str()?, self.bytes()?);
            let tee = if self.u8()? != 0 { Some(self.tee()?) } else { None };
            panes.push(Held { pane, pid, cmd, log, tee, queue: self.queue()? });
        }
        Ok(panes)
    }
    fn tee(&mut self) -> io::Result<TeeState> {
        Ok(TeeState { path: self.str()?, lines: self.u64()?, all: self.u8()? != 0, armed: self.u8()? != 0 })
    }
}

fn frame(mut out: Out) -> Vec<u8> {
    let len = (out.0.len() - 4) as u32;
    out.0[0..4].copy_from_slice(&len.to_le_bytes());
    out.0
}

/// Best-effort enlarge Unix socket buffers for high-throughput terminal bursts.
pub(crate) fn tune_socket(s: &UnixStream) {
    use std::os::fd::AsRawFd;
    let fd = s.as_raw_fd();
    let sz: libc::c_int = 1 << 20; // 1 MiB (kernel clamps to rmem_max/wmem_max)
    unsafe {
        libc::setsockopt(fd, libc::SOL_SOCKET, libc::SO_SNDBUF, &sz as *const _ as *const libc::c_void, std::mem::size_of::<libc::c_int>() as libc::socklen_t);
        libc::setsockopt(fd, libc::SOL_SOCKET, libc::SO_RCVBUF, &sz as *const _ as *const libc::c_void, std::mem::size_of::<libc::c_int>() as libc::socklen_t);
    }
}

/// Write a header + payload slice: coalesces small frames (<= 512 B) on the
/// stack into a single contiguous `write()` syscall (faster than `writev()` for
/// interactive keystrokes and small echoes), and uses zero-copy `write_vectored()`
/// for larger payloads.
pub(crate) fn write_all_pair(w: &mut impl Write, hdr: &[u8], body: &[u8]) -> io::Result<()> {
    let total = hdr.len() + body.len();
    if total <= 512 {
        let mut stack = std::mem::MaybeUninit::<[u8; 512]>::uninit();
        let ptr = stack.as_mut_ptr() as *mut u8;
        // SAFETY: `total <= 512`, `hdr` and `body` do not overlap `stack`, and we only read `..total`.
        let slice = unsafe {
            std::ptr::copy_nonoverlapping(hdr.as_ptr(), ptr, hdr.len());
            std::ptr::copy_nonoverlapping(body.as_ptr(), ptr.add(hdr.len()), body.len());
            std::slice::from_raw_parts(ptr, total)
        };
        return w.write_all(slice);
    }
    let mut h = hdr;
    let mut b = body;
    while !h.is_empty() || !b.is_empty() {
        let res = if h.is_empty() {
            w.write(b)
        } else if b.is_empty() {
            w.write(h)
        } else {
            let bufs = [io::IoSlice::new(h), io::IoSlice::new(b)];
            w.write_vectored(&bufs)
        };
        let n = match res {
            Ok(0) => return Err(io::Error::new(io::ErrorKind::WriteZero, "write zero")),
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        if n < h.len() {
            h = &h[n..];
        } else {
            let rem = n - h.len();
            h = &[];
            b = &b[rem..];
        }
    }
    Ok(())
}

fn read_frame(r: &mut impl Read) -> io::Result<Vec<u8>> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len)?;
    let mut buf = vec![0u8; u32::from_le_bytes(len) as usize];
    r.read_exact(&mut buf)?;
    Ok(buf)
}

fn bad(t: u8) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("unknown message {t}"))
}

impl ToServer {
    fn encode(&self) -> Vec<u8> {
        let mut o = Out::framed(64);
        match self {
            ToServer::Hello { proto, window, again, want, about, caps } => {
                o.u8(0).u32(*proto).u64(*window).u8(*again as u8).u32(want.len() as u32);
                for w in want {
                    o.u64(*w);
                }
                o.str(about).u32(*caps)
            }
            ToServer::Spawn { cmd, cwd, cols, rows, px, key } => o.u8(1).str(cmd).str(cwd).u16(*cols).u16(*rows).u32(px.0).u32(px.1).str(key),
            ToServer::Input { pane, bytes } => o.u8(2).u64(*pane).bytes(bytes),
            ToServer::Resize { pane, cols, rows, px } => o.u8(3).u64(*pane).u16(*cols).u16(*rows).u32(px.0).u32(px.1),
            ToServer::Close { pane } => o.u8(4).u64(*pane),
            ToServer::Layout { text } => o.u8(5).str(text),
            ToServer::Tee { pane, tee } => o.u8(6).u64(*pane).tee(tee),
            ToServer::TeeStop { pane } => o.u8(7).u64(*pane),
            ToServer::Queue { pane, queue } => o.u8(8).u64(*pane).queue(queue),
            ToServer::Peek => o.u8(9),
            ToServer::Signal { pane, sig, job } => o.u8(10).u64(*pane).u32(*sig as u32).u8(*job as u8),
            ToServer::List => o.u8(11),
            ToServer::Release { pane } => o.u8(13).u64(*pane),
            ToServer::Restart { exe } => o.u8(14).str(exe),
            ToServer::Reopen { exe } => o.u8(16).str(exe),
            ToServer::Name { pane, name } => o.u8(17).u64(*pane).str(name),
            ToServer::Start { cmd, cwd, name } => o.u8(18).str(cmd).str(cwd).str(name),
            ToServer::Renumber { numbers } => {
                o.u8(15).u32(numbers.len() as u32);
                for (pane, n) in numbers {
                    o.u64(*pane).u32(*n);
                }
                &mut o
            }
            ToServer::Take { panes } => {
                o.u8(12).u32(panes.len() as u32);
                for p in panes {
                    o.u64(*p);
                }
                &mut o
            }
        };
        frame(o)
    }

    fn decode(f: &[u8]) -> io::Result<ToServer> {
        let mut i = In(f);
        Ok(match i.u8()? {
            0 => {
                let (proto, window, again) = (i.u32()?, i.u64().unwrap_or(0), i.u8().unwrap_or(0) != 0);
                let n = i.u32().unwrap_or(0);
                let want = (0..n).map(|_| i.u64()).collect::<io::Result<Vec<_>>>()?;
                let about = i.str().unwrap_or_default();
                ToServer::Hello { proto, window, again, want, about, caps: i.u32().unwrap_or(0) }
            }
            1 => ToServer::Spawn { cmd: i.str()?, cwd: i.str()?, cols: i.u16()?, rows: i.u16()?, px: (i.u32()?, i.u32()?), key: i.str().unwrap_or_default() },
            2 => ToServer::Input { pane: i.u64()?, bytes: i.bytes()? },
            3 => ToServer::Resize { pane: i.u64()?, cols: i.u16()?, rows: i.u16()?, px: (i.u32()?, i.u32()?) },
            4 => ToServer::Close { pane: i.u64()? },
            5 => ToServer::Layout { text: i.str()? },
            6 => ToServer::Tee { pane: i.u64()?, tee: i.tee()? },
            7 => ToServer::TeeStop { pane: i.u64()? },
            8 => ToServer::Queue { pane: i.u64()?, queue: i.queue()? },
            9 => ToServer::Peek,
            10 => ToServer::Signal { pane: i.u64()?, sig: i.u32()? as i32, job: i.u8()? != 0 },
            11 => ToServer::List,
            13 => ToServer::Release { pane: i.u64()? },
            14 => ToServer::Restart { exe: i.str()? },
            16 => ToServer::Reopen { exe: i.str()? },
            18 => ToServer::Start { cmd: i.str()?, cwd: i.str()?, name: i.str()? },
            17 => ToServer::Name { pane: i.u64()?, name: i.str()? },
            15 => {
                let n = i.u32()?;
                ToServer::Renumber { numbers: (0..n).map(|_| Ok((i.u64()?, i.u32()?))).collect::<io::Result<Vec<_>>>()? }
            }
            12 => {
                let n = i.u32()?;
                ToServer::Take { panes: (0..n).map(|_| i.u64()).collect::<io::Result<Vec<_>>>()? }
            }
            t => return Err(bad(t)),
        })
    }
}

impl ToClient {
    pub(crate) fn encode(&self) -> Vec<u8> {
        // Hot-path fast encode for `ToClient::Output` (single allocation, direct header write).
        if let ToClient::Output { pane, bytes } = self {
            let blen = bytes.len();
            let frame_len = (1 + 8 + 4 + blen) as u32;
            let mut v = Vec::with_capacity(17 + blen);
            let mut hdr = [0u8; 17];
            hdr[0..4].copy_from_slice(&frame_len.to_le_bytes());
            hdr[4] = 3;
            hdr[5..13].copy_from_slice(&pane.to_le_bytes());
            hdr[13..17].copy_from_slice(&(blen as u32).to_le_bytes());
            v.extend_from_slice(&hdr);
            v.extend_from_slice(bytes);
            return v;
        }
        let held_size = |panes: &[Held]| -> usize {
            let mut sz = 4;
            for p in panes {
                sz += 8 + 4 + 4 + p.cmd.len() + 4 + p.log.len() + 1;
                if let Some(t) = &p.tee {
                    sz += 4 + t.path.len() + 8 + 2;
                }
                sz += 4 + p.queue.items.iter().map(|s| 4 + s.len()).sum::<usize>() + 1 + 4 + p.queue.after.iter().map(|(_, s)| 8 + 4 + s.len()).sum::<usize>() + 1;
            }
            sz
        };
        let cap = match self {
            ToClient::Welcome { layout, panes } => 1 + 4 + layout.len() + held_size(panes),
            ToClient::Output { bytes, .. } => 1 + 8 + 4 + bytes.len(),
            ToClient::Taken { panes } => 1 + held_size(panes),
            ToClient::Workspaces { specs, held } => 1 + 4 + specs.iter().map(|s| 4 + s.len()).sum::<usize>() + held_size(held),
            _ => 64,
        };
        let mut o = Out::framed(cap);
        match self {
            ToClient::Welcome { layout, panes } => {
                o.u8(0).str(layout).u32(panes.len() as u32);
                for p in panes {
                    o.u64(p.pane).u32(p.pid as u32).str(&p.cmd).bytes(&p.log);
                    match &p.tee {
                        Some(t) => o.u8(1).tee(t),
                        None => o.u8(0),
                    };
                    o.queue(&p.queue);
                }
            }
            ToClient::Refused { why } => {
                o.u8(1).str(why);
            }
            ToClient::Spawned { pane, pid } => {
                o.u8(2).u64(*pane).u32(*pid as u32);
            }
            ToClient::Output { pane, bytes } => {
                o.u8(3).u64(*pane).bytes(bytes);
            }
            ToClient::Exit { pane } => {
                o.u8(4).u64(*pane);
            }
            ToClient::Mode { pane, raw } => {
                o.u8(5).u64(*pane).u8(*raw as u8);
            }
            ToClient::Ran { pane, cmd } => {
                o.u8(6).u64(*pane).str(cmd);
            }
            ToClient::TeeLines { pane, lines } => {
                o.u8(7).u64(*pane).u64(*lines);
            }
            ToClient::TeeEnd { pane, lines, error } => {
                o.u8(8).u64(*pane).u64(*lines).str(error);
            }
            ToClient::Info { attached, panes, names, version, windows, free, list, detail } => {
                o.u8(9).u8(*attached as u8).u32(*panes).str(names).str(version).u32(*windows).u32(*free).u32(list.len() as u32);
                for (about, names, panes) in list {
                    o.str(about).str(names).u32(*panes);
                }
                o.str(detail);
            }
            ToClient::Proc { pane, proc } => {
                o.u8(10).u64(*pane).str(&proc.cwd).str(&proc.fg).u32(proc.pgrp as u32).u8(proc.busy as u8);
            }
            ToClient::Listing { workspaces, procs, titles } => {
                o.u8(11).u32(workspaces.len() as u32);
                for w in workspaces {
                    o.str(&w.spec).u32(w.panes.len() as u32);
                    for p in &w.panes {
                        o.u64(*p);
                    }
                    o.u8(w.elsewhere as u8).str(&w.label).u8(w.running as u8);
                }
                o.u32(procs.len() as u32);
                for (pane, fg, busy, cwd) in procs {
                    o.u64(*pane).str(fg).u8(*busy as u8).str(cwd);
                }
                o.u32(titles.len() as u32);
                for (pane, t) in titles {
                    o.u64(*pane).str(t);
                }
            }
            ToClient::Taken { panes } => {
                o.u8(12).held(panes);
            }
            ToClient::Size { pane, cols, rows } => {
                o.u8(13).u64(*pane).u16(*cols).u16(*rows);
            }
            ToClient::Restarting => {
                o.u8(14);
            }
            ToClient::Workspaces { specs, held } => {
                o.u8(15).u32(specs.len() as u32);
                for s in specs {
                    o.str(s);
                }
                o.held(held);
            }
            ToClient::Numbers { numbers } => {
                o.u8(16).u32(numbers.len() as u32);
                for (pane, n) in numbers {
                    o.u64(*pane).u32(*n);
                }
            }
            ToClient::Reopen { exe } => {
                o.u8(17).str(exe);
            }
            ToClient::Projects { list } => {
                o.u8(18).u32(list.len() as u32);
                for (pane, t) in list {
                    o.u64(*pane).str(t);
                }
            }
        }
        frame(o)
    }

    pub(crate) fn decode(f: &[u8]) -> io::Result<ToClient> {
        // Hot-path fast decode for `ToClient::Output` (tag 3): single bounds check.
        if f.len() >= 13 && f[0] == 3 {
            let pane = u64::from_le_bytes(f[1..9].try_into().unwrap());
            let blen = u32::from_le_bytes(f[9..13].try_into().unwrap()) as usize;
            if f.len() >= 13 + blen {
                return Ok(ToClient::Output { pane, bytes: f[13..13 + blen].to_vec() });
            }
            return Err(io::Error::new(io::ErrorKind::InvalidData, "short frame"));
        }
        let mut i = In(f);
        Ok(match i.u8()? {
            0 => {
                let layout = i.str()?;
                let n = i.u32()? as usize;
                let mut panes = Vec::with_capacity(n.min(4096));
                for _ in 0..n {
                    let (pane, pid, cmd, log) = (i.u64()?, i.u32()? as i32, i.str()?, i.bytes()?);
                    let tee = if i.u8()? != 0 { Some(i.tee()?) } else { None };
                    panes.push(Held { pane, pid, cmd, log, tee, queue: i.queue()? });
                }
                ToClient::Welcome { layout, panes }
            }
            1 => ToClient::Refused { why: i.str()? },
            2 => ToClient::Spawned { pane: i.u64()?, pid: i.u32()? as i32 },
            3 => ToClient::Output { pane: i.u64()?, bytes: i.bytes()? },
            4 => ToClient::Exit { pane: i.u64()? },
            5 => ToClient::Mode { pane: i.u64()?, raw: i.u8()? != 0 },
            6 => ToClient::Ran { pane: i.u64()?, cmd: i.str()? },
            7 => ToClient::TeeLines { pane: i.u64()?, lines: i.u64()? },
            8 => ToClient::TeeEnd { pane: i.u64()?, lines: i.u64()?, error: i.str()? },
            9 => {
                let (attached, panes, names, version, windows, free) = (i.u8()? != 0, i.u32()?, i.str()?, i.str().unwrap_or_default(), i.u32().unwrap_or(0), i.u32().unwrap_or(0));
                let n = i.u32().unwrap_or(0);
                let list = (0..n).map_while(|_| Some((i.str().ok()?, i.str().ok()?, i.u32().ok()?))).collect();
                ToClient::Info { attached, panes, names, version, windows, free, list, detail: i.str().unwrap_or_default() }
            }
            10 => ToClient::Proc { pane: i.u64()?, proc: crate::pty::Proc { cwd: i.str()?, fg: i.str()?, pgrp: i.u32()? as i32, busy: i.u8()? != 0 } },
            11 => {
                let n = i.u32()?;
                let mut workspaces = Vec::new();
                for _ in 0..n {
                    let spec = i.str()?;
                    let k = i.u32()?;
                    let panes = (0..k).map(|_| i.u64()).collect::<io::Result<Vec<_>>>()?;
                    workspaces.push(Listed { spec, panes, elsewhere: i.u8()? != 0, label: i.str()?, running: i.u8()? != 0 });
                }
                let n = i.u32().unwrap_or(0);
                let procs = (0..n).map_while(|_| Some((i.u64().ok()?, i.str().ok()?, i.u8().ok()? != 0, i.str().ok()?))).collect();
                let n = i.u32().unwrap_or(0);
                let titles = (0..n).map_while(|_| Some((i.u64().ok()?, i.str().ok()?))).collect();
                ToClient::Listing { workspaces, procs, titles }
            }
            12 => ToClient::Taken { panes: i.held()? },
            13 => ToClient::Size { pane: i.u64()?, cols: i.u16()?, rows: i.u16()? },
            14 => ToClient::Restarting,
            15 => {
                let n = i.u32()?;
                let specs = (0..n).map(|_| i.str()).collect::<io::Result<Vec<_>>>()?;
                ToClient::Workspaces { specs, held: i.held()? }
            }
            16 => {
                let n = i.u32()?;
                ToClient::Numbers { numbers: (0..n).map(|_| Ok((i.u64()?, i.u32()?))).collect::<io::Result<Vec<_>>>()? }
            }
            17 => ToClient::Reopen { exe: i.str()? },
            18 => {
                let n = i.u32()?;
                ToClient::Projects { list: (0..n).map(|_| Ok((i.u64()?, i.str()?))).collect::<io::Result<Vec<_>>>()? }
            }
            t => return Err(bad(t)),
        })
    }
}

/// A pane's log, as the server keeps it and the window replays it: what
/// it printed, the sizes it was made along the way, and the time now and
/// then (milliseconds since 1970).
pub enum Entry<'a> {
    Bytes(&'a [u8]),
    Size(u16, u16),
    Time(u64),
}

pub fn log_entries(mut log: &[u8]) -> impl Iterator<Item = Entry<'_>> {
    std::iter::from_fn(move || {
        let (&tag, rest) = log.split_first()?;
        match tag {
            0 if rest.len() >= 4 => {
                let n = u32::from_le_bytes(rest[..4].try_into().unwrap()) as usize;
                let body = rest.get(4..4 + n)?;
                log = &rest[4 + n..];
                Some(Entry::Bytes(body))
            }
            1 if rest.len() >= 4 => {
                let cols = u16::from_le_bytes(rest[..2].try_into().unwrap());
                let rows = u16::from_le_bytes(rest[2..4].try_into().unwrap());
                log = &rest[4..];
                Some(Entry::Size(cols, rows))
            }
            2 if rest.len() >= 8 => {
                let ms = u64::from_le_bytes(rest[..8].try_into().unwrap());
                log = &rest[8..];
                Some(Entry::Time(ms))
            }
            _ => None,
        }
    })
}

/// Now, in milliseconds since 1970: the log's clock, which outlives the
/// processes that keep it.
pub fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// Where sessions' sockets are: one each, named by number.
pub fn dir() -> PathBuf {
    let base = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join(format!("jot-{}", unsafe { libc::getuid() }))
}

/// The machine's session's socket.
pub fn socket() -> PathBuf {
    dir().join("session.sock")
}

/// Sessions left by older versions of jot, one socket each, by number.
fn old_sessions() -> Vec<(u32, PathBuf)> {
    let mut found: Vec<(u32, PathBuf)> = std::fs::read_dir(dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let os = e.file_name();
            let n = os.to_str()?.strip_suffix(".sock")?.parse().ok()?;
            Some((n, e.path()))
        })
        .collect();
    found.sort();
    found
}

/// What the window's side hears from the session, handed on to it.
pub enum Heard {
    Output(u64, Vec<u8>),
    Exit(u64),
    Mode(u64, bool),
    Ran(u64, String),
    TeeLines(u64, u64),
    TeeEnd(u64, u64, String),
    Proc(u64, crate::pty::Proc),
    /// Another machine's session reached again, after the connection
    /// dropped: the panes it holds for this window.
    Back(Vec<Held>),
    /// Another machine could not be reached, and why (said once; it is
    /// tried again, unless it runs another jot).
    Failed(String),
    /// Its workspaces this window does not show.
    Listing(Vec<Listed>, Vec<(u64, String, bool, String)>, Vec<(u64, String)>),
    /// Panes taken into this window.
    Taken(Vec<Held>),
    /// The session's shared workspaces, and the terminals in them now this
    /// window's (see ToClient::Workspaces).
    Workspaces(Vec<String>, Vec<Held>),
    /// Its terminals' numbers (see ToClient::Numbers).
    Numbers(Vec<(u64, u32)>),
    /// To close and open again as the jot at the path (see ToClient::Reopen).
    Reopen(String),
    /// Its terminals' projects and names (see ToClient::Projects).
    Projects(Vec<(u64, String)>),
    /// The size its program writes for now.
    Size(u64, u16, u16),
    /// The server is being swapped for a newer one: the connection about
    /// to end is to be made again.
    Restarting,
    /// The connection to the session ended: on another machine, it is
    /// reached again ([`Client::reconnect`]).
    /// The session ended under the window.
    Gone,
}

/// A window's end of the session.
pub struct Client {
    writer: Mutex<Box<dyn Write + Send>>,
    spawned: Mutex<Receiver<(u64, i32)>>,
    /// The window is going but the session stays: panes dropped on the
    /// way out are left running.
    detached: AtomicBool,
    /// Output being replayed: what the terminals answer to it was
    /// answered long ago, and is not sent.
    pub mute: AtomicBool,
    /// The machine the session is on, reached by ssh; None for this one.
    pub host: Option<String>,
    /// ssh, for a session on another machine.
    ssh: Mutex<Option<std::process::Child>>,
    /// Whether the session can be reached now. A session on another
    /// machine whose connection dropped is reached again, unseen; until
    /// then, what is typed waits here.
    connected: AtomicBool,
    waiting: Mutex<Vec<(u64, Vec<u8>)>>,
    /// Where what the session says goes, kept to be given again on
    /// reconnecting.
    hear: Arc<dyn Fn(Heard) + Send + Sync>,
    /// A background attempt to reach it is going.
    trying: AtomicBool,
    /// When it is tried next, while it waits between tries; and "try now".
    next: Mutex<Option<Instant>>,
    hurry: AtomicBool,
    /// Nothing of it is shown: tried now and then only (QUIET_WAIT), but
    /// for a while after it was asked for (try_now).
    quiet: AtomicBool,
    eager: Mutex<Option<Instant>>,
    /// Its panes this window has, by the session's names: asked for by
    /// name on reaching it, as none were this window's yet.
    want: Mutex<Vec<u64>>,
}

/// The session taken up: the window's end of it, the workspaces and panes
/// no other window has, and what is worth telling.
pub struct Attached {
    pub client: Arc<Client>,
    pub layout: String,
    pub panes: Vec<Held>,
    pub notes: Vec<String>,
    /// The session was started for this window: nothing ran before it.
    pub fresh: bool,
}

impl Client {
    /// The machine's session, started if it is not running. `hear` is
    /// given what it says from then on, on a thread of its own.
    pub fn open(hear: impl Fn(Heard) + Send + Sync + 'static) -> io::Result<Attached> {
        let hear: Arc<dyn Fn(Heard) + Send + Sync> = Arc::new(hear);
        let path = socket();
        let (stream, layout, panes, fresh) = match UnixStream::connect(&path) {
            Ok(s) => {
                tune_socket(&s);
                let (s, l, p) = Self::hello(s)?;
                (s, l, p, false)
            }
            Err(_) => {
                // Not running: its socket, if left behind, goes.
                let _ = std::fs::remove_file(&path);
                let (s, l, p) = Self::start(&path)?;
                tune_socket(&s);
                (s, l, p, true)
            }
        };
        let mut notes = Vec::new();
        let old: Vec<String> = old_sessions().into_iter().filter(|(_, p)| UnixStream::connect(p).is_ok()).map(|(n, _)| n.to_string()).collect();
        if !old.is_empty() {
            notes.push(format!("Panes from an older jot are still running (session {}). jot kill ends them.", old.join(", ")));
        }
        let (tx, rx) = channel();
        let reader = stream.try_clone()?;
        let h = hear.clone();
        std::thread::Builder::new().name("mux".into()).spawn(move || listen(Box::new(reader), tx, h))?;
        let client = Client { writer: Mutex::new(Box::new(stream)), spawned: Mutex::new(rx), detached: AtomicBool::new(false), mute: AtomicBool::new(false), host: None, ssh: Mutex::new(None), connected: AtomicBool::new(true), waiting: Mutex::new(Vec::new()), hear, trying: AtomicBool::new(false), next: Mutex::new(None), hurry: AtomicBool::new(false), quiet: AtomicBool::new(false), eager: Mutex::new(None), want: Mutex::new(Vec::new()) };
        Ok(Attached { client: Arc::new(client), layout, panes, notes, fresh })
    }

    fn hello(mut s: UnixStream) -> io::Result<(UnixStream, String, Vec<Held>)> {
        s.set_read_timeout(Some(Duration::from_secs(5)))?;
        // The quake window comes back for its own panes; any other window
        // takes up those no window has.
        // One opened to show a terminal names it, and takes it up whatever
        // other window shows it.
        let want: Vec<u64> = crate::show_pane().into_iter().collect();
        s.write_all(&ToServer::Hello { proto: PROTO, window: window_id(), again: crate::quake_mode() || crate::again().is_some() || !want.is_empty(), want, about: about(), caps: caps() }.encode())?;
        let f = read_frame(&mut s)?;
        s.set_read_timeout(None)?;
        match ToClient::decode(&f) {
            Ok(ToClient::Welcome { layout, panes }) => Ok((s, layout, panes)),
            Ok(ToClient::Refused { why }) => Err(io::Error::new(io::ErrorKind::Unsupported, format!("the session running is from another version of jot ({why}); jot kill ends it"))),
            _ => Err(io::Error::new(io::ErrorKind::Unsupported, "the session running is from another version of jot; jot kill ends it")),
        }
    }

    /// The session's server started, apart from this window so that it
    /// outlives it.
    fn start(path: &std::path::Path) -> io::Result<(UnixStream, String, Vec<Held>)> {
        std::fs::create_dir_all(dir())?;
        server::launch(path)?;
        // Poll quickly at first (1 ms) since the server typically binds in 1-2 ms,
        // then back off to 10 ms up to ~2 s total.
        for i in 0..240 {
            if let Ok(s) = UnixStream::connect(path) {
                return Self::hello(s);
            }
            let ms = if i < 20 { 1 } else if i < 40 { 2 } else { 10 };
            std::thread::sleep(Duration::from_millis(ms));
        }
        Err(io::Error::new(io::ErrorKind::TimedOut, "the session did not start"))
    }

    fn send(&self, m: ToServer) {
        if !self.connected.load(Ordering::Acquire) {
            // Keys wait for the connection (a little of them); the rest is
            // said again, as it is then, on reconnecting.
            if let (ToServer::Input { pane, bytes }, Ok(mut w)) = (m, self.waiting.lock()) {
                if w.iter().map(|(_, b)| b.len()).sum::<usize>() < 64 << 10 {
                    w.push((pane, bytes));
                }
            }
            return;
        }
        if let Ok(mut w) = self.writer.lock() {
            let _ = w.write_all(&m.encode());
        }
    }

    /// A pane started in the session: the name it gave it, and its
    /// shell's process id.
    pub fn spawn(&self, cmd: &str, cwd: &std::path::Path, cols: u16, rows: u16, px: (u32, u32), key: &str) -> io::Result<(u64, i32)> {
        let rx = self.spawned.lock().map_err(|_| io::Error::other("poisoned"))?;
        self.send(ToServer::Spawn { cmd: cmd.into(), cwd: cwd.display().to_string(), cols, rows, px, key: key.into() });
        match rx.recv_timeout(Duration::from_secs(5)) {
            Ok((pane, pid)) if pid > 0 => Ok((pane, pid)),
            Ok(_) => Err(io::Error::other("could not start a shell")),
            Err(_) => Err(io::Error::new(io::ErrorKind::TimedOut, "the session did not answer")),
        }
    }

    pub fn input(&self, pane: u64, bytes: &[u8]) {
        if !self.connected.load(Ordering::Acquire) {
            if let Ok(mut w) = self.waiting.lock() {
                if w.iter().map(|(_, b)| b.len()).sum::<usize>() < 64 << 10 {
                    w.push((pane, bytes.to_vec()));
                }
            }
            return;
        }
        // Fast zero-allocation vectored write for keystrokes and pastes.
        let frame_len = (1 + 8 + 4 + bytes.len()) as u32;
        let mut hdr = [0u8; 17];
        hdr[0..4].copy_from_slice(&frame_len.to_le_bytes());
        hdr[4] = 2; // ToServer::Input tag
        hdr[5..13].copy_from_slice(&pane.to_le_bytes());
        hdr[13..17].copy_from_slice(&(bytes.len() as u32).to_le_bytes());
        if let Ok(mut w) = self.writer.lock() {
            let _ = write_all_pair(&mut *w, &hdr, bytes);
        }
    }

    pub fn resize(&self, pane: u64, cols: u16, rows: u16, px: (u32, u32)) {
        self.send(ToServer::Resize { pane, cols, rows, px });
    }

    pub fn close(&self, pane: u64) {
        if !self.detached.load(Ordering::Acquire) {
            self.send(ToServer::Close { pane });
        }
    }

    /// Terminals numbered as the window says (see ToServer::Renumber).
    /// A terminal of its session named (empty: its name taken back), there
    /// (see ToServer::Name).
    pub fn name(&self, pane: u64, name: &str) {
        self.send(ToServer::Name { pane, name: name.to_string() });
    }

    pub fn renumber(&self, numbers: Vec<(u64, u32)>) {
        self.send(ToServer::Renumber { numbers });
    }

    pub fn layout(&self, text: String) {
        self.send(ToServer::Layout { text });
    }

    #[allow(dead_code)] // parked with /tee
    pub fn tee(&self, pane: u64, tee: TeeState) {
        self.send(ToServer::Tee { pane, tee });
    }

    pub fn tee_stop(&self, pane: u64) {
        self.send(ToServer::TeeStop { pane });
    }

    pub fn queue(&self, pane: u64, queue: Queue) {
        self.send(ToServer::Queue { pane, queue });
    }

    pub fn signal(&self, pane: u64, sig: i32, job: bool) {
        self.send(ToServer::Signal { pane, sig, job });
    }

    pub fn list(&self) {
        self.send(ToServer::List);
    }

    pub fn take(&self, panes: Vec<u64>) {
        self.send(ToServer::Take { panes });
    }

    /// The pane no longer shown here; it runs on.
    pub fn release(&self, pane: u64) {
        if !self.detached.load(Ordering::Acquire) {
            self.send(ToServer::Release { pane });
        }
    }

    /// The window going, its session left running.
    pub fn detach(&self) {
        self.detached.store(true, Ordering::Release);
    }
}

fn listen(r: Box<dyn Read + Send>, spawned: Sender<(u64, i32)>, hear: Arc<dyn Fn(Heard) + Send + Sync>) {
    use std::io::BufRead;
    // 512 KB buffer so 256 KB coalesced Output frames always land whole on the zero-copy fast path.
    let mut r = io::BufReader::with_capacity(512 * 1024, r);
    const COALESCE_CAP: usize = 256 * 1024;
    loop {
        // Fast zero-syscall-per-field path when a complete Output frame is already in BufReader:
        // avoids 3x read_exact, avoids zero-filling the payload Vec, and coalesces any
        // back-to-back buffered Output frames for the same pane (zero added latency when idle).
        let buf = match r.fill_buf() {
            Ok([]) | Err(_) => break,
            Ok(b) => b,
        };
        if buf.len() >= 17 && buf[4] == 3 {
            let len = u32::from_le_bytes(buf[0..4].try_into().unwrap()) as usize;
            let pane = u64::from_le_bytes(buf[5..13].try_into().unwrap());
            let blen = u32::from_le_bytes(buf[13..17].try_into().unwrap()) as usize;
            if len >= 13 && 1 + 12 + blen == len && 17 + blen <= buf.len() {
                // Pre-scan `buf` for any back-to-back Output frames for the same pane
                // already sitting in `BufReader` so we allocate `Vec::with_capacity(total)`
                // ONCE with zero reallocations, zero extra memcpys, and zero added latency.
                let mut total = blen;
                let mut off = 17 + blen;
                let mut frames = 1usize;
                while total < COALESCE_CAP && buf.len() - off >= 17 && buf[off + 4] == 3 {
                    let nlen = u32::from_le_bytes(buf[off..off + 4].try_into().unwrap()) as usize;
                    let npane = u64::from_le_bytes(buf[off + 5..off + 13].try_into().unwrap());
                    let nblen = u32::from_le_bytes(buf[off + 13..off + 17].try_into().unwrap()) as usize;
                    if npane != pane || nlen < 13 || 1 + 12 + nblen != nlen || off + 17 + nblen > buf.len() {
                        break;
                    }
                    total += nblen;
                    off += 17 + nblen;
                    frames += 1;
                }
                let mut bytes = Vec::with_capacity(total);
                if frames == 1 {
                    bytes.extend_from_slice(&buf[17..17 + blen]);
                } else {
                    let mut p = 0usize;
                    for _ in 0..frames {
                        let fblen = u32::from_le_bytes(buf[p + 13..p + 17].try_into().unwrap()) as usize;
                        bytes.extend_from_slice(&buf[p + 17..p + 17 + fblen]);
                        p += 17 + fblen;
                    }
                }
                r.consume(off);
                hear(Heard::Output(pane, bytes));
                continue;
            }
        }
        let mut len_buf = [0u8; 4];
        if r.read_exact(&mut len_buf).is_err() {
            break;
        }
        let len = u32::from_le_bytes(len_buf) as usize;
        if len == 0 {
            continue;
        }
        let mut tag = [0u8; 1];
        if r.read_exact(&mut tag).is_err() {
            break;
        }
        // Fast zero-copy path for ToClient::Output (tag 3) that spans BufReader refills.
        if tag[0] == 3 && len >= 13 {
            let mut hdr = [0u8; 12];
            if r.read_exact(&mut hdr).is_err() {
                break;
            }
            let pane = u64::from_le_bytes(hdr[0..8].try_into().unwrap());
            let blen = u32::from_le_bytes(hdr[8..12].try_into().unwrap()) as usize;
            if 1 + 12 + blen == len {
                let mut bytes = vec![0u8; blen];
                if r.read_exact(&mut bytes).is_err() {
                    break;
                }
                hear(Heard::Output(pane, bytes));
                continue;
            }
            // Unexpected trailing bytes (shouldn't happen): bail cleanly.
            break;
        }
        let mut f = vec![0u8; len];
        f[0] = tag[0];
        if r.read_exact(&mut f[1..]).is_err() {
            break;
        }
        match ToClient::decode(&f) {
            Ok(ToClient::Output { pane, bytes }) => hear(Heard::Output(pane, bytes)),
            Ok(ToClient::Exit { pane }) => hear(Heard::Exit(pane)),
            Ok(ToClient::Mode { pane, raw }) => hear(Heard::Mode(pane, raw)),
            Ok(ToClient::Ran { pane, cmd }) => hear(Heard::Ran(pane, cmd)),
            Ok(ToClient::TeeLines { pane, lines }) => hear(Heard::TeeLines(pane, lines)),
            Ok(ToClient::TeeEnd { pane, lines, error }) => hear(Heard::TeeEnd(pane, lines, error)),
            Ok(ToClient::Proc { pane, proc }) => hear(Heard::Proc(pane, proc)),
            Ok(ToClient::Listing { workspaces, procs, titles }) => hear(Heard::Listing(workspaces, procs, titles)),
            Ok(ToClient::Taken { panes }) => hear(Heard::Taken(panes)),
            Ok(ToClient::Workspaces { specs, held }) => hear(Heard::Workspaces(specs, held)),
            Ok(ToClient::Numbers { numbers }) => hear(Heard::Numbers(numbers)),
            Ok(ToClient::Size { pane, cols, rows }) => hear(Heard::Size(pane, cols, rows)),
            Ok(ToClient::Restarting) => hear(Heard::Restarting),
            Ok(ToClient::Reopen { exe }) => hear(Heard::Reopen(exe)),
            Ok(ToClient::Projects { list }) => hear(Heard::Projects(list)),
            Ok(ToClient::Spawned { pane, pid }) => {
                let _ = spawned.send((pane, pid));
            }
            _ => {}
        }
    }
    hear(Heard::Gone);
}

/// The process at the other end of a socket: a session's server,
/// whatever its version.
pub fn server_pid(path: &std::path::Path) -> Option<i32> {
    use std::os::fd::AsRawFd;
    let s = UnixStream::connect(path).ok()?;
    let mut cred: libc::ucred = unsafe { std::mem::zeroed() };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    let ok = unsafe { libc::getsockopt(s.as_raw_fd(), libc::SOL_SOCKET, libc::SO_PEERCRED, &mut cred as *mut _ as *mut libc::c_void, &mut len) } == 0;
    (ok && cred.pid > 0).then_some(cred.pid)
}

/// What the session holds, asked without taking anything up.
pub fn peek() -> io::Result<ToClient> {
    let mut s = UnixStream::connect(socket())?;
    s.set_read_timeout(Some(Duration::from_secs(2)))?;
    s.write_all(&ToServer::Peek.encode())?;
    ToClient::decode(&read_frame(&mut s)?)
}

/// A jot's commit, of what it says it is: "jot 0.1.0 (1550c84)".
fn short(v: &str) -> String {
    v.split_once('(').and_then(|(_, r)| r.split_once(')')).map(|(s, _)| s.to_string()).unwrap_or_else(|| v.trim_start_matches("jot ").to_string())
}

/// A row of what `jot status` and `jot restart` list: what, how many, and a
/// few words only where there is something to say, lit when it is not as it
/// should be.
#[derive(Debug, PartialEq)]
struct Row {
    name: String,
    n: u32,
    note: String,
    warn: bool,
}

/// The terminals (`free` of them in no window), the windows here, the quake
/// window, then another machine's windows by its name. Noted: those that
/// are not the jot `me` (the session's: all of them behind is said once, not
/// a row each); after a restart (`left`), what is left to do.
fn overview(panes: u32, free: u32, list: &[(String, String, u32)], me: &str, host: &str, left: bool) -> Vec<Row> {

    let mut rows: Vec<(String, u32, Vec<String>)> = Vec::new();
    for (about, _, _) in list {
        let mut parts = about.split(" · ");
        let (v, on, kind) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""), parts.next().unwrap_or(""));
        let away = !on.is_empty() && on != host;
        let name = if away { on } else if kind.is_empty() { "windows" } else { kind };
        let at = rows.iter().position(|r| r.0 == name).unwrap_or_else(|| {
            rows.push((name.to_string(), 0, Vec::new()));
            rows.len() - 1
        });
        rows[at].1 += 1;
        if v != me {
            rows[at].2.push(if v.is_empty() { "an older jot".to_string() } else { short(v) });
        }
    }
    rows.sort_by_key(|r| match r.0.as_str() {
        "windows" => 0,
        "quake" => 1,
        "browser" => 2,
        _ => 3,
    });
    let mut out = vec![Row { name: "terminals".into(), n: panes, note: if free > 0 { format!("{free} in no window") } else { String::new() }, warn: false }];
    out.extend(rows.into_iter().map(|(name, n, old)| {
        let here = name == "windows" || name == "quake";
        let which = old.first().cloned().unwrap_or_default();
        let k = old.len() as u32;
        let many = if k == n { String::new() } else { format!("{k} ") };
        let note = match (k, left) {
            (0, _) => String::new(),
            (_, false) => format!("{many}on {which}"),
            (_, true) if here => format!("{many}still {which}, reopen to update"),
            (_, true) if name == "browser" => format!("{many}still {which}, reload its tab"),
            (_, true) => format!("{which}, update it there"),
        };
        Row { name, n, warn: !note.is_empty(), note }
    }));
    out
}

/// Bold, dim, yellow and back, where a terminal reads them.
fn inks() -> [&'static str; 4] {
    if unsafe { libc::isatty(1) } == 1 { ["\x1b[1m", "\x1b[2m", "\x1b[33m", "\x1b[0m"] } else { [""; 4] }
}

/// The rows, their names dim, their numbers in line.
fn print_rows(rows: &[Row]) {
    let [_, dim, warn, off] = inks();
    let w = rows.iter().map(|r| r.name.chars().count()).max().unwrap_or(0);
    let d = rows.iter().map(|r| r.n.to_string().len()).max().unwrap_or(1);
    for Row { name, n, note, warn: lit } in rows {
        let note = if note.is_empty() { String::new() } else { format!("   {}{note}{off}", if *lit { warn } else { dim }) };
        println!("  {dim}{name:w$}{off}   {n:>d$}{note}");
    }
}

/// `jot restart`: the session's server swapped for this jot (the one
/// installed now), every pane running on as it was, the windows reaching
/// it again by themselves; then the windows and the quake window too, each
/// closed and opened again as this jot, as it was (the palette's Restart jot
/// is this). It was asked for with --all; a window from then still says so
/// to the jot installed now, so it is taken and means nothing.
fn restart() -> i32 {
    let path = socket();
    let Ok(mut s) = UnixStream::connect(&path) else {
        println!("No session running.");
        return 0;
    };
    let before = server_pid(&path);
    // The windows of this machine, which are waited for: not one on
    // another (its ssh is made again) nor a browser's tab (a hidden one
    // takes its time), both told as they come.
    let here = |list: &[(String, String, u32)]| list.iter().filter(|(about, ..)| matches!(about.split(" · ").skip(1).collect::<Vec<_>>()[..], [on] | [on, "quake"] if on == hostname())).count();
    // (A tab of a jot before this says only that it is a window here.)
    let tabs = |list: &[(String, String, u32)]| list.iter().filter(|(about, ..)| about.ends_with(" · browser")).count();
    let (had, was) = match peek() {
        Ok(ToClient::Info { version, list, .. }) => (here(&list), version),
        _ => (0, String::new()),
    };
    let exe = match std::env::current_exe() {
        Ok(e) => e.to_string_lossy().trim_end_matches(" (deleted)").to_string(),
        Err(e) => {
            eprintln!("jot restart: which jot is this? {e}");
            return 1;
        }
    };
    let asked = s.set_read_timeout(Some(Duration::from_secs(5))).and_then(|_| s.write_all(&ToServer::Restart { exe: exe.clone() }.encode())).and_then(|_| read_frame(&mut s));
    if !matches!(asked.as_ref().map(|f| ToClient::decode(f)), Ok(Ok(ToClient::Restarting))) {
        println!("This session is too old to restart in place.");
        println!("Once: jot kill (its shells end), then jot.");
        return 1;
    }
    // The new server answering, in the same process.
    for _ in 0..500 {
        std::thread::sleep(Duration::from_millis(10));
        if matches!(peek(), Ok(ToClient::Info { .. })) {
            let me = crate::version();
            let [bold, dim, _, off] = inks();
            let from = if was.is_empty() || was == me { String::new() } else { format!("{dim}{} →{off} ", short(&was)) };
            println!("jot {from}{bold}{}{off}", short(&me));
            reopen_windows(&exe);
            crate::remote::quake_restart(&exe);
            // Said as it is, not as it should be: once every window here is
            // back as this jot, or has had its time to be.
            let host = hostname();
            let mut rows = Vec::new();
            for _ in 0..200 {
                let Ok(ToClient::Info { panes, list, .. }) = peek() else { continue };
                rows = overview(panes, 0, &list, &me, host, true);
                let back = here(&list) + tabs(&list) >= had && rows.iter().all(|r| !r.warn || !matches!(r.name.as_str(), "windows" | "quake"));
                if back {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            println!();
            print_rows(&rows);
            if before.is_none() || server_pid(&path) != before {
                crate::debuglog::log("jot restart: the server is a new process".to_string());
            }
            return 0;
        }
    }
    eprintln!("The new session did not answer. See ~/.local/state/jot/serve.log");
    1
}

/// The session's windows (those that can) told to close and open again as
/// the jot at `exe`: those back already at once, the others by the session
/// as each comes.
fn reopen_windows(exe: &str) {
    let told = UnixStream::connect(socket()).and_then(|mut s| s.write_all(&ToServer::Reopen { exe: exe.to_string() }.encode()));
    if let Err(e) = told {
        eprintln!("The windows could not be reopened: {e}");
    }
}

/// `jot status`: the session, what it holds and whether a window shows
/// it. `jot kill`: it ended, every pane with it, and any left by older
/// versions of jot.
/// `jot start [--in DIR] [--name NAME] COMMAND`: run in this machine's
/// session, started if it is not running: not the shell's (nor the ssh's)
/// this is typed in, which can end.
pub fn start_command(args: &[String]) -> i32 {
    let usage = || {
        eprintln!("jot start [--in DIR] [--name WORKSPACE] COMMAND    (jot start agy)");
        2
    };
    let (mut dir, mut name, mut i) = (None, String::new(), 1);
    while let Some(a) = args.get(i) {
        match (a.as_str(), args.get(i + 1)) {
            ("--", _) => {
                i += 1;
                break;
            }
            ("--in", Some(d)) => dir = Some(crate::persist::expand(d)),
            ("--name", Some(n)) => name = n.clone(),
            (a, _) if a.starts_with('-') => return usage(),
            _ => break,
        }
        i += 2;
    }
    // One word is a line as typed ("make && ./run"); several, as the shell
    // here took them apart.
    let cmd = match args.get(i..).unwrap_or(&[]) {
        [] => return usage(),
        [line] => line.clone(),
        words => words.iter().map(|w| crate::resume::quote(w)).collect::<Vec<_>>().join(" "),
    };
    let here = std::env::current_dir().unwrap_or_else(|_| crate::pty::home());
    let cwd = dir.map_or(here.clone(), |d| here.join(d));
    let Ok(cwd) = std::fs::canonicalize(&cwd) else {
        eprintln!("jot start: {} is not there", cwd.display());
        return 1;
    };
    let asked = session_stream().and_then(|mut s| {
        s.set_read_timeout(Some(Duration::from_secs(10)))?;
        s.write_all(&ToServer::Start { cmd: cmd.clone(), cwd: cwd.display().to_string(), name }.encode())?;
        read_frame(&mut s)
    });
    match asked.and_then(|f| ToClient::decode(&f)) {
        Ok(ToClient::Spawned { pid, .. }) if pid > 0 => {
            println!("{cmd} runs in {}", crate::persist::shorten(&cwd));
            0
        }
        Ok(_) => {
            eprintln!("jot start: could not start a terminal");
            1
        }
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => {
            eprintln!("jot start: the session running is older; jot restart first");
            1
        }
        Err(e) => {
            eprintln!("jot start: {e}");
            1
        }
    }
}

pub fn command(args: &[String]) -> i32 {
    match args.first().map(String::as_str) {
        Some("status") => match peek() {
            // The session's jot, what it holds, and what to do where a part
            // of it is not this jot; -v, its state in full.
            Ok(ToClient::Info { panes, version, windows, free, mut list, detail, .. }) => {
                let [bold, _, warn, off] = inks();
                let me = crate::version();
                println!("jot {bold}{}{off}", if version.is_empty() { "older than jot restart".to_string() } else { short(&version) });
                println!();
                // (A session from before windows said what they are.)
                list.resize(list.len().max(windows as usize), Default::default());
                let rows = overview(panes, free, &list, &version, hostname(), false);
                print_rows(&rows);
                if version.is_empty() {
                    println!("\n{warn}jot kill (its shells end), then jot, updates to {}{off}", short(&me));
                } else if version != me || rows.iter().any(|r| r.warn && matches!(r.name.as_str(), "windows" | "quake")) {
                    println!("\n{warn}jot restart updates to {}{off}", short(&me));
                }
                if args.iter().any(|a| a == "-v") && !detail.is_empty() {
                    println!();
                    print!("{detail}");
                }
                0
            }
            Ok(_) => {
                println!("The session running is from another version of jot (jot kill ends it).");
                0
            }
            Err(_) => {
                println!("No session running.");
                0
            }
        },
        Some("kill") => {
            // What it held, asked before it goes.
            let held = peek();
            let mut ended = 0;
            for path in std::iter::once(socket()).chain(old_sessions().into_iter().map(|(_, p)| p)) {
                if let Some(pid) = server_pid(&path) {
                    unsafe { libc::kill(pid, libc::SIGTERM) };
                    ended += 1;
                }
                let _ = std::fs::remove_file(&path);
            }
            if ended == 0 {
                println!("No session running.");
                return 0;
            }
            let [bold, dim, _, off] = inks();
            match held {
                Ok(ToClient::Info { panes, version, windows, mut list, .. }) => {
                    println!("jot {bold}{}{off} {dim}ended{off}", if version.is_empty() { "older".to_string() } else { short(&version) });
                    println!();
                    list.resize(list.len().max(windows as usize), Default::default());
                    let mut rows = overview(panes, 0, &list, &version, hostname(), false);
                    // (Which jot each ran no longer matters.)
                    rows.iter_mut().for_each(|r| r.note.clear());
                    print_rows(&rows);
                }
                _ => println!("jot {dim}ended{off}"),
            }
            0
        }
        Some("restart") => restart(),
        _ => 2,
    }
}

/// A session on another machine reached: ssh's ends, ssh itself, and what
/// the session holds for this window.
type Reached = (Box<dyn Write + Send>, Box<dyn Read + Send>, Option<std::process::Child>, String, Vec<Held>);

/// This machine's session reached again, by its socket, after its server
/// was swapped for a newer one: the window's ends of the connection, and
/// the panes it holds for this window.
fn reach_local(again: bool, want: Vec<u64>) -> io::Result<(UnixStream, UnixStream, Vec<Held>)> {
    let mut s = UnixStream::connect(socket())?;
    s.set_read_timeout(Some(Duration::from_secs(5)))?;
    s.write_all(&ToServer::Hello { proto: PROTO, window: window_id(), again, want, about: about(), caps: caps() }.encode())?;
    let f = read_frame(&mut s)?;
    s.set_read_timeout(None)?;
    match ToClient::decode(&f) {
        Ok(ToClient::Welcome { panes, .. }) => Ok((s.try_clone()?, s, panes)),
        Ok(ToClient::Refused { why }) => Err(io::Error::new(io::ErrorKind::Unsupported, format!("the session running is from another version of jot ({why}); jot kill ends it"))),
        _ => Err(io::Error::new(io::ErrorKind::Unsupported, "the session running is from another version of jot; jot kill ends it")),
    }
}

/// The longest wait between tries of a machine nothing is shown of.
const QUIET_WAIT: Duration = Duration::from_secs(300);

/// How long another machine's session may say nothing as it is reached.
const HELLO_WAIT: Duration = Duration::from_secs(20);

/// Looks after an ssh being waited on: ends it when nothing has come from
/// it for too long, which ends the read that waits.
struct Hush {
    last: Arc<Mutex<Instant>>,
    /// Done waiting, or ended by it.
    over: Arc<AtomicBool>,
    silent: Arc<AtomicBool>,
}

impl Hush {
    fn over(pid: i32, most: Duration) -> Hush {
        let h = Hush { last: Arc::new(Mutex::new(Instant::now())), over: Arc::new(AtomicBool::new(false)), silent: Arc::new(AtomicBool::new(false)) };
        let (last, over, silent) = (h.last.clone(), h.over.clone(), h.silent.clone());
        std::thread::spawn(move || {
            while !over.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(100));
                let Ok(last) = last.lock() else { return };
                // (The lock held: done() waits, so its ssh is still its own.)
                if last.elapsed() > most && !over.swap(true, Ordering::AcqRel) {
                    silent.store(true, Ordering::Release);
                    unsafe { libc::kill(pid, libc::SIGTERM) };
                }
            }
        });
        h
    }

    fn heard<'a, R: Read>(&self, r: &'a mut R) -> impl Read + use<'a, R> {
        struct Heard<'a, R>(&'a mut R, Arc<Mutex<Instant>>);
        impl<R: Read> Read for Heard<'_, R> {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                let n = self.0.read(buf)?;
                if let Ok(mut l) = self.1.lock() {
                    *l = Instant::now();
                }
                Ok(n)
            }
        }
        Heard(r, self.last.clone())
    }

    /// No longer waited on. Whether it was ended for saying nothing.
    fn done(self) -> bool {
        let _last = self.last.lock();
        self.over.store(true, Ordering::Release);
        self.silent.load(Ordering::Acquire)
    }
}

/// ssh to `host`, `jot bridge` there, and hello.
fn reach(host: &str, again: bool, want: Vec<u64>) -> io::Result<Reached> {
    #[cfg(not(target_arch = "wasm32"))]
    if crate::reach::dial::knows(host) {
        // Reached by its key (reach/dial.rs): on this network, or from
        // anywhere once signed in with Google.
        let mut s = crate::reach::dial::dial(host).map_err(|e| io::Error::new(e.kind(), format!("{host}: {e}")))?;
        let _ = s.set_read_timeout(Some(Duration::from_secs(20)));
        let hello = s
            .write_all(&ToServer::Hello { proto: PROTO, window: afar_window_id(), again, want, about: about(), caps: caps() | FROM_AFAR | LEAN }.encode())
            .and_then(|_| read_frame(&mut s));
        let f = hello.map_err(|e| io::Error::new(e.kind(), format!("{host}: {e}")))?;
        let _ = s.set_read_timeout(None);
        let r = s.try_clone()?;
        return match ToClient::decode(&f) {
            Ok(ToClient::Welcome { layout, panes }) => Ok((Box::new(s), Box::new(r), None, layout, panes)),
            Ok(ToClient::Refused { why }) => Err(io::Error::new(io::ErrorKind::Unsupported, format!("{host} runs another version of jot ({why})"))),
            _ => Err(io::Error::new(io::ErrorKind::Unsupported, format!("{host} runs another version of jot"))),
        };
    }
    #[cfg(target_os = "android")]
    {
        // Direct loopback TCP to the forwarded `jot bridge` port: eliminates
        // spawning `/system/bin/nc`, its extra pipes/copies, and enables TCP_NODELAY.
        let port: u16 = std::env::var("JOT_BRIDGE_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(5690);
        let mut s = std::net::TcpStream::connect(("127.0.0.1", port))
            .map_err(|e| io::Error::new(e.kind(), format!("{host}: {e}")))?;
        let _ = s.set_nodelay(true);
        let _ = s.set_read_timeout(Some(Duration::from_secs(10)));
        let hello = s
            .write_all(&ToServer::Hello { proto: PROTO, window: afar_window_id(), again, want, about: about(), caps: caps() | FROM_AFAR | LEAN }.encode())
            .and_then(|_| read_frame(&mut s));
        let f = hello.map_err(|e| io::Error::new(e.kind(), format!("{host}: {e}")))?;
        let _ = s.set_read_timeout(None);
        let r = s.try_clone()?;
        match ToClient::decode(&f) {
            Ok(ToClient::Welcome { layout, panes }) => Ok((Box::new(s), Box::new(r), None, layout, panes)),
            Ok(ToClient::Refused { why }) => Err(io::Error::new(io::ErrorKind::Unsupported, format!("{host} runs another version of jot ({why})"))),
            _ => Err(io::Error::new(io::ErrorKind::Unsupported, format!("{host} runs another version of jot"))),
        }
    }
    #[cfg(not(target_os = "android"))]
    {
        use std::process::{Command, Stdio};
        // jot where the user put it: on the PATH, ~/.local/bin, or mise's.
        let remote = "exec env PATH=\"$HOME/.local/bin:$HOME/.local/share/mise/shims:$HOME/.cargo/bin:$PATH\" jot bridge";
        // Alive checks every 5 s, two missed: a dead connection is known in
        // about ten seconds, and reached again.
        let mut cmd = Command::new("ssh");
        cmd.args(["-T", "-o", "BatchMode=yes", "-o", "ConnectTimeout=10", "-o", "ServerAliveInterval=5", "-o", "ServerAliveCountMax=2", host, remote]);
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let mut w = child.stdin.take().unwrap();
        let mut r = child.stdout.take().unwrap();
        // A link that dies with ssh through, before the session answers, says
        // nothing, and an ssh sharing another's connection (ControlMaster)
        // does not look: ended once nothing has come for a while. However
        // long a slow link takes, as long as it comes.
        let hush = Hush::over(child.id() as i32, HELLO_WAIT);
        // What ssh or the far side says when it fails, kept for the error.
        let said = Arc::new(Mutex::new(String::new()));
        if let Some(mut e) = child.stderr.take() {
            let said = said.clone();
            std::thread::spawn(move || {
                let mut buf = [0u8; 4096];
                while let Ok(n) = e.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    if let Ok(mut s) = said.lock() {
                        s.push_str(&String::from_utf8_lossy(&buf[..n]));
                    }
                }
            });
        }
        let failed = |e: io::Error| {
            std::thread::sleep(Duration::from_millis(200));
            let s = said.lock().map(|s| s.trim().to_string()).unwrap_or_default();
            io::Error::new(e.kind(), if s.is_empty() { format!("{host}: {e}") } else { format!("{host}: {s}") })
        };
        let hello = w.write_all(&ToServer::Hello { proto: PROTO, window: afar_window_id(), again, want, about: about(), caps: caps() | FROM_AFAR }.encode()).and_then(|_| read_frame(&mut hush.heard(&mut r)));
        let silent = hush.done();
        let f = match hello {
            Ok(f) => f,
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(if silent { io::Error::new(io::ErrorKind::TimedOut, format!("{host}: connection timed out")) } else { failed(e) });
            }
        };
        match ToClient::decode(&f) {
            Ok(ToClient::Welcome { layout, panes }) => Ok((Box::new(w), Box::new(r), Some(child), layout, panes)),
            Ok(ToClient::Refused { why }) => Err(io::Error::new(io::ErrorKind::Unsupported, format!("{host} runs another version of jot ({why})"))),
            _ => Err(io::Error::new(io::ErrorKind::Unsupported, format!("{host} runs another version of jot"))),
        }
    }
}

impl Client {
    /// The session on another machine, reached by ssh: `jot bridge` there
    /// passes what is said between ssh and that machine's session,
    /// starting it if it is not running.
    pub fn open_remote(host: &str, hear: impl Fn(Heard) + Send + Sync + 'static) -> io::Result<Attached> {
        let hear: Arc<dyn Fn(Heard) + Send + Sync> = Arc::new(hear);
        let want: Vec<u64> = crate::show_pane().into_iter().collect();
        // Back after jot restart, as the same window (and the quake window
        // always): its terminals there given back, not started anew.
        let again = crate::quake_mode() || crate::again().is_some() || !want.is_empty();
        let (w, r, child, layout, panes) = reach(host, again, want)?;
        let (tx, rx) = channel();
        let h = hear.clone();
        std::thread::Builder::new().name("mux".into()).spawn(move || listen(r, tx, h))?;
        let client = Client { writer: Mutex::new(w), spawned: Mutex::new(rx), detached: AtomicBool::new(false), mute: AtomicBool::new(false), host: Some(host.to_string()), ssh: Mutex::new(child), connected: AtomicBool::new(true), waiting: Mutex::new(Vec::new()), hear, trying: AtomicBool::new(false), next: Mutex::new(None), hurry: AtomicBool::new(false), quiet: AtomicBool::new(false), eager: Mutex::new(None), want: Mutex::new(Vec::new()) };
        Ok(Attached { client: Arc::new(client), layout, panes, notes: Vec::new(), fresh: false })
    }

    /// The connection to another machine dropped: reached again in the
    /// background, a second after, then longer, up to ten. What it holds
    /// then is told (Heard::Back); keys typed meanwhile follow.
    pub fn reconnect(self: &Arc<Self>) {
        if !self.connected.swap(false, Ordering::AcqRel) {
            return;
        }
        if let Some(mut c) = self.ssh.lock().ok().and_then(|mut c| c.take()) {
            let _ = c.kill();
            let _ = c.wait();
        }
        // This machine's is back at once (`jot restart`, its socket open all
        // along); another's link was lost.
        self.retry(true, if self.host.is_none() { Duration::from_millis(20) } else { Duration::from_millis(500) });
    }

    /// Another machine's session, to be reached in the background: the
    /// window goes on meanwhile, and is told (Heard::Back) when it is,
    /// or (Heard::Failed) why not, the first time it is not.
    pub fn lazy(host: &str, hear: impl Fn(Heard) + Send + Sync + 'static) -> Arc<Client> {
        let (_tx, rx) = channel();
        let me = Arc::new(Client { writer: Mutex::new(Box::new(io::sink())), spawned: Mutex::new(rx), detached: AtomicBool::new(false), mute: AtomicBool::new(false), host: Some(host.to_string()), ssh: Mutex::new(None), connected: AtomicBool::new(false), waiting: Mutex::new(Vec::new()), hear: Arc::new(hear), trying: AtomicBool::new(false), next: Mutex::new(None), hurry: AtomicBool::new(false), quiet: AtomicBool::new(false), eager: Mutex::new(None), want: Mutex::new(Vec::new()) });
        me.retry(true, Duration::ZERO);
        me
    }

    /// A pane of its session this window shows, to be asked for.
    pub fn want(&self, pane: u64) {
        if let Ok(mut w) = self.want.lock() {
            if !w.contains(&pane) {
                w.push(pane);
            }
        }
    }

    /// Tried again, after it failed and gave up (another /connect to it).
    pub fn try_again(self: &Arc<Self>) {
        if !self.connected() {
            self.detached.store(false, Ordering::Release);
            self.retry(true, Duration::ZERO);
        }
    }

    /// Stops trying to reach it (at once, not after its wait).
    pub fn give_up(&self) {
        self.detached.store(true, Ordering::Release);
        self.hurry.store(true, Ordering::Release);
    }

    /// Reached in the background: after `first`, then waits doubling to
    /// ten seconds (a quiet one's to QUIET_WAIT). `again`: it had been reached, and wants back only the
    /// panes it had.
    fn retry(self: &Arc<Self>, again: bool, first: Duration) {
        let host = self.host.clone();
        if self.trying.swap(true, Ordering::AcqRel) {
            return;
        }
        let me = self.clone();
        std::thread::spawn(move || {
            let mut wait = first;
            let mut told = false;
            loop {
                if me.detached.load(Ordering::Acquire) {
                    me.trying.store(false, Ordering::Release);
                    return;
                }
                // Waited out, a moment at a time: "try now" cuts it short.
                let at = Instant::now() + wait;
                if let Ok(mut n) = me.next.lock() {
                    *n = Some(at);
                }
                while Instant::now() < at {
                    if me.hurry.swap(false, Ordering::AcqRel) {
                        // Asked for: from the start, often again.
                        wait = Duration::from_millis(500);
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(100).min(at.saturating_duration_since(Instant::now())));
                }
                if let Ok(mut n) = me.next.lock() {
                    *n = None;
                }
                if me.detached.load(Ordering::Acquire) {
                    me.trying.store(false, Ordering::Release);
                    return;
                }
                let want = me.want.lock().map(|w| w.clone()).unwrap_or_default();
                // Another machine by ssh; this one's by its socket (its server
                // swapped for a newer one, `jot restart`).
                let reached = match &host {
                    Some(host) => reach(host, again, want).map(|(w, r, child, _, panes)| (w, r, child, panes)),
                    None => reach_local(again, want).map(|(w, r, panes)| (Box::new(w) as Box<dyn Write + Send>, Box::new(r) as Box<dyn Read + Send>, None, panes)),
                };
                match reached {
                    Ok((w, r, child, panes)) => {
                        let (tx, rx) = channel();
                        if let (Ok(mut wr), Ok(mut sp), Ok(mut ssh)) = (me.writer.lock(), me.spawned.lock(), me.ssh.lock()) {
                            *wr = w;
                            *sp = rx;
                            *ssh = child;
                        }
                        // Told what it holds before keys typed meanwhile go,
                        // so the window has its panes back first; and before
                        // what the session says after (its shared workspaces,
                        // with terminals the window is to take up), so that
                        // is heard after this, not before.
                        (me.hear)(Heard::Back(panes));
                        let h = me.hear.clone();
                        let _ = std::thread::Builder::new().name("mux".into()).spawn(move || listen(r, tx, h));
                        me.connected.store(true, Ordering::Release);
                        let keys = me.waiting.lock().map(|mut w| std::mem::take(&mut *w)).unwrap_or_default();
                        for (pane, bytes) in keys {
                            me.send(ToServer::Input { pane, bytes });
                        }
                        me.trying.store(false, Ordering::Release);
                        return;
                    }
                    Err(e) if e.kind() == io::ErrorKind::Unsupported => {
                        (me.hear)(Heard::Failed(e.to_string()));
                        me.trying.store(false, Ordering::Release);
                        (me.hear)(Heard::Gone);
                        return;
                    }
                    Err(e) => {
                        if !told {
                            told = true;
                            (me.hear)(Heard::Failed(e.to_string()));
                        }
                        let least = if host.is_none() { Duration::from_millis(50) } else { Duration::from_secs(1) };
                        let eager = me.eager.lock().ok().and_then(|e| *e).is_some_and(|t| t > Instant::now());
                        let most = if me.quiet.load(Ordering::Acquire) && !eager { QUIET_WAIT } else { Duration::from_secs(10) };
                        wait = (wait * 2).clamp(least, most);
                    }
                }
            }
        });
    }

    /// Whether it is still being tried (not given up), and when next.
    pub fn trying(&self) -> bool {
        self.trying.load(Ordering::Acquire)
    }

    pub fn next_try(&self) -> Option<Instant> {
        self.next.lock().ok().and_then(|n| *n)
    }

    /// Nothing of it shown: tried less and less often, until asked for.
    pub fn quiet(&self, on: bool) {
        self.quiet.store(on, Ordering::Release);
    }

    /// Asked for: tried now, not when its wait is out, and every few seconds
    /// for a minute; started again if given up.
    pub fn try_now(self: &Arc<Self>) {
        if let Ok(mut e) = self.eager.lock() {
            *e = Some(Instant::now() + Duration::from_secs(60));
        }
        if self.trying() {
            self.hurry.store(true, Ordering::Release);
        } else {
            self.try_again();
        }
    }

    /// Whether the session can be reached now.
    pub fn connected(&self) -> bool {
        self.connected.load(Ordering::Acquire)
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        if let Some(mut c) = self.ssh.lock().ok().and_then(|mut c| c.take()) {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

/// A session's hello over `s` (as a window from afar says it), and how
/// long its answer took and how big it was: `jot reach try`, to see where
/// a connection stops.
pub fn probe_hello(s: &mut (impl Read + Write)) -> io::Result<String> {
    let t = std::time::Instant::now();
    s.write_all(&ToServer::Hello { proto: PROTO, window: afar_window_id(), again: false, want: Vec::new(), about: about(), caps: caps() | FROM_AFAR | LEAN }.encode())?;
    let f = read_frame(s)?;
    let what = match ToClient::decode(&f) {
        Ok(ToClient::Welcome { panes, .. }) => format!("welcome, {} terminals", panes.len()),
        Ok(ToClient::Refused { why }) => format!("refused: {why}"),
        _ => "something else".into(),
    };
    Ok(format!("{what}: {} bytes in {:?}", f.len(), t.elapsed()))
}

/// This machine's session, reached by its socket, started if it is not
/// running (it outlives whoever reached it): for `jot bridge` and `jot
/// gate`.
pub fn session_stream() -> io::Result<UnixStream> {
    let path = socket();
    let stream = match UnixStream::connect(&path) {
        Ok(s) => s,
        Err(_) => {
            let _ = std::fs::remove_file(&path);
            std::fs::create_dir_all(dir()).and_then(|_| server::launch(&path)).map_err(|e| io::Error::new(e.kind(), format!("could not start the session: {e}")))?;
            let mut s = None;
            for _ in 0..200 {
                if let Ok(c) = UnixStream::connect(&path) {
                    s = Some(c);
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            s.ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "the session did not start"))?
        }
    };
    tune_socket(&stream);
    Ok(stream)
}

/// `jot bridge`, run by ssh from a window on another machine: what comes
/// in on stdin goes to this machine's session, what it says goes out on
/// stdout, until either side ends. The session is started if it is not
/// running, and outlives the bridge.
pub fn bridge() -> i32 {
    let stream = match session_stream() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("jot bridge: {e}");
            return 1;
        }
    };
    let Ok(mut to_session) = stream.try_clone() else { return 1 };
    std::thread::spawn(move || {
        let mut stdin = io::stdin().lock();
        let mut buf = vec![0u8; 64 << 10];
        loop {
            match stdin.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if to_session.write_all(&buf[..n]).is_err() {
                        break;
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        let _ = to_session.shutdown(std::net::Shutdown::Both);
        std::process::exit(0);
    });
    let mut from_session = stream;
    let mut buf = vec![0u8; 64 << 10];
    loop {
        match from_session.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                let mut written = 0usize;
                while written < n {
                    let w = unsafe { libc::write(libc::STDOUT_FILENO, buf.as_ptr().add(written) as *const libc::c_void, n - written) };
                    if w > 0 {
                        written += w as usize;
                    } else if w < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                        continue;
                    } else {
                        return 0;
                    }
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    0
}

/// The quake window's name in the session (an odd number, as every
/// window's is).
pub const QUAKE_WINDOW: u64 = 0x6a6f_7444_726f_7001;

/// The quake window of machine `host`, to another machine's session: a
/// name of its own there, so that it and that machine's own quake window
/// (QUAKE_WINDOW) do not each put the other out on reaching the session,
/// which ends that machine's quake window as soon as it is shown. Its top
/// half is QUAKE_WINDOW's, so the session still knows it for a quake
/// window (is_quake).
pub fn quake_window_of(host: &str) -> u64 {
    // FNV-1a: the same for a machine whatever jot was built with.
    let h = host.bytes().fold(0x811c_9dc5u32, |h, b| (h ^ b as u32).wrapping_mul(0x0100_0193)) | 1;
    let h = if h == QUAKE_WINDOW as u32 { h ^ 2 } else { h };
    (QUAKE_WINDOW & !0xffff_ffff) | h as u64
}

/// Whether window `w` is a quake window: this machine's, or another's.
pub fn is_quake(w: u64) -> bool {
    w >> 32 == QUAKE_WINDOW >> 32
}

/// This window's name to another machine's session: its own name (as to
/// this machine's), but the quake window's is its machine's.
fn afar_window_id() -> u64 {
    if crate::quake_mode() {
        quake_window_of(&hostname())
    } else {
        window_id()
    }
}

/// This window's name to the session, the same while it is open: what it
/// had is given back to it on reconnecting, even from a connection the
/// session has not yet seen drop.
pub fn window_id() -> u64 {
    static ID: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *ID.get_or_init(|| {
        // The quake window is always the same window, so that a new one takes
        // up the panes the last one had, and only those.
        if crate::quake_mode() {
            return QUAKE_WINDOW;
        }
        // Opened again by `jot restart`: the same window as before.
        if let Some(id) = crate::again() {
            return id;
        }
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64);
        t ^ ((std::process::id() as u64) << 32) | 1
    })
}

/// A pane's name in the window: its machine's place among the window's
/// machines, and its name in that machine's session. This machine's
/// panes (place 0) keep their session's names.
pub fn app_id(machine: usize, pane: u64) -> u64 {
    ((machine as u64) << 40) | pane
}

/// A window's pane name as its machine and its session's name for it.
pub fn split_id(id: u64) -> (usize, u64) {
    // (The top byte, a second view's number, is not part of it.)
    let id = base_id(id);
    ((id >> 40) as usize, id & ((1 << 40) - 1))
}

/// One of a session's workspaces, as a window that does not show it
/// lists it: its layout (a workspace's text in a session file), and
/// whether another window shows it.
#[derive(Clone, Debug)]
pub struct Listed {
    pub spec: String,
    pub panes: Vec<u64>,
    pub elsewhere: bool,
    /// A pane in no workspace: what it runs, or its folder; empty for a
    /// workspace.
    pub label: String,
    /// Whether it runs something now (a pane in no workspace).
    pub running: bool,
}

/// A terminal shown in more than one pane of a window has a name for each,
/// its view's number in the top byte: 0 for the first. Its terminal's name,
/// without it.
pub fn base_id(id: u64) -> u64 {
    id & ((1 << 56) - 1)
}

/// The name of view `v` of terminal `base` in a window.
pub fn view_id(base: u64, v: u64) -> u64 {
    base_id(base) | (v << 56)
}

/// What the window says it is, for jot status: which jot, on which
/// machine, and whether it is the quake window.
fn about() -> String {
    let kind = if cfg!(target_arch = "wasm32") { " · browser" } else if crate::quake_mode() { " · quake" } else { "" };
    format!("{} · {}{kind}", crate::version(), hostname())
}

/// This machine's name, read once: it is asked for at every frame. Empty
/// when it cannot be told.
pub fn hostname() -> &'static str {
    static NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    NAME.get_or_init(|| std::fs::read_to_string("/proc/sys/kernel/hostname").map(|h| h.trim().to_string()).unwrap_or_default())
}

/// The same, for showing.
pub fn this_machine() -> String {
    Some(hostname()).filter(|h| !h.is_empty()).unwrap_or("this machine").to_string()
}

/// A window that shares workspaces with the other windows of a session
/// (Hello's caps): the session keeps them, and tells it their changes.
pub const CAN_SHARE: u32 = 1;

/// A window that takes its terminals' numbers from their sessions (the
/// same in every window), and says a renumbering to them.
pub const CAN_NUMBER: u32 = 2;

/// A window that closes and opens again as a newer jot when told
/// (ToClient::Reopen, `jot restart`).
pub const CAN_REOPEN: u32 = 4;

/// A window that shows another machine's terminals in that machine's
/// projects, with the names given there (ToClient::Projects), and names one
/// there (ToServer::Name).
pub const CAN_PROJECT: u32 = 8;

/// A window on another machine, reached through ssh: the session sizes
/// its terminals by its own windows while one shows them, not by this one
/// (its font and its splits are its own). A session from before this has
/// no use for it, and a window says it whatever the session.
pub const FROM_AFAR: u32 = 16;

/// A window that wants only the end of each terminal's log (a phone,
/// through a relay): all of it was 57 MB for 27 terminals, minutes on 5G
/// through n0's relay. A session from before this sends all of it.
pub const LEAN: u32 = 32;

/// How much of each terminal's log a LEAN window gets: a screen redrawn
/// and some of what came before it.
pub const LEAN_TAIL: usize = 64 << 10;

/// The end of a terminal's log (as log_entries reads it): its last
/// `limit` bytes of output, whole entries, after the size in force there.
pub fn log_tail(log: &[u8], limit: usize) -> Vec<u8> {
    let entries: Vec<Entry> = log_entries(log).collect();
    let mut room = limit;
    let mut cut = entries.len();
    let mut kept = false;
    while cut > 0 {
        if let Entry::Bytes(b) = &entries[cut - 1] {
            // The last output kept whatever its size: a screen to show.
            if b.len() > room && kept {
                break;
            }
            room = room.saturating_sub(b.len());
            kept = true;
        }
        cut -= 1;
    }
    if cut == 0 {
        return log.to_vec();
    }
    let size = entries[..cut].iter().rev().find_map(|e| match e {
        Entry::Size(c, r) => Some((*c, *r)),
        _ => None,
    });
    let mut o = Vec::with_capacity(limit + 64);
    let put_size = |o: &mut Vec<u8>, c: u16, r: u16| {
        o.push(1);
        o.extend_from_slice(&c.to_le_bytes());
        o.extend_from_slice(&r.to_le_bytes());
    };
    // (Not when the first entry kept sets one of its own.)
    if let Some((c, r)) = size.filter(|_| !matches!(entries.get(cut), Some(Entry::Size(..)))) {
        put_size(&mut o, c, r);
    }
    for e in &entries[cut..] {
        match e {
            Entry::Bytes(b) => {
                o.push(0);
                o.extend_from_slice(&(b.len() as u32).to_le_bytes());
                o.extend_from_slice(b);
            }
            Entry::Size(c, r) => put_size(&mut o, *c, *r),
            Entry::Time(ms) => {
                o.push(2);
                o.extend_from_slice(&ms.to_le_bytes());
            }
        }
    }
    o
}

#[cfg(test)]
mod lean_tests {
    use super::*;

    fn bytes(o: &mut Vec<u8>, b: &[u8]) {
        o.push(0);
        o.extend_from_slice(&(b.len() as u32).to_le_bytes());
        o.extend_from_slice(b);
    }

    #[test]
    fn a_log_s_tail_keeps_its_last_output_after_the_size_then() {
        let mut log = vec![1, 80, 0, 24, 0];
        bytes(&mut log, &[b'a'; 100]);
        log.extend_from_slice(&[1, 120, 0, 40, 0]);
        bytes(&mut log, &[b'b'; 100]);
        bytes(&mut log, &[b'c'; 100]);
        let t = log_tail(&log, 250);
        let e: Vec<Entry> = log_entries(&t).collect();
        assert!(matches!(e[0], Entry::Size(120, 40)));
        assert!(matches!(e[1], Entry::Bytes(b) if b[0] == b'b'));
        assert!(matches!(e[2], Entry::Bytes(b) if b[0] == b'c'));
        assert_eq!(e.len(), 3);
        // Small enough: as it was.
        assert_eq!(log_tail(&log, 1 << 20), log);
    }
}

/// What this window can do, said in its hello: a regular window shares
/// workspaces (the quake window has its own, and does not); every window
/// takes its terminals' numbers from their sessions.
fn caps() -> u32 {
    if crate::quake_mode() {
        CAN_NUMBER | CAN_PROJECT
    } else {
        CAN_SHARE | CAN_NUMBER | CAN_REOPEN | CAN_PROJECT
    }
}

#[cfg(test)]
mod quake_tests {
    use super::*;

    #[test]
    fn each_machines_quake_window_is_its_own_and_a_quake_window() {
        let (a, b) = (quake_window_of("skyfall"), quake_window_of("woodwind"));
        assert!(a != b && a != QUAKE_WINDOW && b != QUAKE_WINDOW);
        assert_eq!(a, quake_window_of("skyfall"));
        assert!(is_quake(a) && is_quake(b) && is_quake(QUAKE_WINDOW));
        assert!(a & 1 == 1 && b & 1 == 1);
        assert!(!is_quake(0x1234_5678_9abc_def1));
    }
}

#[cfg(test)]
mod restart_words {
    use super::overview;

    fn said(list: &[&str]) -> Vec<String> {
        rows(0, list, true)
    }

    fn rows(free: u32, list: &[&str], left: bool) -> Vec<String> {
        let list: Vec<(String, String, u32)> = list.iter().map(|a| (a.to_string(), String::new(), 1)).collect();
        overview(7, free, &list, "jot 0.1.0 (new)", "woodwind", left).into_iter().map(|r| format!("{} {} {}", r.name, r.n, r.note).trim_end().to_string()).collect()
    }

    /// Counts alone when all is well; a few words where something is not.
    #[test]
    fn restart_says_little_unless_something_is_left_behind() {
        let (new, old) = ("jot 0.1.0 (new)", "jot 0.1.0 (old)");
        assert_eq!(said(&[&format!("{new} · woodwind · quake"), &format!("{new} · woodwind"), new]), ["terminals 7", "windows 2", "quake 1"]);
        assert_eq!(said(&[]), ["terminals 7"]);
        assert_eq!(said(&[new, old]), ["terminals 7", "windows 2 1 still old, reopen to update"]);
        assert_eq!(said(&[""]), ["terminals 7", "windows 1 still an older jot, reopen to update"]);
        assert_eq!(said(&[new, &format!("{old} · skyfall")]), ["terminals 7", "windows 1", "skyfall 1 old, update it there"]);
    }

    #[test]
    fn status_is_the_same_rows() {
        let (new, old) = ("jot 0.1.0 (new)", "jot 0.1.0 (old)");
        assert_eq!(rows(2, &[new, old, &format!("{old} · woodwind · quake")], false), ["terminals 7 2 in no window", "windows 2 1 on old", "quake 1 on old"]);
    }
}
