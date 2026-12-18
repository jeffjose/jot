//! A connection to the session's server, written to without waiting.
//!
//! The server writes every window's frames from its one loop. A client
//! that stopped reading (the phone, through `jot gate`, asleep or out of
//! reach) once filled its socket and the loop waited on it: no window got
//! a key through, nothing printed, `jot restart` hung (2026-12-18). Now a
//! frame goes straight into the socket when it takes it; what it does not
//! take waits here, in order, for a thread of the connection's own to
//! write. A client that falls far behind, or takes nothing for long, is
//! let go (it connects again, as after a restart).

use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// How far behind a client may fall before it is let go: well past a
/// window's first screens and scrollback.
const MAX_BEHIND: usize = 64 << 20;
/// How long a client may take nothing at all before it is let go.
const STUCK: Duration = Duration::from_secs(30);
/// Behind by this much, a client still reading is waited for a moment
/// (up to PACE) before more is queued: output piles up meanwhile and goes
/// in fewer, bigger frames, as when the server waited on every write.
const SOFT: usize = 1 << 20;
const PACE: Duration = Duration::from_millis(20);
/// Reading, a client that took a chunk this recently.
const READING: Duration = Duration::from_millis(250);

#[derive(Default)]
struct Out {
    /// What waits to be written, in order.
    buf: Vec<u8>,
    /// The writer thread has some of it, or will: nothing goes straight
    /// into the socket until it has written all.
    busy: bool,
    /// Started, the writer thread.
    writer: bool,
    /// Let go: nothing more is written.
    dead: bool,
    /// Closed: the writer ends the connection once it has written all.
    closing: bool,
    /// When the writer last took a chunk to write (or it was first busy).
    moved: Option<Instant>,
    /// The server waits for it to take one.
    pacing: bool,
}

pub(crate) struct Conn {
    stream: UnixStream,
    out: Arc<(Mutex<Out>, Condvar)>,
}

impl Conn {
    pub(crate) fn new(stream: UnixStream) -> Conn {
        Conn { stream, out: Arc::new((Mutex::new(Out::default()), Condvar::new())) }
    }

    pub(crate) fn stream(&self) -> &UnixStream {
        &self.stream
    }

    /// `bytes` written, or left to the writer thread: never waited on.
    fn push(&self, mut bytes: &[u8]) -> io::Result<()> {
        let (lock, cv) = &*self.out;
        let mut o = lock.lock().unwrap_or_else(|e| e.into_inner());
        if o.dead || o.closing {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        if !o.busy {
            let fd = self.stream.as_raw_fd();
            while !bytes.is_empty() {
                // SAFETY: a live socket of ours, and a slice we hold.
                let n = unsafe { libc::send(fd, bytes.as_ptr().cast(), bytes.len(), libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL) };
                if n >= 0 {
                    bytes = &bytes[n as usize..];
                    continue;
                }
                let e = io::Error::last_os_error();
                match e.kind() {
                    io::ErrorKind::Interrupted => continue,
                    io::ErrorKind::WouldBlock => break,
                    _ => {
                        o.dead = true;
                        return Err(e);
                    }
                }
            }
            if bytes.is_empty() {
                return Ok(());
            }
            o.busy = true;
            o.moved = Some(Instant::now());
        }
        if o.buf.len() + bytes.len() > MAX_BEHIND {
            o.dead = true;
            drop(o);
            crate::debuglog::log(format!("session: a client {} MB behind let go", MAX_BEHIND >> 20));
            let _ = self.stream.shutdown(std::net::Shutdown::Both);
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        o.buf.extend_from_slice(bytes);
        if !o.writer {
            let stream = self.stream.try_clone()?;
            // A write that moves nothing this long fails, and the client is
            // let go. (The socket is only read elsewhere; reads are not timed.)
            stream.set_write_timeout(Some(STUCK))?;
            let out = self.out.clone();
            std::thread::Builder::new().name("conn-out".into()).spawn(move || write_out(stream, out))?;
            o.writer = true;
        }
        cv.notify_one();
        // Far behind but reading: a moment for it to take what waits. One
        // that takes nothing (stuck) is not waited for at all.
        if o.buf.len() > SOFT && o.moved.is_some_and(|t| t.elapsed() < READING) {
            let until = Instant::now() + PACE;
            o.pacing = true;
            while o.buf.len() > SOFT && !o.dead {
                let now = Instant::now();
                if now >= until {
                    break;
                }
                o = cv.wait_timeout(o, until - now).unwrap_or_else(|e| e.into_inner()).0;
            }
            o.pacing = false;
        }
        Ok(())
    }

    /// The connection ended: at once if nothing waits to be written, else
    /// by the writer once it has written it (a last Restarting, Info).
    pub(crate) fn shutdown(&self, how: std::net::Shutdown) -> io::Result<()> {
        let (lock, cv) = &*self.out;
        let mut o = lock.lock().unwrap_or_else(|e| e.into_inner());
        if o.busy && !o.dead {
            o.closing = true;
            cv.notify_one();
            return Ok(());
        }
        o.dead = true;
        drop(o);
        self.stream.shutdown(how)
    }

    /// Waited for, until `until` at most: all that waits written (before
    /// the server is swapped, which ends the writers).
    pub(crate) fn drain(&self, until: Instant) {
        let (lock, cv) = &*self.out;
        let mut o = lock.lock().unwrap_or_else(|e| e.into_inner());
        while o.busy && !o.dead {
            let now = Instant::now();
            if now >= until {
                return;
            }
            o = cv.wait_timeout(o, until - now).unwrap_or_else(|e| e.into_inner()).0;
        }
    }
}

impl Drop for Conn {
    fn drop(&mut self) {
        // The writer ends with it, what it has not written dropped; unless
        // closed, when it writes it first (up to STUCK).
        let (lock, cv) = &*self.out;
        let mut o = lock.lock().unwrap_or_else(|e| e.into_inner());
        if !o.closing {
            o.dead = true;
        }
        drop(o);
        cv.notify_all();
    }
}

impl Write for Conn {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.push(buf)?;
        Ok(buf.len())
    }
    fn write_all(&mut self, buf: &[u8]) -> io::Result<()> {
        self.push(buf)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The connection's writer: what waits, written in order, waiting on the
/// client as long as it takes (up to STUCK at a time).
fn write_out(mut stream: UnixStream, out: Arc<(Mutex<Out>, Condvar)>) {
    let (lock, cv) = &*out;
    let mut chunk = Vec::new();
    loop {
        {
            let mut o = lock.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if o.dead {
                    return;
                }
                if !o.buf.is_empty() {
                    break;
                }
                // All written: frames go straight to the socket again.
                o.busy = false;
                cv.notify_all();
                if o.closing {
                    o.dead = true;
                    let _ = stream.shutdown(std::net::Shutdown::Both);
                    return;
                }
                o = cv.wait(o).unwrap_or_else(|e| e.into_inner());
            }
            chunk.clear();
            std::mem::swap(&mut chunk, &mut o.buf);
            o.moved = Some(Instant::now());
            if o.pacing {
                cv.notify_all();
            }
        }
        if let Err(e) = stream.write_all(&chunk) {
            let mut o = lock.lock().unwrap_or_else(|e| e.into_inner());
            if !o.dead {
                o.dead = true;
                drop(o);
                crate::debuglog::log(format!("session: a client let go, not reading: {e}"));
                let _ = stream.shutdown(std::net::Shutdown::Both);
            }
            cv.notify_all();
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    /// A client that reads nothing does not hold up the one writing to it.
    #[test]
    fn stuck_client_never_blocks() {
        let (a, _b) = UnixStream::pair().unwrap();
        let mut c = Conn::new(a);
        let frame = vec![7u8; 64 * 1024];
        let t = Instant::now();
        for _ in 0..200 {
            c.write_all(&frame).unwrap();
        }
        assert!(t.elapsed() < Duration::from_secs(2), "writing waited on the client");
    }

    /// Frames arrive whole and in order, the direct ones and the queued.
    #[test]
    fn order_kept() {
        let (a, mut b) = UnixStream::pair().unwrap();
        let mut c = Conn::new(a);
        let reader = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            let mut all = Vec::new();
            b.read_to_end(&mut all).unwrap();
            all
        });
        let mut want = Vec::new();
        for i in 0..20_000u32 {
            let f = i.to_le_bytes().repeat(16);
            want.extend_from_slice(&f);
            c.write_all(&f).unwrap();
        }
        c.shutdown(std::net::Shutdown::Both).unwrap();
        c.drain(Instant::now() + Duration::from_secs(5));
        let got = reader.join().unwrap();
        assert_eq!(got.len(), want.len());
        assert!(got == want);
    }

    /// Far enough behind, a client is let go.
    #[test]
    fn far_behind_let_go() {
        let (a, _b) = UnixStream::pair().unwrap();
        let mut c = Conn::new(a);
        let frame = vec![1u8; 1 << 20];
        let mut failed = false;
        for _ in 0..(MAX_BEHIND >> 20) + 8 {
            if c.write_all(&frame).is_err() {
                failed = true;
                break;
            }
        }
        assert!(failed);
    }
}
