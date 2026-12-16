//! jot in a browser: `jot web-host`, started and ended by the session's
//! server (`jot serve`) when the web setting is on. It gives the page
//! (web/page) and jot built for wasm, and over one WebSocket a window's
//! worth of this machine: the files, processes and session socket that
//! jot asks for (web/wire). A process of its own, so that nothing it does
//! can end the session, and what it starts is its own to wait for.
//!
//! What can reach it can do all this user can. So: only this machine's
//! programs (127.0.0.1), only this user's, and only the page it gave (the
//! Origin and Host checked: any site open in the browser can try to reach
//! a local port). Who may come in is [`admit`]'s to say, for every request
//! alike: signing in, when it listens for other machines, goes there.

use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt};
use std::os::unix::net::UnixStream;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, SystemTime};

use crate::webstate::{self, State};
use jot_web_wire::{self as wire, In, Out, Stat};

/// What the page is made of. The wasm is built by
/// build.rs; JOT_WEB_DIR, for working on them, has them read
/// anew each time.
const PAGE: &str = include_str!("../web/page/index.html");
const SCRIPTS: [(&str, &str); 3] = [("/page.js", include_str!("../web/page/page.js")), ("/link.js", include_str!("../web/page/link.js")), ("/thread.js", include_str!("../web/page/thread.js"))];
static WASM: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/jot.wasm.gz"));

/// A message longer than this is not jot's.
const LONGEST: u64 = 256 << 20;

/// The port it is on: JOT_WEB_PORT, else the setting. None: not on.
pub fn port(c: &crate::persist::Config) -> Option<u16> {
    match std::env::var("JOT_WEB_PORT").ok().and_then(|p| p.parse().ok()) {
        Some(0) => None,
        Some(p) => Some(p),
        None => (c.web && c.web_port != 0).then_some(c.web_port),
    }
}

/// The server's hold on it: started, ended and started again as the
/// settings say. It ends by itself when this end of its stdin goes: when
/// the server ends, or is swapped for a newer one, which starts its own.
#[derive(Default)]
pub struct Host {
    running: Option<(u16, i32, ChildStdin)>,
    config: Option<Option<SystemTime>>,
}

impl Host {
    /// Whether jot is in the browser: the session stays, with no terminals.
    pub fn on(&self) -> bool {
        self.running.is_some()
    }

    /// Looked at now and then: whether the settings changed.
    pub fn check(&mut self) {
        // Ended by itself: started again.
        if self.running.as_ref().is_some_and(|r| unsafe { libc::kill(r.1, 0) } != 0) {
            self.running = None;
            self.config = None;
        }
        let now = std::fs::metadata(crate::persist::config_path()).and_then(|m| m.modified()).ok();
        if self.config == Some(now) {
            return;
        }
        self.config = Some(now);
        let want = port(&crate::persist::load_config());
        if self.running.as_ref().map(|r| r.0) == want {
            return;
        }
        self.running = None;
        webstate::say(want.map(State::Starting).as_ref());
        let Some(port) = want else { return };
        let Ok(exe) = std::env::current_exe() else { return };
        // The server's own children are reaped as they end (pty::reap).
        match Command::new(exe).args(["web-host", &port.to_string()]).stdin(Stdio::piped()).stdout(Stdio::null()).spawn() {
            Ok(mut c) => self.running = c.stdin.take().map(|i| (port, c.id() as i32, i)),
            Err(e) => crate::debuglog::log(format!("web: not started: {e}")),
        }
    }
}

/// `jot web-host PORT`.
pub fn run(port: u16) -> i32 {
    std::thread::spawn(|| {
        let _ = io::copy(&mut io::stdin().lock(), &mut io::sink());
        std::process::exit(0);
    });
    // The one before may be on its way out; another program's may stay.
    let mut tried = 0;
    let listener = loop {
        match TcpListener::bind(("127.0.0.1", port)) {
            Ok(l) => break l,
            Err(e) => {
                // Told once it has stayed a moment, not the one before it.
                if tried == 3 {
                    let who = holder(port).unwrap_or_default();
                    crate::debuglog::log(format!("web: port {port}: {e} ({who})"));
                    webstate::say(Some(&State::Taken(port, who)));
                }
                tried += 1;
                std::thread::sleep(Duration::from_millis(500));
            }
        }
    };
    webstate::say(Some(&State::On(port)));
    for s in listener.incoming().flatten() {
        std::thread::spawn(move || {
            let _ = s.set_nodelay(true);
            let _ = s.set_read_timeout(Some(Duration::from_secs(30)));
            let _ = serve(s, port);
        });
    }
    0
}

struct Request {
    method: String,
    path: String,
    head: HashMap<String, String>,
}

impl Request {
    fn read(r: &mut impl BufRead) -> io::Result<Option<Request>> {
        let mut r = r.take(64 << 10);
        let mut line = String::new();
        if r.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        let mut w = line.split_whitespace();
        let (method, path) = (w.next().unwrap_or("").to_string(), w.next().unwrap_or("").to_string());
        let mut head = HashMap::new();
        loop {
            let mut l = String::new();
            if r.read_line(&mut l)? == 0 || l.trim().is_empty() {
                break;
            }
            if let Some((k, v)) = l.split_once(':') {
                head.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
            }
        }
        Ok(Some(Request { method, path, head }))
    }
    fn head(&self, k: &str) -> &str {
        self.head.get(k).map_or("", String::as_str)
    }
}

/// Whether a request may be answered, and why not. `uid`: whose program it
/// comes from.
fn admit(q: &Request, port: u16, uid: Option<u32>) -> Result<(), &'static str> {
    if uid != Some(unsafe { libc::getuid() }) {
        return Err("another user's program");
    }
    // By a name that is this machine's: else a site whose name is made to
    // mean 127.0.0.1 would be let in as the page.
    let host = q.head("host");
    let ours = [format!("localhost:{port}"), format!("127.0.0.1:{port}")];
    if !ours.iter().any(|o| o == host) {
        return Err("by another name");
    }
    // Who asks: the page itself. A socket always says; a plain request
    // only when it is another site's. A link to the page followed from
    // another site is only that: the page opens, apart from where the link
    // was (it can be in no frame, and Cross-Origin-Opener-Policy).
    let followed = q.method == "GET" && q.path.split('?').next() == Some("/") && q.head("sec-fetch-mode") == "navigate" && q.head("sec-fetch-dest") == "document";
    match q.head.get("origin") {
        Some(o) if *o == format!("http://{host}") => Ok(()),
        None if followed => Ok(()),
        None if q.path != "/link" && matches!(q.head("sec-fetch-site"), "" | "same-origin" | "none") => Ok(()),
        _ => Err("from another site"),
    }
}

/// The program that has a port, by name, when it is this user's.
fn holder(port: u16) -> Option<String> {
    let sockets: Vec<String> = ["/proc/net/tcp", "/proc/net/tcp6"].iter().filter_map(|t| std::fs::read_to_string(t).ok()).flat_map(|t| listening(&t, port)).map(|i| format!("socket:[{i}]")).collect();
    let has = |p: &std::path::Path| std::fs::read_dir(p.join("fd")).into_iter().flatten().flatten().any(|f| std::fs::read_link(f.path()).is_ok_and(|l| sockets.iter().any(|s| l.as_os_str() == s.as_str())));
    let found = std::fs::read_dir("/proc").ok()?.flatten().map(|e| e.path()).find(|p| has(p))?;
    Some(std::fs::read_to_string(found.join("comm")).ok()?.trim().to_string())
}

/// The sockets listening at a port, by the kernel's list: their inodes.
fn listening(table: &str, port: u16) -> Vec<String> {
    let at = format!(":{port:04X}");
    table.lines().skip(1).map(|l| l.split_whitespace().collect::<Vec<_>>()).filter(|f| f.len() > 9 && f[1].ends_with(&at) && f[3] == "0A").map(|f| f[9].to_string()).collect()
}

/// Whose the program at the other end is, from the kernel's list.
fn peer_uid(s: &TcpStream) -> Option<u32> {
    let (them, us) = (s.peer_addr().ok()?.port(), s.local_addr().ok()?.port());
    uid_in(&std::fs::read_to_string("/proc/net/tcp").ok()?, them, us)
}

fn uid_in(table: &str, them: u16, us: u16) -> Option<u32> {
    let (from, to) = (format!("0100007F:{them:04X}"), format!("0100007F:{us:04X}"));
    table.lines().skip(1).find_map(|l| {
        let f: Vec<&str> = l.split_whitespace().collect();
        (f.len() > 7 && f[1] == from && f[2] == to).then(|| f[7].parse().ok())?
    })
}

fn serve(s: TcpStream, port: u16) -> io::Result<()> {
    let uid = peer_uid(&s);
    let mut r = BufReader::with_capacity(64 << 10, s.try_clone()?);
    let mut w = s;
    while let Some(q) = Request::read(&mut r)? {
        if let Err(why) = admit(&q, port, uid) {
            crate::debuglog::log(format!("web: refused {} {}: {why}", q.method, q.path));
            return answer(&mut w, "403 Forbidden", "text/plain", "", why.as_bytes());
        }
        let path = q.path.split('?').next().unwrap_or("");
        if path == "/link" {
            let key = q.head("sec-websocket-key");
            if key.is_empty() || !q.head("upgrade").eq_ignore_ascii_case("websocket") {
                return answer(&mut w, "400 Bad Request", "text/plain", "", b"a WebSocket only");
            }
            write!(w, "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n", accept(key))?;
            w.set_read_timeout(None)?;
            return Link::new(w).run(r);
        }
        if q.method != "GET" {
            return answer(&mut w, "405 Method Not Allowed", "text/plain", "", b"");
        }
        let dir = std::env::var_os("JOT_WEB_DIR").map(std::path::PathBuf::from);
        let text = |name: &str, built: &str| dir.as_ref().and_then(|d| std::fs::read(d.join(name)).ok()).unwrap_or_else(|| built.as_bytes().to_vec());
        match path {
            "/" => answer(&mut w, "200 OK", "text/html; charset=utf-8", "", &text("index.html", PAGE))?,
            "/boot.json" => answer(&mut w, "200 OK", "application/json", "", boot().as_bytes())?,
            "/icon.png" => answer(&mut w, "200 OK", "image/png", "", include_bytes!("../assets/jot.png"))?,
            "/jot.wasm" => {
                let read = dir.as_ref().and_then(|d| std::fs::read(d.join("jot.wasm.gz")).ok());
                let wasm = read.as_deref().unwrap_or(WASM);
                if wasm.is_empty() {
                    answer(&mut w, "404 Not Found", "text/plain", "", b"This jot was built without its browser half: its build said why.")?;
                } else {
                    answer(&mut w, "200 OK", "application/wasm", "Content-Encoding: gzip\r\n", wasm)?;
                }
            }
            p => match SCRIPTS.iter().find(|(n, _)| *n == p) {
                Some((n, t)) => answer(&mut w, "200 OK", "text/javascript; charset=utf-8", "", &text(&n[1..], t))?,
                None => answer(&mut w, "404 Not Found", "text/plain", "", b"not here")?,
            },
        }
    }
    Ok(())
}

/// Cross-Origin-Opener and -Embedder: the browser shares memory among
/// threads only for a page apart from every other site's.
fn answer(w: &mut TcpStream, status: &str, kind: &str, more: &str, body: &[u8]) -> io::Result<()> {
    write!(
        w,
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nCross-Origin-Opener-Policy: same-origin\r\nCross-Origin-Embedder-Policy: require-corp\r\nCross-Origin-Resource-Policy: same-origin\r\nX-Frame-Options: DENY\r\nX-Content-Type-Options: nosniff\r\nContent-Security-Policy: default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'\r\n{more}\r\n",
        body.len()
    )?;
    w.write_all(body)
}

/// The environment jot in the browser starts in: what it finds its files
/// by, and what it cannot ask this machine's libc. Not all of it: it may
/// hold what is nobody's business in a page.
fn boot() -> String {
    let mut env: Vec<(String, String)> = std::env::vars().filter(|(k, _)| matches!(k.as_str(), "HOME" | "USER" | "LOGNAME" | "SHELL" | "PATH" | "LANG" | "TMPDIR" | "EDITOR" | "VISUAL") || k.starts_with("XDG_") || k.starts_with("LC_")).collect();
    let host = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
    let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
    env.extend([
        ("JOT_WEB_HOST".to_string(), host.trim().to_string()),
        ("JOT_WEB_EXE".to_string(), exe),
        ("JOT_WEB_UID".to_string(), unsafe { libc::getuid() }.to_string()),
        ("JOT_WEB_CPUS".to_string(), std::thread::available_parallelism().map_or(1, |n| n.get()).to_string()),
    ]);
    let env: Vec<String> = env.iter().map(|(k, v)| quoted(&format!("{k}={v}"))).collect();
    format!("{{\"version\":{},\"env\":[{}]}}", quoted(&crate::version()), env.join(","))
}

fn quoted(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' | '\\' => o.extend(['\\', c]),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

/// The answer to a WebSocket's key (RFC 6455): its SHA-1 with a fixed text.
fn accept(key: &str) -> String {
    let h = sha1(format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes());
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    h.chunks(3)
        .flat_map(|c| {
            let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
            (0..4).map(move |i| if i <= c.len() { ABC[(n >> (18 - 6 * i)) as usize & 63] as char } else { '=' })
        })
        .collect()
}

fn sha1(m: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
    let mut b = m.to_vec();
    b.push(0x80);
    while b.len() % 64 != 56 {
        b.push(0);
    }
    b.extend_from_slice(&(m.len() as u64 * 8).to_be_bytes());
    for block in b.chunks(64) {
        let mut w = [0u32; 80];
        for (i, c) in block.chunks(4).enumerate() {
            w[i] = u32::from_be_bytes(c.try_into().unwrap());
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, w) in w.iter().enumerate() {
            let (f, k) = match i / 20 {
                0 => (b & c | !b & d, 0x5A827999),
                1 => (b ^ c ^ d, 0x6ED9EBA1),
                2 => (b & c | b & d | c & d, 0x8F1BBCDC),
                _ => (b ^ c ^ d, 0xCA62C1D6),
            };
            let t = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(*w);
            (e, d, c, b, a) = (d, c, b.rotate_left(30), a, t);
        }
        for (h, v) in h.iter_mut().zip([a, b, c, d, e]) {
            *h = h.wrapping_add(v);
        }
    }
    let mut out = [0; 20];
    for (o, v) in out.chunks_mut(4).zip(h) {
        o.copy_from_slice(&v.to_be_bytes());
    }
    out
}

#[inline]
fn unmask_ws(b: &mut [u8], mask: [u8; 4]) {
    let m32 = u32::from_ne_bytes(mask);
    let m64 = (m32 as u64) | ((m32 as u64) << 32);
    let mut i = 0usize;
    let n = b.len();
    let ptr = b.as_mut_ptr();
    while i + 8 <= n {
        unsafe {
            let p = ptr.add(i) as *mut u64;
            p.write_unaligned(p.read_unaligned() ^ m64);
        }
        i += 8;
    }
    while i < n {
        b[i] ^= mask[i & 3];
        i += 1;
    }
}

/// A WebSocket's messages. The browser's are masked, each piece by its own.
fn message(r: &mut impl Read, pong: impl Fn(&[u8])) -> io::Result<Option<Vec<u8>>> {
    let mut whole: Option<Vec<u8>> = None;
    loop {
        let mut h = [0u8; 2];
        r.read_exact(&mut h)?;
        let n = match h[1] & 127 {
            126 => {
                let mut b = [0; 2];
                r.read_exact(&mut b)?;
                u16::from_be_bytes(b) as u64
            }
            127 => {
                let mut b = [0; 8];
                r.read_exact(&mut b)?;
                u64::from_be_bytes(b)
            }
            n => n as u64,
        };
        let have = whole.as_ref().map_or(0, Vec::len) as u64;
        if h[1] & 128 == 0 || n + have > LONGEST {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut mask = [0u8; 4];
        r.read_exact(&mut mask)?;
        let mut b = vec![0u8; n as usize];
        r.read_exact(&mut b)?;
        unmask_ws(&mut b, mask);
        match h[0] & 15 {
            8 => return Ok(None),
            9 => pong(&b),
            10 => {}
            _ => {
                let fin = h[0] & 128 != 0;
                match (&mut whole, fin) {
                    (None, true) => return Ok(Some(b)),
                    (None, false) => whole = Some(b),
                    (Some(w), true) => {
                        w.extend_from_slice(&b);
                        return Ok(whole);
                    }
                    (Some(w), false) => w.extend_from_slice(&b),
                }
            }
        }
    }
}

fn frame(w: &Mutex<TcpStream>, op: u8, b: &[u8]) -> io::Result<()> {
    let mut h = [0u8; 10];
    h[0] = 0x80 | op;
    let hlen = match b.len() {
        n if n < 126 => {
            h[1] = n as u8;
            2
        }
        n if n < 65536 => {
            h[1] = 126;
            h[2..4].copy_from_slice(&(n as u16).to_be_bytes());
            4
        }
        n => {
            h[1] = 127;
            h[2..10].copy_from_slice(&(n as u64).to_be_bytes());
            10
        }
    };
    crate::mux::write_all_pair(&mut *w.lock().unwrap(), &h[..hlen], b)
}

/// A process the browser started, waited for on a thread of its own.
struct Job {
    pid: i32,
    stdin: Mutex<Option<ChildStdin>>,
    ended: (Mutex<Option<i32>>, Condvar),
}

/// One window in a browser, and what it has open here.
struct Link {
    w: Arc<Mutex<TcpStream>>,
    files: Mutex<HashMap<u32, Arc<std::fs::File>>>,
    jobs: Mutex<HashMap<u32, Arc<Job>>>,
    socks: Mutex<HashMap<u32, Arc<UnixStream>>>,
    next: std::sync::atomic::AtomicU32,
}

type Answer = io::Result<Out>;

fn bad() -> io::Error {
    io::Error::from_raw_os_error(libc::EINVAL)
}

fn stat(m: &std::fs::Metadata) -> Stat {
    let t = |s: i64, n: i64| (s.max(0) as u64).saturating_mul(1_000_000_000).saturating_add(n.max(0) as u64);
    Stat { kind: kind(m.file_type()), mode: m.mode(), dev: m.dev(), ino: m.ino(), nlink: m.nlink(), size: m.size(), atime: t(m.atime(), m.atime_nsec()), mtime: t(m.mtime(), m.mtime_nsec()), ctime: t(m.ctime(), m.ctime_nsec()) }
}

fn kind(t: std::fs::FileType) -> u8 {
    if t.is_dir() {
        wire::KIND_DIR
    } else if t.is_file() {
        wire::KIND_FILE
    } else if t.is_symlink() {
        wire::KIND_LINK
    } else {
        wire::KIND_OTHER
    }
}

impl Link {
    fn new(w: TcpStream) -> Arc<Link> {
        Arc::new(Link { w: Arc::new(Mutex::new(w)), files: Mutex::default(), jobs: Mutex::default(), socks: Mutex::default(), next: 1.into() })
    }

    fn id(&self) -> u32 {
        self.next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    }

    fn run(self: Arc<Self>, mut r: BufReader<TcpStream>) -> io::Result<()> {
        crate::debuglog::log("web: a window".to_string());
        let pong = self.w.clone();
        while let Ok(Some(m)) = message(&mut r, |b| drop(frame(&pong, 10, b))) {
            let mut i = In(&m);
            let (Some(id), Some(op)) = (i.u32(), i.u8()) else { break };
            match op {
                // In the order they came, with no answer.
                wire::SEND | wire::SHUT | wire::STDIN | wire::STDIN_END | wire::FORGET => drop(self.told(op, i)),
                // The rest may take a while (a network share's file, a wait),
                // and whoever asked is waiting for just this one.
                _ => {
                    let me = self.clone();
                    std::thread::spawn(move || {
                        let a = me.asked(op, In(&m[5..]));
                        let mut o = Out::new(id, if a.is_ok() { wire::OK } else { wire::ERR });
                        match a {
                            Ok(a) => o.0.extend_from_slice(&a.0),
                            Err(e) => drop(o.i32(e.raw_os_error().unwrap_or(libc::EIO)).bytes(e.to_string().as_bytes())),
                        }
                        let _ = frame(&me.w, 2, &o.0);
                    });
                }
            }
        }
        // Gone: its session socket with it, as a window that closed.
        for (_, s) in self.socks.lock().unwrap().drain() {
            let _ = s.shutdown(std::net::Shutdown::Both);
        }
        self.jobs.lock().unwrap().clear();
        crate::debuglog::log("web: a window gone".to_string());
        Ok(())
    }

    fn told(&self, op: u8, mut i: In) -> Option<()> {
        let id = i.u32()?;
        match op {
            wire::SEND => {
                let s = self.socks.lock().unwrap().get(&id)?.clone();
                (&*s).write_all(i.bytes()?).ok()?;
            }
            wire::SHUT => {
                let s = self.socks.lock().unwrap().remove(&id)?;
                let _ = s.shutdown(std::net::Shutdown::Both);
            }
            wire::STDIN => {
                let j = self.jobs.lock().unwrap().get(&id)?.clone();
                let _ = j.stdin.lock().unwrap().as_mut()?.write_all(i.bytes()?);
            }
            wire::STDIN_END => drop(self.jobs.lock().unwrap().get(&id)?.stdin.lock().unwrap().take()),
            _ => drop(self.jobs.lock().unwrap().remove(&id)),
        }
        Some(())
    }

    /// What a pipe or a socket gives, told on stream `id` until it ends.
    fn pass(&self, id: u32, mut from: impl Read + Send + 'static) {
        let w = self.w.clone();
        std::thread::spawn(move || {
            let mut b = vec![0u8; 256 << 10];
            b[..4].copy_from_slice(&id.to_le_bytes());
            b[4] = wire::DATA;
            loop {
                match from.read(&mut b[5..]) {
                    Ok(0) => break,
                    Ok(n) => {
                        if frame(&w, 2, &b[..5 + n]).is_err() {
                            return;
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
            }
            b[4] = wire::END;
            let _ = frame(&w, 2, &b[..5]);
        });
    }

    fn asked(&self, op: u8, mut i: In) -> Answer {
        use std::fs;
        let mut o = Out::default();
        let file = |h: Option<u32>| self.files.lock().unwrap().get(&h.unwrap_or(0)).cloned().ok_or_else(|| io::Error::from_raw_os_error(libc::EBADF));
        match op {
            wire::READ => return Ok(Out(fs::read(path(&mut i)?)?)),
            wire::WRITE => {
                let p = path(&mut i)?;
                fs::write(p, i.bytes().ok_or_else(bad)?)?;
            }
            wire::STAT => {
                let p = path(&mut i)?;
                let m = if i.u8() == Some(0) { fs::symlink_metadata(p)? } else { fs::metadata(p)? };
                o.stat(&stat(&m));
            }
            wire::LIST => {
                let mut n = 0u32;
                o.u32(0);
                for e in fs::read_dir(path(&mut i)?)?.flatten() {
                    o.bytes(e.file_name().as_encoded_bytes()).u8(e.file_type().map_or(wire::KIND_OTHER, kind)).u64(std::os::unix::fs::DirEntryExt::ino(&e));
                    n += 1;
                }
                o.0[0..4].copy_from_slice(&n.to_le_bytes());
            }
            wire::MKDIR => fs::create_dir(path(&mut i)?)?,
            wire::UNLINK => fs::remove_file(path(&mut i)?)?,
            wire::RMDIR => fs::remove_dir(path(&mut i)?)?,
            wire::RENAME => {
                let from = path(&mut i)?;
                fs::rename(from, path(&mut i)?)?;
            }
            wire::READLINK => drop(o.bytes(fs::read_link(path(&mut i)?)?.as_os_str().as_encoded_bytes())),
            wire::SYMLINK => {
                let to = path(&mut i)?;
                std::os::unix::fs::symlink(to, path(&mut i)?)?;
            }
            wire::OPEN => {
                let p = path(&mut i)?;
                let how = i.u32().ok_or_else(bad)?;
                let on = |b| how & b != 0;
                // Never waiting for a pipe's other end.
                let f = fs::OpenOptions::new()
                    .read(on(wire::OPEN_READ) || !on(wire::OPEN_WRITE))
                    .write(on(wire::OPEN_WRITE) && !on(wire::OPEN_APPEND))
                    .append(on(wire::OPEN_APPEND))
                    .create(on(wire::OPEN_CREATE) && !on(wire::OPEN_EXCL))
                    .create_new(on(wire::OPEN_CREATE) && on(wire::OPEN_EXCL))
                    .truncate(on(wire::OPEN_TRUNC))
                    .custom_flags(libc::O_NONBLOCK)
                    .open(p)?;
                let s = stat(&f.metadata()?);
                let h = self.id();
                self.files.lock().unwrap().insert(h, Arc::new(f));
                o.u32(h).stat(&s);
            }
            wire::PREAD => {
                let f = file(i.u32())?;
                let (at, n) = (i.u64().ok_or_else(bad)?, i.u32().ok_or_else(bad)?);
                let mut cap = n.min(8 << 20) as usize;
                if cap > 64 * 1024 {
                    if let Ok(m) = f.metadata() {
                        if m.is_file() {
                            cap = cap.min(m.len().saturating_sub(at) as usize);
                        }
                    }
                }
                let mut b = vec![0u8; cap];
                // /proc's files, pipes: read on from where they are.
                let k = match f.read_at(&mut b, at) {
                    Err(e) if e.raw_os_error() == Some(libc::ESPIPE) => (&*f).read(&mut b)?,
                    k => k?,
                };
                b.truncate(k);
                return Ok(Out(b));
            }
            wire::PWRITE => {
                let f = file(i.u32())?;
                let at = i.u64().ok_or_else(bad)?;
                let b = i.bytes().ok_or_else(bad)?;
                if at == wire::APPEND {
                    (&*f).write_all(b)?;
                } else {
                    f.write_all_at(b, at)?;
                }
                o.u32(b.len() as u32);
            }
            wire::FSTAT => drop(o.stat(&stat(&file(i.u32())?.metadata()?))),
            wire::SETLEN => file(i.u32())?.set_len(i.u64().ok_or_else(bad)?)?,
            wire::CLOSE => drop(self.files.lock().unwrap().remove(&i.u32().unwrap_or(0))),
            wire::SPAWN => return self.spawn(&mut i),
            wire::WAIT | wire::TRY_WAIT => {
                let j = self.jobs.lock().unwrap().get(&i.u32().unwrap_or(0)).cloned().ok_or_else(|| io::Error::from_raw_os_error(libc::ECHILD))?;
                let mut e = j.ended.0.lock().unwrap();
                if op == wire::TRY_WAIT {
                    o.u8(e.is_some() as u8).i32(e.unwrap_or(0));
                } else {
                    while e.is_none() {
                        e = j.ended.1.wait(e).unwrap();
                    }
                    o.i32(e.unwrap_or(0));
                }
            }
            wire::KILL_CHILD => {
                let j = self.jobs.lock().unwrap().get(&i.u32().unwrap_or(0)).cloned();
                // Only while it runs: its number may be another's after.
                if let Some(j) = j {
                    let e = j.ended.0.lock().unwrap();
                    if e.is_none() {
                        unsafe { libc::kill(j.pid, i.i32().unwrap_or(libc::SIGKILL)) };
                    }
                }
            }
            wire::KILL => {
                let (pid, sig) = (i.i32().ok_or_else(bad)?, i.i32().ok_or_else(bad)?);
                // 0 and -1 are this process's own group, and everything.
                if matches!(pid, 0 | -1) {
                    return Err(bad());
                }
                if unsafe { libc::kill(pid, sig) } != 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            wire::CONNECT => {
                let s = UnixStream::connect(path(&mut i)?)?;
                crate::mux::tune_socket(&s);
                let id = i.u32().ok_or_else(bad)?;
                self.socks.lock().unwrap().insert(id, Arc::new(s.try_clone()?));
                self.pass(id, s);
            }
            _ => return Err(bad()),
        }
        Ok(o)
    }

    fn spawn(&self, i: &mut In) -> Answer {
        let mut c = Command::new(path(i)?);
        for _ in 0..i.u32().ok_or_else(bad)? {
            c.arg(path(i)?);
        }
        if i.u8() == Some(1) {
            c.env_clear();
        }
        for _ in 0..i.u32().ok_or_else(bad)? {
            let (k, set, v) = (path(i)?, i.u8(), path(i)?);
            if set == Some(1) { c.env(k, v) } else { c.env_remove(k) };
        }
        let cwd = path(i)?;
        if !cwd.as_os_str().is_empty() {
            c.current_dir(cwd);
        }
        for n in 0..3 {
            let (k, h) = (i.u8().ok_or_else(bad)?, i.u32().ok_or_else(bad)?);
            let io = match k {
                wire::IO_PIPE => Stdio::piped(),
                wire::IO_FILE => Stdio::from(self.files.lock().unwrap().get(&h).ok_or_else(bad)?.try_clone()?),
                // This process's stdin is the server's hold on it; what it
                // says nobody reads.
                _ => Stdio::null(),
            };
            match n {
                0 => c.stdin(io),
                1 => c.stdout(io),
                _ => c.stderr(io),
            };
        }
        if i.u8() == Some(1) {
            c.process_group(0);
        }
        let (out, err) = (i.u32().ok_or_else(bad)?, i.u32().ok_or_else(bad)?);
        let mut child: Child = c.spawn()?;
        let job = Arc::new(Job { pid: child.id() as i32, stdin: Mutex::new(child.stdin.take()), ended: Default::default() });
        let id = self.id();
        self.jobs.lock().unwrap().insert(id, job.clone());
        if let Some(p) = child.stdout.take() {
            self.pass(out, p);
        }
        if let Some(p) = child.stderr.take() {
            self.pass(err, p);
        }
        let mut o = Out::default();
        o.u32(id).u32(job.pid as u32);
        std::thread::spawn(move || {
            let s = child.wait().map_or(0, |s| s.into_raw());
            *job.ended.0.lock().unwrap() = Some(s);
            job.ended.1.notify_all();
        });
        Ok(o)
    }
}

/// A path or an argument: bytes, as Linux has them.
fn path(i: &mut In) -> io::Result<std::path::PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    Ok(std::ffi::OsStr::from_bytes(i.bytes().ok_or_else(bad)?).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asks(path: &str, head: &[(&str, &str)]) -> Request {
        Request { method: "GET".into(), path: path.into(), head: head.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect() }
    }

    #[test]
    fn only_its_own_page_gets_in() {
        let me = Some(unsafe { libc::getuid() });
        let page = ("host", "localhost:5680");
        let own = ("origin", "http://localhost:5680");
        assert!(admit(&asks("/", &[page]), 5680, me).is_ok());
        assert!(admit(&asks("/link", &[page, own]), 5680, me).is_ok());
        // Another site's script, with or without saying so.
        assert!(admit(&asks("/link", &[page, ("origin", "https://evil.example")]), 5680, me).is_err());
        assert!(admit(&asks("/link", &[page]), 5680, me).is_err());
        assert!(admit(&asks("/boot.json", &[page, ("sec-fetch-site", "cross-site")]), 5680, me).is_err());
        // But a link to it, followed there, opens it; not in a frame, and
        // nothing but the page itself.
        let from = |mode, dest| [page, ("sec-fetch-site", "cross-site"), ("sec-fetch-mode", mode), ("sec-fetch-dest", dest)];
        assert!(admit(&asks("/", &from("navigate", "document")), 5680, me).is_ok());
        assert!(admit(&asks("/?lag=80", &from("navigate", "document")), 5680, me).is_ok());
        assert!(admit(&asks("/", &from("navigate", "iframe")), 5680, me).is_err());
        assert!(admit(&asks("/", &from("no-cors", "script")), 5680, me).is_err());
        assert!(admit(&asks("/boot.json", &from("navigate", "document")), 5680, me).is_err());
        assert!(admit(&asks("/link", &from("websocket", "empty")), 5680, me).is_err());
        // Another local server's page, on its own port.
        assert!(admit(&asks("/link", &[page, ("origin", "http://localhost:3000")]), 5680, me).is_err());
        // A name made to mean 127.0.0.1.
        assert!(admit(&asks("/link", &[("host", "evil.example:5680"), ("origin", "http://evil.example:5680")]), 5680, me).is_err());
        // Another user of this machine, or one that cannot be told.
        assert!(admit(&asks("/", &[page]), 5680, Some(me.unwrap() + 1)).is_err());
        assert!(admit(&asks("/", &[page]), 5680, None).is_err());
    }

    #[test]
    fn the_other_end_is_known_by_the_kernels_list() {
        let t = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n   0: 0100007F:1630 0100007F:D431 01 00000000:00000000 00:00000000 00000000  1000        0 1\n   1: 0100007F:D431 0100007F:1630 01 00000000:00000000 00:00000000 00000000  1001        0 2\n";
        assert_eq!(uid_in(t, 0xD431, 0x1630), Some(1001));
        assert_eq!(uid_in(t, 1, 0x1630), None);
    }

    #[test]
    fn the_program_with_a_port_is_found() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let me = std::fs::read_to_string("/proc/self/comm").unwrap();
        assert_eq!(holder(l.local_addr().unwrap().port()).as_deref(), Some(me.trim()));
    }

    #[test]
    fn the_sockets_key_is_answered_as_the_rfc_says() {
        assert_eq!(accept("dGhlIHNhbXBsZSBub25jZQ=="), "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
    }

    #[test]
    fn a_message_in_pieces_is_whole() {
        let m = [1, 4, 7, 8];
        let piece = |op: u8, b: &[u8]| {
            let mut f = vec![op, 128 | b.len() as u8];
            f.extend(m);
            f.extend(b.iter().enumerate().map(|(i, v)| v ^ m[i & 3]));
            f
        };
        let all = [piece(2, b"hel"), piece(0x89, b"?"), piece(0x80, b"lo")].concat();
        let pinged = std::cell::Cell::new(0);
        assert_eq!(message(&mut &all[..], |b| pinged.set(b.len())).unwrap(), Some(b"hello".to_vec()));
        assert_eq!(pinged.get(), 1);
        // Not masked: not a browser.
        assert!(message(&mut &[0x82, 1, 65][..], |_| ()).is_err());
    }
}
