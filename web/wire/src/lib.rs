//! What jot in a browser and the session's server say to each other, over
//! one WebSocket: both ends' names for the messages, and their fields.
//!
//! jot in a browser is jot itself, built for wasm; what it asks of the
//! system it runs on (files, processes, sockets) is asked of the machine
//! the session is on. From the browser: an id, an op (below), its fields.
//! To it: the id, a kind, its fields. Ids are the browser's; a stream (a
//! process's output, a socket) has one of its own.

// Files.
pub const READ: u8 = 1; // path -> bytes
pub const WRITE: u8 = 2; // path, bytes
pub const STAT: u8 = 3; // path, follow -> Stat
pub const LIST: u8 = 4; // path -> n, (name, kind, ino)*
pub const MKDIR: u8 = 5; // path
pub const UNLINK: u8 = 6; // path
pub const RMDIR: u8 = 7; // path
pub const RENAME: u8 = 8; // from, to
pub const READLINK: u8 = 9; // path -> str
pub const SYMLINK: u8 = 10; // target, path
pub const OPEN: u8 = 11; // path, OPEN_* -> handle, Stat
pub const PREAD: u8 = 12; // handle, offset, n -> bytes
pub const PWRITE: u8 = 13; // handle, offset (APPEND: at its end), bytes -> n
pub const FSTAT: u8 = 14; // handle -> Stat
pub const CLOSE: u8 = 15; // handle
pub const SETLEN: u8 = 16; // handle, length

pub const APPEND: u64 = u64::MAX;
pub const OPEN_READ: u32 = 1;
pub const OPEN_WRITE: u32 = 2;
pub const OPEN_APPEND: u32 = 4;
pub const OPEN_CREATE: u32 = 8;
pub const OPEN_EXCL: u32 = 16;
pub const OPEN_TRUNC: u32 = 32;

// Processes.
/// program, args, clear env, env (name, set?, value)*, cwd, stdin, stdout,
/// stderr (NULL, PIPE, INHERIT, or FILE and a handle), own group, then the
/// streams its stdout and stderr are told on -> child, pid
pub const SPAWN: u8 = 30;
pub const STDIN: u8 = 31; // child, bytes (no answer)
pub const STDIN_END: u8 = 32; // child (no answer)
pub const WAIT: u8 = 33; // child -> status (as wait(2) has it)
pub const KILL_CHILD: u8 = 34; // child, signal
pub const TRY_WAIT: u8 = 35; // child -> ended, status
pub const KILL: u8 = 36; // pid (or -group), signal
pub const FORGET: u8 = 37; // child (no answer): reaped when it ends

pub const IO_NULL: u8 = 0;
pub const IO_PIPE: u8 = 1;
pub const IO_INHERIT: u8 = 2;
pub const IO_FILE: u8 = 3;

// Sockets: the stream's id is the request's field, chosen by the browser.
pub const CONNECT: u8 = 40; // path, stream
pub const SEND: u8 = 41; // stream, bytes (no answer)
pub const SHUT: u8 = 42; // stream (no answer)

// To the browser.
pub const OK: u8 = 0;
pub const ERR: u8 = 1; // errno, what it says
pub const DATA: u8 = 2; // a stream's bytes, the rest of the message
pub const END: u8 = 3; // a stream ended
/// From the page, not the server: keys, the pointer, its size. Its id is 0.
pub const PAGE: u8 = 4;

pub const KIND_FILE: u8 = 0;
pub const KIND_DIR: u8 = 1;
pub const KIND_LINK: u8 = 2;
pub const KIND_OTHER: u8 = 3;

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Stat {
    pub kind: u8,
    pub mode: u32,
    pub dev: u64,
    pub ino: u64,
    pub nlink: u64,
    pub size: u64,
    /// Nanoseconds since the epoch.
    pub atime: u64,
    pub mtime: u64,
    pub ctime: u64,
}

#[derive(Default)]
pub struct Out(pub Vec<u8>);

impl Out {
    pub fn new(id: u32, op: u8) -> Out {
        let mut o = Out(Vec::with_capacity(64));
        o.u32(id).u8(op);
        o
    }
    pub fn u8(&mut self, v: u8) -> &mut Self {
        self.0.push(v);
        self
    }
    pub fn u32(&mut self, v: u32) -> &mut Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn i32(&mut self, v: i32) -> &mut Self {
        self.u32(v as u32)
    }
    pub fn u64(&mut self, v: u64) -> &mut Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn bytes(&mut self, v: &[u8]) -> &mut Self {
        self.u32(v.len() as u32);
        self.0.extend_from_slice(v);
        self
    }
    pub fn stat(&mut self, s: &Stat) -> &mut Self {
        self.u8(s.kind).u32(s.mode);
        for v in [s.dev, s.ino, s.nlink, s.size, s.atime, s.mtime, s.ctime] {
            self.u64(v);
        }
        self
    }
}

/// A message's fields, read in turn; None when it is cut short.
pub struct In<'a>(pub &'a [u8]);

impl<'a> In<'a> {
    pub fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        if self.0.len() < n {
            return None;
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Some(a)
    }
    pub fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }
    pub fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    pub fn i32(&mut self) -> Option<i32> {
        Some(self.u32()? as i32)
    }
    pub fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }
    pub fn bytes(&mut self) -> Option<&'a [u8]> {
        let n = self.u32()? as usize;
        self.take(n)
    }
    pub fn str(&mut self) -> Option<String> {
        Some(String::from_utf8_lossy(self.bytes()?).into_owned())
    }
    pub fn stat(&mut self) -> Option<Stat> {
        Some(Stat { kind: self.u8()?, mode: self.u32()?, dev: self.u64()?, ino: self.u64()?, nlink: self.u64()?, size: self.u64()?, atime: self.u64()?, mtime: self.u64()?, ctime: self.u64()? })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_said_is_what_is_heard() {
        let s = Stat { kind: KIND_DIR, mode: 0o755, dev: 1, ino: 2, nlink: 3, size: 4, atime: 5, mtime: 6, ctime: 7 };
        let mut o = Out::new(9, STAT);
        o.bytes(b"a\xffb").i32(-3).stat(&s);
        let mut i = In(&o.0);
        assert_eq!((i.u32(), i.u8()), (Some(9), Some(STAT)));
        assert_eq!(i.bytes(), Some(&b"a\xffb"[..]));
        assert_eq!((i.i32(), i.stat()), (Some(-3), Some(s)));
        assert_eq!(i.u8(), None);
    }

    #[test]
    fn a_length_past_the_end_is_refused() {
        assert_eq!(In(&[255, 255, 255, 255, 1]).bytes(), None);
    }
}
