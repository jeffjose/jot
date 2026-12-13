//! The link to the session's server. The page's io worker has the
//! WebSocket, and puts what comes in a ring in this memory; a thread here
//! reads it and hands each message to whom it is for. Asking waits for the
//! answer, as a system call does.

use crate::known;
use jot_web_wire::{self as wire, In, Out};
use std::collections::HashMap;
use std::io;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

#[link(wasm_import_module = "jot")]
unsafe extern "C" {
    /// A message to the server.
    fn host_send(at: *const u8, len: usize);
    /// The ring, given to the io worker, which then connects.
    fn host_ring(at: *const u32, cap: usize);
    /// Waits while `*at` is `is`.
    fn host_wait(at: *const u32, is: u32);
    fn host_notify(at: *const u32);
    /// Something for the page: JSON.
    fn host_page(at: *const u8, len: usize);
    /// Pixels of a window, for the page to draw.
    fn host_frame(window: u32, at: *const u32, stride: u32, height: u32, x: u32, y: u32, w: u32, h: u32, last: u32);
    /// Seconds east of UTC, where the browser is, at a time.
    fn host_zone(secs: f64) -> i32;
}

const RING: usize = 4 << 20;

/// `head`: how many words' worth of bytes were put in, ever (wrapping);
/// `tail`: taken out. The io worker moves the one, the reader the other.
#[repr(C, align(64))]
struct Ring {
    head: AtomicU32,
    _a: [u32; 15],
    tail: AtomicU32,
    _b: [u32; 15],
    data: [u8; RING],
}

struct Slot {
    done: Mutex<Option<io::Result<Vec<u8>>>>,
    ready: Condvar,
}

#[derive(Default)]
struct Link {
    asked: Mutex<HashMap<u32, Arc<Slot>>>,
    streams: Mutex<HashMap<u32, Sender<Vec<u8>>>>,
}

static LINK: OnceLock<Link> = OnceLock::new();
static NEXT: AtomicU32 = AtomicU32::new(1);
#[allow(clippy::type_complexity)]
static PAGE: Mutex<Option<Box<dyn Fn(&[u8]) + Send>>> = Mutex::new(None);
/// What the page said before anyone listened.
static EARLY: Mutex<Vec<Vec<u8>>> = Mutex::new(Vec::new());

fn link() -> &'static Link {
    LINK.get_or_init(|| {
        let ring: &'static Ring = Box::leak(unsafe { Box::<Ring>::new_zeroed().assume_init() });
        unsafe { host_ring(ring as *const Ring as *const u32, RING) };
        std::thread::Builder::new().name("link".into()).spawn(move || listen(ring)).expect("link thread");
        Link::default()
    })
}

fn listen(ring: &'static Ring) {
    let mut tail = 0u32;
    let read = |tail: &mut u32, into: &mut [u8]| {
        let mut got = 0;
        while got < into.len() {
            let head = ring.head.load(Ordering::SeqCst);
            let there = head.wrapping_sub(*tail) as usize;
            if there == 0 {
                unsafe { host_wait(ring.head.as_ptr(), head) };
                continue;
            }
            let at = *tail as usize % RING;
            let n = there.min(into.len() - got).min(RING - at);
            unsafe { std::ptr::copy_nonoverlapping(ring.data.as_ptr().add(at), into.as_mut_ptr().add(got), n) };
            got += n;
            *tail = tail.wrapping_add(n as u32);
            ring.tail.store(*tail, Ordering::SeqCst);
            unsafe { host_notify(ring.tail.as_ptr()) };
        }
    };
    loop {
        let mut len = [0u8; 4];
        read(&mut tail, &mut len);
        let mut m = vec![0u8; u32::from_le_bytes(len) as usize];
        read(&mut tail, &mut m);
        heard(m);
    }
}

fn heard(m: Vec<u8>) {
    let l = link();
    let mut i = In(&m);
    let (Some(id), Some(kind)) = (i.u32(), i.u8()) else { return };
    match kind {
        wire::OK | wire::ERR => {
            let mut r = move || if kind == wire::OK { Ok(i.0.to_vec()) } else { Err(error(i.i32().unwrap_or(5))) };
            let Some(slot) = l.asked.lock().unwrap().remove(&id) else {
                known::told(id, r);
                return;
            };
            *slot.done.lock().unwrap() = Some(r());
            slot.ready.notify_one();
        }
        wire::DATA => {
            if let Some(s) = l.streams.lock().unwrap().get(&id) {
                let _ = s.send(i.0.to_vec());
            }
        }
        wire::END => {
            l.streams.lock().unwrap().remove(&id);
        }
        wire::PAGE if i.0.first() == Some(&ANSWER) => {
            *ANSWERED.0.lock().unwrap() = Some(i.0[1..].to_vec());
            ANSWERED.1.notify_all();
        }
        wire::PAGE => match &*PAGE.lock().unwrap() {
            Some(f) => f(i.0),
            None => EARLY.lock().unwrap().push(i.0.to_vec()),
        },
        _ => {}
    }
}

/// An error as the server's machine had it: by its Linux number, as the
/// wasi one std knows here.
fn error(errno: i32) -> io::Error {
    io::Error::from_raw_os_error(crate::wasi::errno(errno) as i32)
}

pub fn next_id() -> u32 {
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Said, with no answer.
pub fn tell(op: u8, fields: impl FnOnce(&mut Out)) {
    link();
    let mut o = Out::new(0, op);
    fields(&mut o);
    unsafe { host_send(o.0.as_ptr(), o.0.len()) };
}

/// A question (its op, and its fields), sent as `id`.
pub(crate) fn send(id: u32, question: &[u8]) {
    let m = [&id.to_le_bytes(), question].concat();
    unsafe { host_send(m.as_ptr(), m.len()) };
}

/// Asked, and the answer waited for; or, of what was asked a moment ago by
/// the thread that draws, given as last heard (known.rs).
pub fn ask(op: u8, fields: impl FnOnce(&mut Out)) -> io::Result<Vec<u8>> {
    link();
    let mut o = Out(vec![op]);
    fields(&mut o);
    if !known::may_be(&o.0) {
        let said = wait_for(&o.0);
        known::changed(&o.0);
        return said;
    }
    known::heard(&o.0).unwrap_or_else(|| {
        known::with_it(&o.0);
        let said = wait_for(&o.0);
        known::keep(&o.0, &said);
        said
    })
}

fn wait_for(question: &[u8]) -> io::Result<Vec<u8>> {
    let id = next_id();
    let slot = Arc::new(Slot { done: Mutex::new(None), ready: Condvar::new() });
    link().asked.lock().unwrap().insert(id, slot.clone());
    send(id, question);
    let mut done = slot.done.lock().unwrap();
    loop {
        if let Some(r) = done.take() {
            return r;
        }
        done = slot.ready.wait(done).unwrap();
    }
}

/// A stream's id, and what comes on it; it ends when the sender goes.
pub fn stream() -> (u32, Receiver<Vec<u8>>) {
    let (tx, rx) = channel();
    let id = next_id();
    link().streams.lock().unwrap().insert(id, tx);
    (id, rx)
}

pub fn end_stream(id: u32) {
    link().streams.lock().unwrap().remove(&id);
}

/// `f` is given each thing the page says, on the link's thread.
pub fn on_page(f: impl Fn(&[u8]) + Send + 'static) {
    link();
    let mut p = PAGE.lock().unwrap();
    for m in EARLY.lock().unwrap().drain(..) {
        f(&m);
    }
    *p = Some(Box::new(f));
}

/// Something for the page to do, as JSON.
pub fn page(json: &str) {
    unsafe { host_page(json.as_ptr(), json.len()) };
}

/// A part of a window for the page to draw, from pixels it copies after
/// this returns: they must stay. `last`: the frame is whole with this one.
#[allow(clippy::too_many_arguments)]
pub fn frame(window: u32, pixels: &'static [u32], stride: u32, x: u32, y: u32, w: u32, h: u32, last: bool) {
    unsafe { host_frame(window, pixels.as_ptr(), stride, pixels.len() as u32 / stride.max(1), x, y, w, h, last as u32) };
}

pub fn zone(secs: i64) -> i32 {
    unsafe { host_zone(secs as f64) }
}

/// A text, quoted for JSON.
pub fn quoted(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

/// How the page's answer to [`ask_page`] starts.
const ANSWER: u8 = 7;
static ANSWERED: (Mutex<Option<Vec<u8>>>, Condvar) = (Mutex::new(None), Condvar::new());

/// Something asked of the page (the clipboard), its answer waited for, for
/// so long: the browser may be asking the person.
pub fn ask_page(json: &str, wait: std::time::Duration) -> Option<Vec<u8>> {
    link();
    let mut a = ANSWERED.0.lock().unwrap();
    *a = None;
    page(json);
    ANSWERED.1.wait_timeout_while(a, wait, |a| a.is_none()).ok()?.0.take()
}
