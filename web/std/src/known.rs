//! What runs on the machine (/proc), and jot's own files there, told at
//! once as last known.
//!
//! jot looks at these again and again, from the thread that takes keys and
//! draws: what each terminal runs, whether a name was given in another
//! window. There a look is nothing; here it is a trip to the machine and
//! back, and a hundred of them in a row, or one from far away, held a key
//! typed meanwhile for a tenth of a second and more. So on that thread a
//! question already asked is answered with what was last heard, and asked
//! again meanwhile for the next time. The first time, it waits; and when
//! jot has changed a file itself, or not looked for a while.

use crate::link;
use jot_web_wire::{self as wire, In, Out};
use std::cell::Cell;
use std::collections::HashMap;
use std::io;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// An answer kept: what was said, or the number of its error.
struct Known {
    /// None: not come yet.
    said: Option<Result<Vec<u8>, i32>>,
    asked: Instant,
    used: Instant,
    asking: bool,
}

/// How old an answer may be before it is asked for again; how long one
/// nobody wanted is good for.
const FRESH: Duration = Duration::from_millis(400);
const KEPT: Duration = Duration::from_secs(15);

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
    DRAWS.get() && matches!(*op, wire::READ | wire::STAT | wire::LIST | wire::READLINK) && fields.get(4..).is_some_and(|path| path.starts_with(b"/proc/") || own().iter().any(|o| path.starts_with(o)))
}

/// jot's own folders and program there.
fn own() -> &'static [Vec<u8>] {
    static OWN: OnceLock<Vec<Vec<u8>>> = OnceLock::new();
    OWN.get_or_init(|| {
        let var = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        let base = |k: &str, or: &str| var(k).or_else(|| Some(format!("{}/{or}", var("HOME")?)));
        let dirs = [base("XDG_STATE_HOME", ".local/state"), base("XDG_CONFIG_HOME", ".config")];
        dirs.into_iter().flatten().map(|d| format!("{d}/jot")).chain(var("JOT_WEB_EXE")).map(String::into_bytes).collect()
    })
}

/// A question that changed a file: what was known of it is not, nor the
/// list of the folder it is in.
pub(crate) fn changed(question: &[u8]) {
    let Some((op, fields)) = question.split_first() else { return };
    if !matches!(*op, wire::WRITE | wire::MKDIR | wire::UNLINK | wire::RMDIR | wire::RENAME | wire::SYMLINK | wire::OPEN | wire::SETLEN) {
        return;
    }
    let mut i = In(fields);
    // A rename has two, a link what it is to and itself.
    let paths: Vec<&[u8]> = [i.bytes(), matches!(*op, wire::RENAME | wire::SYMLINK).then(|| i.bytes()).flatten()].into_iter().flatten().collect();
    let folder = |p: &[u8]| p.iter().rposition(|b| *b == b'/').map_or(0, |n| n);
    if let Some(all) = KNOWN.lock().unwrap().as_mut() {
        all.retain(|q, _| {
            let of = In(&q[1..]).bytes().unwrap_or(b"");
            !paths.iter().any(|p| of == *p || (q[0] == wire::LIST && of == &p[..folder(p)]))
        });
    }
}

fn number(e: &io::Error) -> i32 {
    e.raw_os_error().unwrap_or(29)
}

/// What was last heard, if anything was; asked again when that is old.
pub(crate) fn heard(question: &[u8]) -> Option<io::Result<Vec<u8>>> {
    let mut all = KNOWN.lock().unwrap();
    let k = all.as_mut()?.get_mut(question)?;
    let now = Instant::now();
    if now - k.used > KEPT {
        return None;
    }
    k.used = now;
    if !k.asking && now - k.asked > FRESH {
        (k.asking, k.asked) = (true, now);
        let id = link::next_id();
        AGAIN.lock().unwrap().get_or_insert_default().insert(id, question.to_vec());
        link::send(id, question);
    }
    Some(k.said.clone()?.map_err(io::Error::from_raw_os_error))
}

/// A process looked at for the first time: what else is always looked at of
/// one, asked at once, so that it is all one trip and not one after another.
pub(crate) fn with_it(question: &[u8]) {
    let path = In(question.get(1..).unwrap_or_default()).bytes().and_then(|p| std::str::from_utf8(p).ok()).unwrap_or_default();
    let Some(pid) = path.strip_prefix("/proc/").and_then(|p| p.split('/').next()).filter(|p| p.bytes().all(|b| b.is_ascii_digit()) && !p.is_empty()) else { return };
    let tasks = format!("/proc/{pid}/task");
    let reads = ["stat", "status", "cmdline", "comm"].map(|f| (wire::READ, format!("/proc/{pid}/{f}")));
    for (op, path) in [(wire::STAT, tasks.clone()), (wire::LIST, tasks.clone()), (wire::READ, format!("{tasks}/{pid}/children"))].into_iter().chain(reads) {
        let mut q = Out(vec![op]);
        q.bytes(path.as_bytes());
        if op == wire::STAT {
            q.u8(1);
        }
        if q.0 == question {
            continue;
        }
        let now = Instant::now();
        let id = link::next_id();
        {
            let mut all = KNOWN.lock().unwrap();
            let all = all.get_or_insert_default();
            if all.get(&q.0).is_some_and(|k| now - k.used < KEPT) {
                continue;
            }
            all.insert(q.0.clone(), Known { said: None, asked: now, used: now, asking: true });
        }
        AGAIN.lock().unwrap().get_or_insert_default().insert(id, q.0.clone());
        link::send(id, &q.0);
    }
}

pub(crate) fn keep(question: &[u8], said: &io::Result<Vec<u8>>) {
    let mut all = KNOWN.lock().unwrap();
    let all = all.get_or_insert_default();
    let now = Instant::now();
    if all.len() > 512 {
        all.retain(|_, k| now - k.used < KEPT);
    }
    all.insert(question.to_vec(), Known { said: Some(said.as_ref().map(Vec::clone).map_err(number)), asked: now, used: now, asking: false });
}

/// An answer come: whether it was to a question asked again here.
pub(crate) fn told(id: u32, said: impl FnOnce() -> io::Result<Vec<u8>>) -> bool {
    let Some(question) = AGAIN.lock().unwrap().as_mut().and_then(|a| a.remove(&id)) else { return false };
    if let Some(k) = KNOWN.lock().unwrap().as_mut().and_then(|a| a.get_mut(&question)) {
        (k.said, k.asking) = (Some(said().map_err(|e| number(&e))), false);
    }
    true
}
