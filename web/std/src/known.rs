//! What runs on the machine (/proc), told at once as last known.
//!
//! jot looks at /proc again and again, for what each terminal runs, from
//! the thread that takes keys and draws. There a look is nothing; here it
//! is a trip to the machine and back, and a hundred of them in a row held
//! a key typed among them for a tenth of a second. So on that thread a
//! question already asked is answered with what was last heard, and asked
//! again meanwhile for the next time. The first time, it waits.

use crate::link;
use jot_web_wire as wire;
use std::cell::Cell;
use std::collections::HashMap;
use std::io;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// An answer kept: what was said, or the number of its error.
struct Known {
    said: Result<Vec<u8>, i32>,
    asked: Instant,
    used: Instant,
    asking: bool,
}

/// How old an answer may be before it is asked for again; how long one
/// nobody wants is kept.
const FRESH: Duration = Duration::from_millis(400);
const KEPT: Duration = Duration::from_secs(10);

/// By the question: its op, and its fields.
static KNOWN: Mutex<Option<HashMap<Vec<u8>, Known>>> = Mutex::new(None);
/// Those being asked again, by the ids of their questions.
static AGAIN: Mutex<Option<HashMap<u32, Vec<u8>>>> = Mutex::new(None);

thread_local! {
    static DRAWS: Cell<bool> = const { Cell::new(false) };
}

/// This thread is the one that takes keys and draws.
pub fn draws_here() {
    DRAWS.set(true);
}

/// Whether a question may be answered with what was heard a moment ago.
pub(crate) fn may_be(question: &[u8]) -> bool {
    let Some((op, fields)) = question.split_first() else { return false };
    DRAWS.get() && matches!(*op, wire::READ | wire::STAT | wire::LIST | wire::READLINK) && fields.get(4..).is_some_and(|path| path.starts_with(b"/proc/"))
}

fn number(e: &io::Error) -> i32 {
    e.raw_os_error().unwrap_or(29)
}

/// What was last heard, if anything was; asked again when that is old.
pub(crate) fn heard(question: &[u8]) -> Option<io::Result<Vec<u8>>> {
    let mut all = KNOWN.lock().unwrap();
    let k = all.as_mut()?.get_mut(question)?;
    let now = Instant::now();
    k.used = now;
    if !k.asking && now - k.asked > FRESH {
        (k.asking, k.asked) = (true, now);
        let id = link::next_id();
        AGAIN.lock().unwrap().get_or_insert_default().insert(id, question.to_vec());
        link::send(id, question);
    }
    Some(k.said.clone().map_err(io::Error::from_raw_os_error))
}

pub(crate) fn keep(question: &[u8], said: &io::Result<Vec<u8>>) {
    let mut all = KNOWN.lock().unwrap();
    let all = all.get_or_insert_default();
    let now = Instant::now();
    if all.len() > 512 {
        all.retain(|_, k| now - k.used < KEPT);
    }
    all.insert(question.to_vec(), Known { said: said.as_ref().map(Vec::clone).map_err(number), asked: now, used: now, asking: false });
}

/// An answer come: whether it was to a question asked again here.
pub(crate) fn told(id: u32, said: impl FnOnce() -> io::Result<Vec<u8>>) -> bool {
    let Some(question) = AGAIN.lock().unwrap().as_mut().and_then(|a| a.remove(&id)) else { return false };
    if let Some(k) = KNOWN.lock().unwrap().as_mut().and_then(|a| a.get_mut(&question)) {
        (k.said, k.asking) = (said().map_err(|e| number(&e)), false);
    }
    true
}
