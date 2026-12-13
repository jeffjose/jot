//! The files std asks the system for, on this target: the calls of
//! wasi_snapshot_preview1 to do with files, answered by the session's
//! machine. The page's glue points std's imports at these (its clock,
//! environment and randomness it answers itself). "/" there is handed
//! over as an open folder, as wasi has it, and every path is under it.

use crate::link::ask;
use jot_web_wire::{self as wire, In, Stat};
use std::collections::HashMap;
use std::io;
use std::sync::{Arc, Mutex};

const ROOT: u32 = 3;
const BADF: u32 = 8;
const INVAL: u32 = 28;
const IO: u32 = 29;
const SPIPE: u32 = 70;

/// wasi's number for a Linux error.
pub fn errno(linux: i32) -> u32 {
    match linux {
        1 => 63,
        2 => 44,
        3 => 71,
        4 => 27,
        9 => BADF,
        10 => 12,
        11 => 6,
        13 => 2,
        17 => 20,
        18 => 75,
        20 => 54,
        21 => 31,
        22 => INVAL,
        26 => 74,
        28 => 51,
        29 => SPIPE,
        30 => 69,
        32 => 64,
        36 => 37,
        39 => 55,
        40 => 32,
        104 => 15,
        110 => 73,
        111 => 14,
        _ => IO,
    }
}

fn code(e: &io::Error) -> u32 {
    e.raw_os_error().map_or(IO, |e| e as u32)
}

struct Open {
    path: String,
    /// The server's handle; none for a folder.
    handle: Option<u32>,
    at: Mutex<u64>,
    append: bool,
    stat: Stat,
    /// A folder's entries, kept from its first page to its last.
    list: Mutex<Option<Arc<Vec<(String, u8, u64)>>>>,
}

impl Drop for Open {
    fn drop(&mut self) {
        if let Some(h) = self.handle {
            let _ = ask(wire::CLOSE, |o| {
                o.u32(h);
            });
        }
    }
}

static FILES: Mutex<Option<(u32, HashMap<u32, Arc<Open>>)>> = Mutex::new(None);

fn file(fd: u32) -> Option<Arc<Open>> {
    FILES.lock().unwrap().as_ref()?.1.get(&fd).cloned()
}

/// The server's handle of an open file, for a process given it.
pub fn handle(fd: u32) -> Option<u32> {
    file(fd)?.handle
}

unsafe fn text<'a>(at: *const u8, len: usize) -> &'a str {
    std::str::from_utf8(std::slice::from_raw_parts(at, len)).unwrap_or("")
}

/// The whole path of one under an open folder.
unsafe fn path(dir: u32, at: *const u8, len: usize) -> Result<String, u32> {
    let p = text(at, len);
    let p = p.strip_prefix("./").unwrap_or(p);
    let p = if p == "." { "" } else { p };
    if p.starts_with('/') {
        return Ok(p.to_string());
    }
    let base = if dir == ROOT { String::new() } else { file(dir).ok_or(BADF)?.path.trim_end_matches('/').to_string() };
    Ok(if p.is_empty() && !base.is_empty() { base } else { format!("{base}/{p}") })
}

fn kind(k: u8) -> u8 {
    match k {
        wire::KIND_FILE => 4,
        wire::KIND_DIR => 3,
        wire::KIND_LINK => 7,
        _ => 0,
    }
}

unsafe fn put_stat(s: &Stat, out: *mut u8) {
    let p = out as *mut u64;
    for (i, v) in [s.dev, s.ino, kind(s.kind) as u64, s.nlink, s.size, s.atime, s.mtime, s.ctime].into_iter().enumerate() {
        p.add(i).write_unaligned(v);
    }
}

fn stat_of(r: io::Result<Vec<u8>>) -> Result<Stat, u32> {
    let b = r.map_err(|e| code(&e))?;
    In(&b).stat().ok_or(IO)
}

fn plain(r: io::Result<Vec<u8>>) -> u32 {
    r.map_or_else(|e| code(&e), |_| 0)
}

macro_rules! ok {
    ($e:expr) => {
        match $e {
            Ok(v) => v,
            Err(e) => return e,
        }
    };
}

#[no_mangle]
pub unsafe extern "C" fn jot_path_filestat_get(dir: u32, flags: u32, p: *const u8, n: usize, out: *mut u8) -> u32 {
    let p = ok!(path(dir, p, n));
    let s = ok!(stat_of(ask(wire::STAT, |o| {
        o.bytes(p.as_bytes()).u8((flags & 1) as u8);
    })));
    put_stat(&s, out);
    0
}

#[no_mangle]
pub unsafe extern "C" fn jot_path_open(dir: u32, _look: u32, p: *const u8, n: usize, oflags: u32, rights: u64, _inherit: u64, fdflags: u32, out: *mut u32) -> u32 {
    let p = ok!(path(dir, p, n));
    let mut how = 0;
    for (on, bit) in [
        (rights & (1 << 1) != 0, wire::OPEN_READ),
        (rights & (1 << 6) != 0, wire::OPEN_WRITE),
        (fdflags & 1 != 0, wire::OPEN_APPEND),
        (oflags & 1 != 0, wire::OPEN_CREATE),
        (oflags & 4 != 0, wire::OPEN_EXCL),
        (oflags & 8 != 0, wire::OPEN_TRUNC),
    ] {
        if on {
            how |= bit;
        }
    }
    let folder = oflags & 2 != 0;
    let (handle, stat) = if folder {
        let s = ok!(stat_of(ask(wire::STAT, |o| {
            o.bytes(p.as_bytes()).u8(1);
        })));
        if s.kind != wire::KIND_DIR {
            return 54;
        }
        (None, s)
    } else {
        let b = ok!(ask(wire::OPEN, |o| {
            o.bytes(p.as_bytes()).u32(how);
        })
        .map_err(|e| code(&e)));
        let mut i = In(&b);
        let (Some(h), Some(s)) = (i.u32(), i.stat()) else { return IO };
        (Some(h), s)
    };
    let mut f = FILES.lock().unwrap();
    let (next, files) = f.get_or_insert_with(|| (ROOT + 1, HashMap::new()));
    while files.contains_key(next) {
        *next += 1;
    }
    let fd = *next;
    *next = if fd > 1 << 20 { ROOT + 1 } else { fd + 1 };
    files.insert(fd, Arc::new(Open { path: p, handle, at: Mutex::new(0), append: how & wire::OPEN_APPEND != 0, stat, list: Mutex::new(None) }));
    *out = fd;
    0
}

#[no_mangle]
pub extern "C" fn jot_fd_close(fd: u32) -> u32 {
    let gone = FILES.lock().unwrap().as_mut().and_then(|f| f.1.remove(&fd));
    if gone.is_some() { 0 } else { BADF }
}

/// wasi's iovec: where, and how long.
type Vecs = *const (*mut u8, usize);

fn pread(f: &Open, at: u64, n: usize) -> Result<Vec<u8>, u32> {
    let h = f.handle.ok_or(31u32)?;
    ask(wire::PREAD, |o| {
        o.u32(h).u64(at).u32(n as u32);
    })
    .map_err(|e| code(&e))
}

unsafe fn scatter(b: &[u8], v: Vecs, n: usize) {
    let mut b = b;
    for i in 0..n {
        let (p, l) = *v.add(i);
        let k = l.min(b.len());
        std::ptr::copy_nonoverlapping(b.as_ptr(), p, k);
        b = &b[k..];
    }
}

unsafe fn gather(v: Vecs, n: usize) -> Vec<u8> {
    let mut b = Vec::new();
    for i in 0..n {
        let (p, l) = *v.add(i);
        b.extend_from_slice(std::slice::from_raw_parts(p, l));
    }
    b
}

unsafe fn room(v: Vecs, n: usize) -> usize {
    (0..n).map(|i| (*v.add(i)).1).sum()
}

#[no_mangle]
pub unsafe extern "C" fn jot_fd_read(fd: u32, v: Vecs, n: usize, out: *mut usize) -> u32 {
    let f = ok!(file(fd).ok_or(BADF));
    let mut at = f.at.lock().unwrap();
    let b = ok!(pread(&f, *at, room(v, n)));
    scatter(&b, v, n);
    *at += b.len() as u64;
    *out = b.len();
    0
}

#[no_mangle]
pub unsafe extern "C" fn jot_fd_pread(fd: u32, v: Vecs, n: usize, at: u64, out: *mut usize) -> u32 {
    let f = ok!(file(fd).ok_or(BADF));
    let b = ok!(pread(&f, at, room(v, n)));
    scatter(&b, v, n);
    *out = b.len();
    0
}

fn pwrite(f: &Open, at: u64, b: &[u8]) -> Result<usize, u32> {
    let h = f.handle.ok_or(31u32)?;
    let r = ask(wire::PWRITE, |o| {
        o.u32(h).u64(at).bytes(b);
    })
    .map_err(|e| code(&e))?;
    In(&r).u32().map(|n| n as usize).ok_or(IO)
}

#[no_mangle]
pub unsafe extern "C" fn jot_fd_write(fd: u32, v: Vecs, n: usize, out: *mut usize) -> u32 {
    let f = ok!(file(fd).ok_or(BADF));
    let mut at = f.at.lock().unwrap();
    let k = ok!(pwrite(&f, if f.append { wire::APPEND } else { *at }, &gather(v, n)));
    *at += k as u64;
    *out = k;
    0
}

#[no_mangle]
pub unsafe extern "C" fn jot_fd_pwrite(fd: u32, v: Vecs, n: usize, at: u64, out: *mut usize) -> u32 {
    let f = ok!(file(fd).ok_or(BADF));
    *out = ok!(pwrite(&f, at, &gather(v, n)));
    0
}

fn fstat(f: &Open) -> Result<Stat, u32> {
    match f.handle {
        Some(h) => stat_of(ask(wire::FSTAT, |o| {
            o.u32(h);
        })),
        None => Ok(f.stat),
    }
}

#[no_mangle]
pub unsafe extern "C" fn jot_fd_seek(fd: u32, by: i64, whence: u32, out: *mut u64) -> u32 {
    let f = ok!(file(fd).ok_or(BADF));
    let mut at = f.at.lock().unwrap();
    let from = match whence {
        0 => 0,
        1 => *at,
        _ => ok!(fstat(&f)).size,
    };
    *at = ok!(from.checked_add_signed(by).ok_or(INVAL));
    *out = *at;
    0
}

#[no_mangle]
pub unsafe extern "C" fn jot_fd_filestat_get(fd: u32, out: *mut u8) -> u32 {
    let s = if fd == ROOT {
        Stat { kind: wire::KIND_DIR, ..Stat::default() }
    } else {
        let f = ok!(file(fd).ok_or(BADF));
        ok!(fstat(&f))
    };
    put_stat(&s, out);
    0
}

#[no_mangle]
pub unsafe extern "C" fn jot_fd_fdstat_get(fd: u32, out: *mut u8) -> u32 {
    let (k, flags) = match fd {
        ROOT => (3, 0u16),
        _ => {
            let f = ok!(file(fd).ok_or(BADF));
            (kind(f.stat.kind), f.append as u16)
        }
    };
    std::ptr::write_bytes(out, 0, 24);
    *out = k;
    (out.add(2) as *mut u16).write_unaligned(flags);
    (out.add(8) as *mut u64).write_unaligned(u64::MAX);
    (out.add(16) as *mut u64).write_unaligned(u64::MAX);
    0
}

#[no_mangle]
pub extern "C" fn jot_fd_fdstat_set_flags(_fd: u32, _flags: u32) -> u32 {
    0
}

#[no_mangle]
pub extern "C" fn jot_fd_filestat_set_size(fd: u32, size: u64) -> u32 {
    let Some(h) = handle(fd) else { return BADF };
    plain(ask(wire::SETLEN, |o| {
        o.u32(h).u64(size);
    }))
}

#[no_mangle]
pub extern "C" fn jot_fd_sync(_fd: u32) -> u32 {
    0
}

#[no_mangle]
pub unsafe extern "C" fn jot_fd_readdir(fd: u32, buf: *mut u8, len: usize, from: u64, out: *mut usize) -> u32 {
    let (dir, kept) = if fd == ROOT { ("/".to_string(), None) } else { let f = ok!(file(fd).ok_or(BADF)); (f.path.clone(), Some(f)) };
    let had = kept.as_ref().filter(|_| from != 0).and_then(|f| f.list.lock().unwrap().clone());
    let list = match had {
        Some(l) => l,
        None => {
            let b = ok!(ask(wire::LIST, |o| {
                o.bytes(dir.as_bytes());
            })
            .map_err(|e| code(&e)));
            let mut i = In(&b);
            let n = i.u32().unwrap_or(0);
            let l = Arc::new((0..n).map_while(|_| Some((i.str()?, i.u8()?, i.u64()?))).collect::<Vec<_>>());
            if let Some(f) = &kept {
                *f.list.lock().unwrap() = Some(l.clone());
            }
            l
        }
    };
    // Entries one after another, the last cut short where the room ends:
    // a full buffer says there are more.
    let mut at = 0;
    for (i, (name, k, ino)) in list.iter().enumerate().skip(from as usize) {
        let mut e = [0u8; 24];
        e[0..8].copy_from_slice(&(i as u64 + 1).to_le_bytes());
        e[8..16].copy_from_slice(&ino.to_le_bytes());
        e[16..20].copy_from_slice(&(name.len() as u32).to_le_bytes());
        e[20] = kind(*k);
        for part in [&e[..], name.as_bytes()] {
            let n = part.len().min(len - at);
            std::ptr::copy_nonoverlapping(part.as_ptr(), buf.add(at), n);
            at += n;
        }
        if at == len {
            break;
        }
    }
    *out = at;
    0
}

unsafe fn one(op: u8, dir: u32, p: *const u8, n: usize) -> u32 {
    let p = ok!(path(dir, p, n));
    plain(ask(op, |o| {
        o.bytes(p.as_bytes());
    }))
}

#[no_mangle]
pub unsafe extern "C" fn jot_path_create_directory(dir: u32, p: *const u8, n: usize) -> u32 {
    one(wire::MKDIR, dir, p, n)
}

#[no_mangle]
pub unsafe extern "C" fn jot_path_remove_directory(dir: u32, p: *const u8, n: usize) -> u32 {
    one(wire::RMDIR, dir, p, n)
}

#[no_mangle]
pub unsafe extern "C" fn jot_path_unlink_file(dir: u32, p: *const u8, n: usize) -> u32 {
    one(wire::UNLINK, dir, p, n)
}

#[no_mangle]
pub unsafe extern "C" fn jot_path_rename(dir: u32, p: *const u8, n: usize, to_dir: u32, q: *const u8, m: usize) -> u32 {
    let (p, q) = (ok!(path(dir, p, n)), ok!(path(to_dir, q, m)));
    plain(ask(wire::RENAME, |o| {
        o.bytes(p.as_bytes()).bytes(q.as_bytes());
    }))
}

#[no_mangle]
pub unsafe extern "C" fn jot_path_symlink(target: *const u8, m: usize, dir: u32, p: *const u8, n: usize) -> u32 {
    let (t, p) = (text(target, m), ok!(path(dir, p, n)));
    plain(ask(wire::SYMLINK, |o| {
        o.bytes(t.as_bytes()).bytes(p.as_bytes());
    }))
}

#[no_mangle]
pub unsafe extern "C" fn jot_path_readlink(dir: u32, p: *const u8, n: usize, buf: *mut u8, len: usize, out: *mut usize) -> u32 {
    let p = ok!(path(dir, p, n));
    let b = ok!(ask(wire::READLINK, |o| {
        o.bytes(p.as_bytes());
    })
    .map_err(|e| code(&e)));
    let b = ok!(In(&b).bytes().ok_or(IO));
    let n = b.len().min(len);
    std::ptr::copy_nonoverlapping(b.as_ptr(), buf, n);
    *out = n;
    0
}
