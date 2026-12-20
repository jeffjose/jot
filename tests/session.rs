//! A session (`jot serve`) and windows sharing its workspaces, the windows
//! played here: each a connection speaking the session's protocol, as a
//! window does, saying its workspaces and hearing what the session says
//! back. Each test has a session of its own, in a folder of its own.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

const PROTO: u32 = 7;
const CAN_SHARE: u32 = 1;

// What a window says (ToServer) and hears (ToClient), by their tags.
const HELLO: u8 = 0;
const SPAWN: u8 = 1;
const LAYOUT: u8 = 5;
const WELCOME: u8 = 0;
const SPAWNED: u8 = 2;
const WORKSPACES: u8 = 15;

/// A session of its own: `jot serve`, its socket and state in a folder
/// that goes with it.
struct Session {
    dir: PathBuf,
    serve: Child,
}

impl Session {
    fn start() -> Session {
        Self::start_with(|_| {})
    }

    /// One started with `before` done to its folder first (a session file
    /// left from before, say).
    fn start_with(before: impl FnOnce(&Path)) -> Session {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        // Short: a socket's path has room for little more than 100 bytes.
        let dir = std::env::temp_dir().join(format!("jot-t{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("state")).unwrap();
        before(&dir);
        // What it says, kept as serve.log keeps a machine's session's.
        let log = std::fs::File::create(dir.join("serve.log")).unwrap();
        let serve = Command::new(env!("CARGO_BIN_EXE_jot")).arg("serve").arg(dir.join("jot-sock")).envs(env(&dir)).stderr(log).spawn().expect("jot serve");
        let s = Session { dir, serve };
        let deadline = Instant::now() + Duration::from_secs(5);
        while UnixStream::connect(s.socket()).is_err() {
            assert!(Instant::now() < deadline, "the session did not start");
            std::thread::sleep(Duration::from_millis(20));
        }
        s
    }

    fn socket(&self) -> PathBuf {
        self.dir.join("jot-sock")
    }

    /// A window, `name` for as long as it is open, sharing workspaces or
    /// not (an older jot's).
    fn window(&self, name: u64, sharing: bool) -> Window {
        Window::hello(&self.socket(), name, false, if sharing { CAN_SHARE } else { 0 })
    }

    /// The `jot` command (status, restart) run at this session.
    fn jot(&self, args: &[&str]) -> String {
        let out = Command::new(env!("CARGO_BIN_EXE_jot")).args(args).envs(env(&self.dir)).output().unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.serve.kill();
        let _ = self.serve.wait();
        // `jot restart` swaps the server in the same process; one that ended
        // up elsewhere ends with its last pane, which ends with its shell.
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// What a session and the jot commands run at it are given: the session's
/// socket in `dir` (XDG_RUNTIME_DIR/jot-UID/session.sock, for the commands),
/// its state in `dir`, a plain shell for its panes.
fn env(dir: &Path) -> Vec<(&'static str, PathBuf)> {
    let uid = unsafe { libc_getuid() };
    let run = dir.join("run");
    let _ = std::fs::create_dir_all(run.join(format!("jot-{uid}")));
    // The commands find the session by XDG_RUNTIME_DIR: the socket put
    // where they look.
    let link = run.join(format!("jot-{uid}")).join("session.sock");
    if !link.exists() {
        let _ = std::os::unix::fs::symlink(dir.join("jot-sock"), &link);
    }
    // Nor the config, nor the home, of who runs the tests: its workspaces
    // always open would be opened, their agents started (2026-12-20).
    let _ = std::fs::create_dir_all(dir.join("config/jot"));
    let config = dir.join("config/jot/config.toml");
    if !config.exists() {
        let _ = std::fs::write(config, "web = false\n");
    }
    vec![("XDG_RUNTIME_DIR", run), ("XDG_STATE_HOME", dir.join("state")), ("XDG_CONFIG_HOME", dir.join("config")), ("HOME", dir.to_path_buf()), ("SHELL", PathBuf::from("/bin/sh"))]
}

extern "C" {
    #[link_name = "getuid"]
    fn libc_getuid() -> u32;
}

/// A window, played: a connection that has said hello.
struct Window {
    s: UnixStream,
    /// What it said hello with, to say it again on reaching the session again.
    name: u64,
    /// What the session said when it came: the layout it gave, and the
    /// terminals it gave with it.
    layout: String,
    given: Vec<u64>,
}

impl Window {
    fn hello(socket: &Path, name: u64, again: bool, caps: u32) -> Window {
        let mut s = UnixStream::connect(socket).unwrap();
        let mut o = vec![HELLO];
        o.extend(PROTO.to_le_bytes());
        o.extend(name.to_le_bytes());
        o.push(again as u8);
        o.extend(0u32.to_le_bytes());
        put_str(&mut o, "jot test · test");
        o.extend(caps.to_le_bytes());
        send(&mut s, &o);
        let mut w = Window { s, name, layout: String::new(), given: Vec::new() };
        let f = w.expect(WELCOME, Duration::from_secs(5)).expect("welcome");
        let mut i = In(&f[1..]);
        w.layout = i.str();
        w.given = held(&mut i);
        w
    }

    /// A terminal started in the session: its name there.
    fn spawn(&mut self) -> u64 {
        let mut o = vec![SPAWN];
        put_str(&mut o, "");
        put_str(&mut o, "/tmp");
        o.extend(80u16.to_le_bytes());
        o.extend(24u16.to_le_bytes());
        o.extend(0u32.to_le_bytes());
        o.extend(0u32.to_le_bytes());
        send(&mut self.s, &o);
        let f = self.expect(SPAWNED, Duration::from_secs(5)).expect("spawned");
        In(&f[1..]).u64()
    }

    /// Its workspaces, said: `workspaces` as a session file has them.
    fn says(&mut self, workspaces: &str) {
        let mut o = vec![LAYOUT];
        put_str(&mut o, &format!("current = 0\n{workspaces}"));
        send(&mut self.s, &o);
    }

    /// The shared workspaces the session tells it next (each as written),
    /// and the terminals given with them; None if it says none in `wait`.
    fn hears_workspaces(&mut self, wait: Duration) -> Option<(Vec<String>, Vec<u64>)> {
        let f = self.expect(WORKSPACES, wait)?;
        let mut i = In(&f[1..]);
        let n = i.u32();
        let specs = (0..n).map(|_| i.str()).collect();
        Some((specs, held(&mut i)))
    }

    /// The last list it is told in `wait`: what it shows once the session
    /// is done telling.
    fn settles(&mut self, wait: Duration) -> Option<Vec<String>> {
        let mut last = None;
        while let Some((specs, _)) = self.hears_workspaces(wait) {
            last = Some(specs);
        }
        last
    }

    /// Frames read until one with `tag`, others passed by; None in `wait`.
    fn expect(&mut self, tag: u8, wait: Duration) -> Option<Vec<u8>> {
        let deadline = Instant::now() + wait;
        loop {
            let left = deadline.checked_duration_since(Instant::now())?;
            self.s.set_read_timeout(Some(left.max(Duration::from_millis(1)))).unwrap();
            let mut len = [0u8; 4];
            if self.s.read_exact(&mut len).is_err() {
                return None;
            }
            let mut f = vec![0u8; u32::from_le_bytes(len) as usize];
            self.s.set_read_timeout(None).unwrap();
            self.s.read_exact(&mut f).unwrap();
            if f.first() == Some(&tag) {
                return Some(f);
            }
        }
    }
}

fn send(s: &mut UnixStream, body: &[u8]) {
    let mut f = (body.len() as u32).to_le_bytes().to_vec();
    f.extend_from_slice(body);
    s.write_all(&f).unwrap();
}

fn put_str(o: &mut Vec<u8>, v: &str) {
    o.extend((v.len() as u32).to_le_bytes());
    o.extend(v.as_bytes());
}

struct In<'a>(&'a [u8]);

impl In<'_> {
    fn take(&mut self, n: usize) -> &[u8] {
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        a
    }
    fn u8(&mut self) -> u8 {
        self.take(1)[0]
    }
    fn u32(&mut self) -> u32 {
        u32::from_le_bytes(self.take(4).try_into().unwrap())
    }
    fn u64(&mut self) -> u64 {
        u64::from_le_bytes(self.take(8).try_into().unwrap())
    }
    fn bytes(&mut self) -> Vec<u8> {
        let n = self.u32() as usize;
        self.take(n).to_vec()
    }
    fn str(&mut self) -> String {
        String::from_utf8_lossy(&self.bytes()).into_owned()
    }
}

/// Terminals given (Held), by their names; what else comes with each, read
/// past.
fn held(i: &mut In) -> Vec<u64> {
    let n = i.u32();
    (0..n)
        .map(|_| {
            let pane = i.u64();
            i.u32();
            i.str();
            i.bytes();
            if i.u8() != 0 {
                i.str();
                i.u64();
                i.u8();
                i.u8();
            }
            let items = i.u32();
            for _ in 0..items {
                i.str();
            }
            i.u8();
            let after = i.u32();
            for _ in 0..after {
                i.u64();
                i.str();
            }
            i.u8();
            pane
        })
        .collect()
}

/// A workspace as a session file has it, its layout given as TOML.
fn ws(name: &str, id: u64, rev: u64, layout: &str) -> String {
    format!("[[workspace]]\nname = \"{name}\"\nid = {id}\nrev = {rev}\n[workspace.layout]\n{layout}\n")
}

fn one(pane: u64) -> String {
    format!("cmd = \"\"\nid = {pane}")
}

fn side_by_side(panes: &[(Option<&str>, u64)]) -> String {
    let each: Vec<String> = panes.iter().map(|(host, id)| match host {
        Some(h) => format!("{{ cmd = \"\", id = {id}, host = \"{h}\" }}"),
        None => format!("{{ cmd = \"\", id = {id} }}"),
    }).collect();
    format!("v = [{}]", each.join(", "))
}

fn named(specs: &[String], name: &str) -> Option<String> {
    specs.iter().find(|s| s.contains(&format!("name = \"{name}\""))).cloned()
}

const A_WHILE: Duration = Duration::from_millis(600);

#[test]
fn a_new_window_has_every_shared_workspace_and_its_terminals() {
    let s = Session::start();
    let mut a = s.window(1, true);
    let t = a.spawn();
    a.says(&ws("w1", 10, 0, &one(t)));
    assert!(a.settles(A_WHILE).is_some_and(|l| named(&l, "w1").is_some()));
    let b = s.window(2, true);
    assert!(b.layout.contains("name = \"w1\""), "its layout: {}", b.layout);
    assert!(b.given.contains(&t), "the terminal in it, given: {:?}", b.given);
}

#[test]
fn a_workspace_made_in_one_window_comes_to_the_other() {
    let s = Session::start();
    let mut a = s.window(1, true);
    let t1 = a.spawn();
    a.says(&ws("w1", 10, 0, &one(t1)));
    let mut b = s.window(2, true);
    b.settles(A_WHILE);
    let t2 = a.spawn();
    a.says(&(ws("w1", 10, 1, &one(t1)) + &ws("w2", 20, 0, &one(t2))));
    let (specs, given) = b.hears_workspaces(Duration::from_secs(2)).expect("told");
    assert!(named(&specs, "w2").is_some(), "{specs:?}");
    assert!(given.contains(&t2), "with its terminal: {given:?}");
}

#[test]
fn a_split_in_one_window_comes_to_the_other() {
    let s = Session::start();
    let mut a = s.window(1, true);
    let t1 = a.spawn();
    a.says(&ws("w1", 10, 0, &one(t1)));
    let mut b = s.window(2, true);
    b.settles(A_WHILE);
    let t2 = a.spawn();
    a.says(&ws("w1", 10, 1, &side_by_side(&[(None, t1), (None, t2)])));
    let specs = b.settles(A_WHILE).expect("told");
    let w1 = named(&specs, "w1").unwrap();
    assert!(w1.contains(&format!("id = {t2}")), "{w1}");
}

/// The bug: a remote terminal brought into a split made the workspace mix
/// machines, and the session took it for closed: every window lost it.
#[test]
fn a_workspace_mixing_machines_stays_and_comes_to_the_other_window() {
    let s = Session::start();
    let mut a = s.window(1, true);
    let t1 = a.spawn();
    let t2 = a.spawn();
    a.says(&ws("w1", 10, 0, &side_by_side(&[(None, t1), (None, t2)])));
    let mut b = s.window(2, true);
    b.settles(A_WHILE);
    a.says(&ws("w1", 10, 1, &side_by_side(&[(None, t1), (Some("skyfall"), 7)])));
    let specs = b.settles(A_WHILE).expect("told");
    let w1 = named(&specs, "w1").expect("not closed");
    assert!(w1.contains("host = \"skyfall\""), "{w1}");
    assert!(a.settles(A_WHILE).is_some_and(|l| named(&l, "w1").is_some()), "nor for the window that made it");
}

#[test]
fn closed_in_one_window_is_gone_from_the_other() {
    let s = Session::start();
    let mut a = s.window(1, true);
    let t1 = a.spawn();
    let t2 = a.spawn();
    a.says(&(ws("w1", 10, 0, &one(t1)) + &ws("w2", 20, 0, &one(t2))));
    let mut b = s.window(2, true);
    b.settles(A_WHILE);
    a.says(&ws("w1", 10, 1, &one(t1)));
    let specs = b.settles(A_WHILE).expect("told");
    assert!(named(&specs, "w2").is_none(), "{specs:?}");
    assert!(named(&specs, "w1").is_some());
}

/// The bug: workspaces moved in a window (a tab dragged, Move left) were
/// moved there only: the session kept its order, and a restart, or another
/// window, had them as before.
#[test]
fn workspaces_moved_in_one_window_are_moved_for_all() {
    let s = Session::start();
    let mut a = s.window(1, true);
    let (t1, t2, t3) = (a.spawn(), a.spawn(), a.spawn());
    a.says(&(ws("w1", 10, 0, &one(t1)) + &ws("w2", 20, 0, &one(t2)) + &ws("w3", 30, 0, &one(t3))));
    a.settles(A_WHILE);
    let mut b = s.window(2, true);
    b.settles(A_WHILE);
    a.says(&(ws("w2", 20, 1, &one(t2)) + &ws("w3", 30, 1, &one(t3)) + &ws("w1", 10, 1, &one(t1))));
    let order = |specs: &[String]| -> Vec<String> { specs.iter().filter_map(|s| s.lines().find(|l| l.starts_with("name = ")).map(|l| l.to_string())).collect() };
    let specs = b.settles(A_WHILE).expect("told");
    assert_eq!(order(&specs), ["name = \"w2\"", "name = \"w3\"", "name = \"w1\""], "{specs:?}");
    let c = s.window(3, true);
    let names: Vec<usize> = ["\"w2\"", "\"w3\"", "\"w1\""].iter().map(|n| c.layout.find(&format!("name = {n}")).expect(n)).collect();
    assert!(names[0] < names[1] && names[1] < names[2], "a new window's: {}", c.layout);
}

#[test]
fn a_window_from_before_sharing_is_not_told() {
    let s = Session::start();
    let mut old = s.window(1, false);
    let mut a = s.window(2, true);
    let t = a.spawn();
    a.says(&ws("w1", 10, 0, &one(t)));
    assert!(a.settles(A_WHILE).is_some());
    assert!(old.hears_workspaces(A_WHILE).is_none(), "it would not know the message");
}

#[test]
fn shared_workspaces_go_over_jot_restart() {
    let s = Session::start();
    let mut a = s.window(1, true);
    let t = a.spawn();
    a.says(&ws("w1", 10, 0, &one(t)));
    a.settles(A_WHILE);
    let out = s.jot(&["restart"]);
    assert!(out.contains("terminals"), "{out}");
    // Reached again, as a window does after a restart.
    let mut again = Window::hello(&s.socket(), a.name, true, CAN_SHARE);
    let specs = again.settles(A_WHILE).expect("told again");
    assert!(named(&specs, "w1").is_some(), "{specs:?}");
}

/// The shell itself goes over jot restart, not a new one in its place; a
/// window that ends a terminal afterwards is said in serve.log, always, with
/// whether it showed it, so that a terminal ended wrongly is found out.
#[test]
fn a_terminal_s_shell_goes_over_jot_restart_and_its_end_is_said() {
    let s = Session::start();
    let mut a = s.window(1, false);
    let t = a.spawn();
    let pid_of = |s: &Session| s.jot(&["status", "-v"]).lines().find(|l| l.trim_start().starts_with(&format!("{t} "))).and_then(|l| l.split("pid ").nth(1)).and_then(|r| r.split_whitespace().next()).map(str::to_string);
    let before = pid_of(&s).expect("its shell");
    let out = s.jot(&["restart"]);
    assert!(out.contains("terminals"), "{out}");
    let mut again = Window::hello(&s.socket(), a.name, true, 0);
    assert!(again.given.contains(&t), "given back: {:?}", again.given);
    assert_eq!(pid_of(&s).as_deref(), Some(before.as_str()), "the same shell");
    // Ended by another window, one that does not show it.
    let mut other = s.window(2, false);
    other.close(t);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let log = std::fs::read_to_string(s.dir.join("serve.log")).unwrap_or_default();
        if log.contains(&format!("pane {t} (")) {
            assert!(log.contains("ended by window 2"), "{log}");
            assert!(log.contains("which did not show it"), "{log}");
            break;
        }
        assert!(Instant::now() < deadline, "not said: {log}");
        std::thread::sleep(Duration::from_millis(20));
    }
    drop(again);
}

#[test]
fn status_shows_the_session_s_shared_workspaces() {
    let s = Session::start();
    let mut a = s.window(1, true);
    let t = a.spawn();
    a.says(&ws("w1", 10, 0, &side_by_side(&[(None, t), (Some("skyfall"), 7)])));
    a.settles(A_WHILE);
    let out = s.jot(&["status", "-v"]);
    assert!(out.contains("-- shared workspaces"), "{out}");
    assert!(out.contains("w1"), "{out}");
    assert!(out.contains("pskyfall:7"), "its layout, the remote terminal in it: {out}");
}

// Terminals' numbers, the same in every window: the session numbers its
// terminals and tells every window that takes them (CAN_NUMBER).

const CAN_NUMBER: u32 = 2;
const CLOSE: u8 = 4;
const RENUMBER: u8 = 15;
const NUMBERS: u8 = 16;

impl Window {
    /// The numbers the session tells it next, each terminal's; the last it
    /// tells in `wait`.
    fn numbers(&mut self, wait: Duration) -> Option<Vec<(u64, u32)>> {
        let mut last = None;
        while let Some(f) = self.expect(NUMBERS, wait) {
            let mut i = In(&f[1..]);
            let n = i.u32();
            last = Some((0..n).map(|_| (i.u64(), i.u32())).collect());
        }
        last
    }

    fn close(&mut self, pane: u64) {
        let mut o = vec![CLOSE];
        o.extend(pane.to_le_bytes());
        send(&mut self.s, &o);
    }

    fn renumber(&mut self, numbers: &[(u64, u32)]) {
        let mut o = vec![RENUMBER];
        o.extend((numbers.len() as u32).to_le_bytes());
        for (p, n) in numbers {
            o.extend(p.to_le_bytes());
            o.extend(n.to_le_bytes());
        }
        send(&mut self.s, &o);
    }
}

fn number_of(numbers: &[(u64, u32)], pane: u64) -> Option<u32> {
    numbers.iter().find(|(p, _)| *p == pane).map(|(_, n)| *n)
}

#[test]
fn terminals_are_numbered_one_two_three_and_every_window_hears_the_same() {
    let s = Session::start();
    let mut a = Window::hello(&s.socket(), 1, false, CAN_SHARE | CAN_NUMBER);
    let t1 = a.spawn();
    let t2 = a.spawn();
    let t3 = a.spawn();
    let mine = a.numbers(A_WHILE).expect("told");
    assert_eq!([t1, t2, t3].map(|t| number_of(&mine, t)), [Some(1), Some(2), Some(3)]);
    // Another window, and the quake window (which does not share
    // workspaces, but takes numbers): the same.
    let mut b = Window::hello(&s.socket(), 2, false, CAN_SHARE | CAN_NUMBER);
    let mut quake = Window::hello(&s.socket(), 3, false, CAN_NUMBER);
    assert_eq!(b.numbers(A_WHILE).as_ref(), Some(&mine));
    assert_eq!(quake.numbers(A_WHILE).as_ref(), Some(&mine));
}

#[test]
fn a_terminal_gone_frees_its_number_for_the_next() {
    let s = Session::start();
    let mut a = Window::hello(&s.socket(), 1, false, CAN_SHARE | CAN_NUMBER);
    let _t1 = a.spawn();
    let t2 = a.spawn();
    let _t3 = a.spawn();
    a.close(t2);
    let left = a.numbers(A_WHILE).expect("told");
    assert_eq!(number_of(&left, t2), None);
    let t4 = a.spawn();
    let now = a.numbers(A_WHILE).expect("told");
    assert_eq!(number_of(&now, t4), Some(2), "the lowest free: {now:?}");
}

#[test]
fn a_window_s_renumbering_reaches_every_window() {
    let s = Session::start();
    let mut a = Window::hello(&s.socket(), 1, false, CAN_SHARE | CAN_NUMBER);
    let t1 = a.spawn();
    let t2 = a.spawn();
    let mut b = Window::hello(&s.socket(), 2, false, CAN_SHARE | CAN_NUMBER);
    b.numbers(A_WHILE);
    // A row moved in A's sidebar: t2 first.
    a.renumber(&[(t2, 1), (t1, 2)]);
    let told = b.numbers(A_WHILE).expect("told");
    assert_eq!((number_of(&told, t2), number_of(&told, t1)), (Some(1), Some(2)));
    // Taking a number another has swaps them: never two of one.
    a.renumber(&[(t1, 1)]);
    let told = b.numbers(A_WHILE).expect("told");
    assert_eq!((number_of(&told, t1), number_of(&told, t2)), (Some(1), Some(2)));
}

#[test]
fn numbers_go_over_jot_restart() {
    let s = Session::start();
    let mut a = Window::hello(&s.socket(), 1, false, CAN_SHARE | CAN_NUMBER);
    let t1 = a.spawn();
    let t2 = a.spawn();
    a.renumber(&[(t2, 1), (t1, 2)]);
    a.numbers(A_WHILE);
    s.jot(&["restart"]);
    let mut again = Window::hello(&s.socket(), 1, true, CAN_SHARE | CAN_NUMBER);
    let told = again.numbers(A_WHILE).expect("told again");
    assert_eq!((number_of(&told, t2), number_of(&told, t1)), (Some(1), Some(2)));
}

#[test]
fn a_window_from_before_numbering_is_not_told() {
    let s = Session::start();
    let mut old = Window::hello(&s.socket(), 1, false, CAN_SHARE);
    old.spawn();
    assert!(old.numbers(A_WHILE).is_none(), "it would not know the message");
}

const CAN_REOPEN: u32 = 4;
const REOPEN_ASK: u8 = 16;
const REOPEN: u8 = 17;

/// `jot restart`'s word to the session, said apart from any window.
fn ask_reopen(s: &Session, exe: &str) {
    let mut c = UnixStream::connect(s.socket()).unwrap();
    let mut o = vec![REOPEN_ASK];
    put_str(&mut o, exe);
    send(&mut c, &o);
}

#[test]
fn reopen_is_told_to_the_windows_that_can_and_not_to_older_ones() {
    let s = Session::start();
    let mut a = Window::hello(&s.socket(), 1, false, CAN_SHARE | CAN_REOPEN);
    let mut old = s.window(2, true);
    ask_reopen(&s, "/some/jot");
    let f = a.expect(REOPEN, A_WHILE).expect("told to reopen");
    assert_eq!(In(&f[1..]).str(), "/some/jot");
    assert!(old.expect(REOPEN, A_WHILE).is_none(), "it would not know the message");
}

/// `jot restart` is the whole of it: the windows too, with nothing more
/// said. The flag it once took for that, which a window from before says to
/// the jot it updates to, is taken still.
#[test]
fn restart_opens_the_windows_again_with_no_flag() {
    for args in [&["restart"][..], &["restart", "--all"][..]] {
        let s = Session::start();
        let a = Window::hello(&s.socket(), 1, false, CAN_SHARE | CAN_REOPEN);
        let name = a.name;
        std::thread::scope(|t| {
            let out = t.spawn(|| s.jot(args));
            std::thread::sleep(Duration::from_millis(800));
            // Its server swapped: reached again, as a window does.
            let mut again = Window::hello(&s.socket(), name, true, CAN_SHARE | CAN_REOPEN);
            assert!(again.expect(REOPEN, Duration::from_secs(5)).is_some(), "{args:?}: told to open again");
            let out = out.join().unwrap();
            assert!(out.contains("terminals"), "{args:?}: {out}");
        });
    }
}

#[test]
fn a_window_reopened_takes_back_its_own_workspaces_and_terminals() {
    let s = Session::start();
    let mut a = Window::hello(&s.socket(), 1, false, CAN_SHARE | CAN_REOPEN);
    let mut b = Window::hello(&s.socket(), 3, false, CAN_SHARE | CAN_REOPEN);
    let (t1, t2) = (a.spawn(), a.spawn());
    a.says(&ws("w1", 10, 0, &side_by_side(&[(None, t1), (None, t2)])));
    a.settles(A_WHILE);
    b.settles(A_WHILE);
    let tb = b.spawn();
    b.says(&format!("{}{}", ws("w1", 10, 1, &side_by_side(&[(None, t1), (None, t2)])), ws("w2", 11, 0, &one(tb))));
    b.settles(A_WHILE);
    ask_reopen(&s, "/some/jot");
    a.expect(REOPEN, A_WHILE).expect("a told");
    b.expect(REOPEN, A_WHILE).expect("b told");
    // Each closes (exec) and opens again as the same window, in either order.
    let (an, bn) = (a.name, b.name);
    drop(b);
    drop(a);
    std::thread::sleep(Duration::from_millis(200));
    let b = Window::hello(&s.socket(), bn, true, CAN_SHARE | CAN_REOPEN);
    let a = Window::hello(&s.socket(), an, true, CAN_SHARE | CAN_REOPEN);
    // Every terminal of the shared workspaces is each one's.
    for t in [t1, t2, tb] {
        assert!(a.given.contains(&t) && b.given.contains(&t), "{t}: a {:?}, b {:?}", a.given, b.given);
    }
    assert!(b.layout.contains("w2"), "b's own workspaces: {}", b.layout);
}

const CAN_PROJECT: u32 = 8;
const NAME: u8 = 17;
const PROJECTS: u8 = 18;

impl Window {
    /// A terminal started in `cwd`: its name there.
    fn spawn_in(&mut self, cwd: &Path) -> u64 {
        let mut o = vec![SPAWN];
        put_str(&mut o, "");
        put_str(&mut o, &cwd.display().to_string());
        o.extend(80u16.to_le_bytes());
        o.extend(24u16.to_le_bytes());
        o.extend(0u32.to_le_bytes());
        o.extend(0u32.to_le_bytes());
        send(&mut self.s, &o);
        let f = self.expect(SPAWNED, Duration::from_secs(5)).expect("spawned");
        In(&f[1..]).u64()
    }

    /// What the session tells of `pane` (its project and name, as Told
    /// encodes them), the first time it does in `wait`; None if it does not.
    fn told_of(&mut self, pane: u64, wait: Duration) -> Option<String> {
        let deadline = Instant::now() + wait;
        loop {
            let f = self.expect(PROJECTS, deadline.checked_duration_since(Instant::now())?)?;
            let mut i = In(&f[1..]);
            let n = i.u32();
            for _ in 0..n {
                let (p, t) = (i.u64(), i.str());
                if p == pane {
                    return Some(t);
                }
            }
        }
    }

    fn names(&mut self, pane: u64, name: &str) {
        let mut o = vec![NAME];
        o.extend(pane.to_le_bytes());
        put_str(&mut o, name);
        send(&mut self.s, &o);
    }
}

#[test]
fn a_terminal_s_project_is_told_as_its_machine_has_it() {
    let s = Session::start();
    let repo = s.dir.join("calendula");
    std::fs::create_dir_all(repo.join(".git")).unwrap();
    std::fs::create_dir_all(repo.join("src")).unwrap();
    let mut a = Window::hello(&s.socket(), 1, false, CAN_SHARE | CAN_PROJECT);
    let t = a.spawn_in(&repo.join("src"));
    let told = a.told_of(t, Duration::from_secs(3)).expect("told");
    assert_eq!(told.split('\t').next(), Some("calendula"), "{told:?}");
}

#[test]
fn a_terminal_named_from_another_machine_is_kept_and_told() {
    let s = Session::start();
    let mut a = Window::hello(&s.socket(), 1, false, CAN_SHARE | CAN_PROJECT);
    let t = a.spawn();
    a.told_of(t, Duration::from_secs(3)).expect("told at first");
    a.names(t, "builds");
    let told = a.told_of(t, Duration::from_secs(3)).expect("told again");
    assert_eq!(told.split('\t').nth(11), Some("builds"), "{told:?}");
    // Kept as this machine's windows keep names.
    let file = std::fs::read_to_string(s.dir.join("state/jot/names")).unwrap_or_default();
    assert!(file.contains(&format!("\t{t}\tbuilds")), "{file:?}");
}

#[test]
fn a_window_from_before_projects_is_not_told() {
    let s = Session::start();
    let mut old = Window::hello(&s.socket(), 1, false, CAN_SHARE);
    let t = old.spawn();
    assert!(old.told_of(t, Duration::from_millis(1500)).is_none(), "it would not know the message");
}

// What a window on another machine says in its hello (FROM_AFAR), and the
// resize and size messages.
const FROM_AFAR: u32 = 16;
const RESIZE: u8 = 3;
const SIZE: u8 = 13;

impl Window {
    /// Its pane resized: `cols` by `rows`.
    fn resizes(&mut self, pane: u64, cols: u16, rows: u16) {
        let mut o = vec![RESIZE];
        o.extend(pane.to_le_bytes());
        o.extend(cols.to_le_bytes());
        o.extend(rows.to_le_bytes());
        o.extend(0u32.to_le_bytes());
        o.extend(0u32.to_le_bytes());
        send(&mut self.s, &o);
    }

    /// The size the session tells it a pane is, next, in `wait`.
    fn told_size(&mut self, pane: u64, wait: Duration) -> Option<(u16, u16)> {
        let deadline = Instant::now() + wait;
        loop {
            let left = deadline.checked_duration_since(Instant::now())?;
            let f = self.expect(SIZE, left)?;
            let mut i = In(&f[1..]);
            if i.u64() == pane {
                let cols = u16::from_le_bytes(i.take(2).try_into().unwrap());
                let rows = u16::from_le_bytes(i.take(2).try_into().unwrap());
                return Some((cols, rows));
            }
        }
    }
}

/// Reported: a terminal's font made larger in a window on another machine
/// (or its panes split there) resized the terminal under its own machine's
/// window. A window here gives it its size while one shows it; the one
/// from afar is told that size, to draw it at.
#[test]
fn a_window_from_afar_does_not_resize_a_terminal_a_window_here_shows() {
    let s = Session::start();
    let mut here = s.window(1, true);
    let t = here.spawn();
    here.says(&ws("w1", 10, 0, &one(t)));
    here.settles(A_WHILE);
    here.resizes(t, 100, 30);
    assert_eq!(here.told_size(t, Duration::from_secs(2)), Some((100, 30)), "its own size, told");
    let mut afar = Window::hello(&s.socket(), 2, false, CAN_SHARE | FROM_AFAR);
    afar.settles(A_WHILE);
    afar.resizes(t, 60, 14);
    assert_eq!(afar.told_size(t, Duration::from_secs(2)), Some((100, 30)), "told the size the window here gives");
    assert_eq!(here.told_size(t, Duration::from_millis(800)), None, "the window here is not told another size");
    // The window here still gives it its size.
    here.resizes(t, 90, 28);
    assert_eq!(afar.told_size(t, Duration::from_secs(2)), Some((90, 28)));
}

/// Alone (no window here shows it), a window from afar sizes it.
#[test]
fn a_window_from_afar_alone_sizes_the_terminal() {
    let s = Session::start();
    let mut afar = Window::hello(&s.socket(), 2, false, CAN_SHARE | FROM_AFAR);
    let t = afar.spawn();
    afar.says(&ws("w1", 10, 0, &one(t)));
    afar.settles(A_WHILE);
    afar.resizes(t, 60, 14);
    assert_eq!(afar.told_size(t, Duration::from_secs(2)), Some((60, 14)));
}

const INPUT: u8 = 2;

impl Window {
    /// Typed into its pane: `text`.
    fn types(&mut self, pane: u64, text: &str) {
        let mut o = vec![INPUT];
        o.extend(pane.to_le_bytes());
        o.extend((text.len() as u32).to_le_bytes());
        o.extend(text.as_bytes());
        send(&mut self.s, &o);
    }
}

/// Asked for (2026-12-15): a terminal is the largest the windows showing it
/// make it, its width the widest's and its height the tallest's, here or
/// afar; typing in one changes nothing (one watched in two places keeps its
/// size, whichever is used); the largest gone, the largest left gives it.
#[test]
fn the_largest_window_gives_the_size_its_width_and_height_apart() {
    let s = Session::start();
    let mut here = s.window(1, true);
    let t = here.spawn();
    here.says(&ws("w1", 10, 0, &one(t)));
    here.settles(A_WHILE);
    here.resizes(t, 100, 30);
    assert_eq!(here.told_size(t, Duration::from_secs(2)), Some((100, 30)));
    let mut afar = Window::hello(&s.socket(), 2, false, CAN_SHARE | FROM_AFAR);
    afar.settles(A_WHILE);
    afar.resizes(t, 60, 40);
    assert_eq!(afar.told_size(t, Duration::from_secs(2)), Some((100, 40)), "the widest's width, the tallest's height");
    assert_eq!(here.told_size(t, Duration::from_secs(2)), Some((100, 40)), "told here too");
    // Typed into afar, then here: nothing changes.
    afar.types(t, " ");
    here.types(t, " ");
    assert_eq!(here.told_size(t, Duration::from_millis(500)), None, "typing gives no size");
    // Afar made wider: its width, the height still the tallest's.
    afar.resizes(t, 120, 20);
    assert_eq!(here.told_size(t, Duration::from_secs(2)), Some((120, 30)));
    // The wider gone: the one left gives it.
    drop(afar);
    assert_eq!(here.told_size(t, Duration::from_secs(3)), Some((100, 30)), "the largest gone: the largest left");
}

impl Window {
    /// A terminal started with its name for good (JOT_PANE_KEY), as a window
    /// bringing back a session after a restart starts it.
    fn spawn_keyed(&mut self, key: &str) -> u64 {
        let mut o = vec![SPAWN];
        put_str(&mut o, "");
        put_str(&mut o, "/tmp");
        o.extend(80u16.to_le_bytes());
        o.extend(24u16.to_le_bytes());
        o.extend(0u32.to_le_bytes());
        o.extend(0u32.to_le_bytes());
        put_str(&mut o, key);
        send(&mut self.s, &o);
        let f = self.expect(SPAWNED, Duration::from_secs(5)).expect("spawned");
        In(&f[1..]).u64()
    }
}

impl Session {
    /// The session file, once it has `want` in it (None in a few seconds).
    fn saved_with(&self, want: &str) -> Option<String> {
        let path = self.dir.join("state").join("jot").join("session.toml");
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if let Ok(text) = std::fs::read_to_string(&path) {
                if text.contains(want) {
                    return Some(text);
                }
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        None
    }
}

/// The key written for pane `id` in a session file: `key = "..."` in its table.
fn key_of(saved: &str, id: u64) -> Option<String> {
    let at = saved.find(&format!("id = {id}\n"))?;
    let rest = &saved[at..];
    let end = rest.find("\n[").unwrap_or(rest.len());
    rest[..end].lines().find_map(|l| l.strip_prefix("key = \"")).map(|k| k.trim_end_matches('"').to_string())
}

#[test]
fn a_pane_keeps_its_key_in_the_saved_session() {
    let s = Session::start();
    let mut a = s.window(1, true);
    let kept = a.spawn_keyed("0123456789abcdef");
    let new = a.spawn();
    a.says(&ws("w1", 10, 0, &side_by_side(&[(None, kept), (None, new)])));
    let saved = s.saved_with("0123456789abcdef").expect("saved with the key it was given");
    let fresh = key_of(&saved, new).expect("a new pane given a key");
    assert!(fresh.len() == 16 && fresh.bytes().all(|b| b.is_ascii_hexdigit()) && fresh != "0123456789abcdef", "{saved}");
}

#[test]
fn a_pane_s_key_goes_over_jot_restart() {
    let s = Session::start();
    let mut a = s.window(1, true);
    let t = a.spawn_keyed("fedcba9876543210");
    a.says(&ws("w1", 10, 0, &one(t)));
    s.saved_with("fedcba9876543210").expect("saved");
    std::fs::remove_file(s.dir.join("state").join("jot").join("session.toml")).unwrap();
    let out = s.jot(&["restart"]);
    assert!(out.contains("terminals"), "{out}");
    let mut again = Window::hello(&s.socket(), a.name, true, CAN_SHARE);
    again.says(&ws("w1", 10, 1, &one(t)));
    assert!(s.saved_with("fedcba9876543210").is_some(), "the key read back from the shell after the restart");
}

/// A process's parent, from /proc.
fn ppid(pid: u32) -> Option<u32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    stat[stat.rfind(')')? + 2..].split_whitespace().nth(1)?.parse().ok()
}

/// The process `jot serve` at `sock`, by its command line.
fn serve_at(sock: &Path) -> Option<u32> {
    let want = format!("serve\0{}", sock.display());
    std::fs::read_dir("/proc").ok()?.flatten().filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok()).find(|pid| std::fs::read(format!("/proc/{pid}/cmdline")).is_ok_and(|c| String::from_utf8_lossy(&c).contains(&want)))
}

/// A session `jot bridge` starts (a window on another machine reaching
/// this one before anything here has) is not the bridge's: under it, it
/// was under sshd, and a prompt that looks there (twig's) said "(ssh)" on
/// this machine's own panes.
#[test]
fn a_session_the_bridge_starts_is_not_under_it() {
    let dir = std::env::temp_dir().join(format!("jot-b{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let uid = unsafe { libc_getuid() };
    let run = dir.join("run");
    std::fs::create_dir_all(run.join(format!("jot-{uid}"))).unwrap();
    let sock = run.join(format!("jot-{uid}")).join("session.sock");
    let mut bridge = Command::new(env!("CARGO_BIN_EXE_jot")).arg("bridge").env("XDG_RUNTIME_DIR", &run).env("XDG_STATE_HOME", dir.join("state")).env("SHELL", "/bin/sh").stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).spawn().expect("jot bridge");
    let deadline = Instant::now() + Duration::from_secs(5);
    let serve = loop {
        if let Some(p) = serve_at(&sock).filter(|_| UnixStream::connect(&sock).is_ok()) {
            break p;
        }
        assert!(Instant::now() < deadline, "the bridge did not start a session");
        std::thread::sleep(Duration::from_millis(20));
    };
    let parent = ppid(serve);
    let _ = Command::new("kill").arg(serve.to_string()).status();
    let _ = bridge.kill();
    let _ = bridge.wait();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(parent.is_some() && parent != Some(bridge.id()), "the session's parent is the bridge ({parent:?})");
}

const OUTPUT: u8 = 3;
const QUEUE: u8 = 8;

impl Window {
    /// Its pane's queue, said: `items` waiting for the prompt, not held.
    fn queues(&mut self, pane: u64, items: &[&str]) {
        let mut o = vec![QUEUE];
        o.extend(pane.to_le_bytes());
        o.extend((items.len() as u32).to_le_bytes());
        for i in items {
            put_str(&mut o, i);
        }
        o.push(0); // not held
        o.extend(0u32.to_le_bytes()); // nothing waiting on another pane
        o.push(0); // its end not meant
        send(&mut self.s, &o);
    }

    /// What `pane` printed, read until `needle` is in it; false if it is not
    /// in `wait`.
    fn prints(&mut self, pane: u64, needle: &str, wait: Duration) -> bool {
        let deadline = Instant::now() + wait;
        let mut seen = Vec::new();
        while let Some(left) = deadline.checked_duration_since(Instant::now()) {
            let Some(f) = self.expect(OUTPUT, left) else { return false };
            let mut i = In(&f[1..]);
            if i.u64() == pane {
                seen.extend(i.bytes());
                if String::from_utf8_lossy(&seen).contains(needle) {
                    return true;
                }
            }
        }
        false
    }
}

/// A bash in `pane` that marks its prompts and commands' ends as jot's
/// shell integration does (OSC 133 A, and D with the exit status).
fn marking_bash(w: &mut Window, pane: u64) {
    w.types(pane, "exec bash --norc --noprofile\r");
    std::thread::sleep(Duration::from_millis(400));
    w.types(pane, "PROMPT_COMMAND='printf \"\\033]133;D;%s\\007\\033]133;A\\007\" $?'; echo MARK''ING\r");
    assert!(w.prints(pane, "MARKING", Duration::from_secs(5)), "bash came up");
    std::thread::sleep(Duration::from_millis(300));
}

/// Reported: a command queued behind `sleep` stayed waiting when the sleep
/// was stopped with Ctrl C (it ended "failed", exit 130, which held the
/// queue). Stopped is not failed: the queued one runs at the next prompt.
#[test]
fn a_command_queued_behind_one_stopped_with_ctrl_c_runs_next() {
    let s = Session::start();
    let mut a = s.window(1, true);
    let t = a.spawn();
    a.says(&ws("w1", 10, 0, &one(t)));
    marking_bash(&mut a, t);
    a.types(t, "sleep 30\r");
    std::thread::sleep(Duration::from_millis(400));
    a.queues(t, &["echo QUEUED''RAN"]);
    std::thread::sleep(Duration::from_millis(200));
    a.types(t, "\x03");
    assert!(a.prints(t, "QUEUEDRAN", Duration::from_secs(5)), "the queued command ran after Ctrl C");
}

/// A command that fails (exit 1 to 127) still holds what is queued behind
/// it, as before.
#[test]
fn a_command_queued_behind_one_that_fails_waits() {
    let s = Session::start();
    let mut a = s.window(1, true);
    let t = a.spawn();
    a.says(&ws("w1", 10, 0, &one(t)));
    marking_bash(&mut a, t);
    a.types(t, "sleep 1; false\r");
    std::thread::sleep(Duration::from_millis(300));
    a.queues(t, &["echo QUEUED''RAN"]);
    assert!(!a.prints(t, "QUEUEDRAN", Duration::from_secs(3)), "a failure holds the queue");
}

/// This machine's quake window, and another machine's as it names itself
/// here (QUAKE_WINDOW's top half, its own bottom: see quake_window_of).
const QUAKE_WINDOW: u64 = 0x6a6f_7444_726f_7001;
const QUAKE_AFAR: u64 = 0x6a6f_7444_1234_5679;

#[test]
fn another_machines_quake_window_does_not_put_this_ones_out() {
    let s = Session::start();
    let mut here = Window::hello(&s.socket(), QUAKE_WINDOW, true, 0);
    let mine = here.spawn();
    // Another machine's quake window reaches the session, and again (its
    // link dropped): this one's is still there, and keeps its terminal.
    let mut afar = Window::hello(&s.socket(), QUAKE_AFAR, true, FROM_AFAR);
    assert!(!afar.given.contains(&mine), "another machine's quake window took this one's terminal");
    let theirs = afar.spawn();
    drop(afar);
    let afar = Window::hello(&s.socket(), QUAKE_AFAR, true, FROM_AFAR);
    assert_eq!(afar.given, vec![theirs]);
    let _ = here.spawn();
    // And it is a quake window still: a window come is not given its
    // terminal once it goes.
    drop(afar);
    std::thread::sleep(A_WHILE);
    let plain = s.window(9, false);
    assert!(!plain.given.contains(&theirs), "a new window took another machine's quake window's terminal");
}

#[test]
fn the_quake_window_first_after_a_restart_does_not_save_over_the_last_session() {
    // The machine restarted: the last session saved, and the quake window
    // (Ctrl Space) starts the session before any other window.
    let s = Session::start();
    let file = s.dir.join("state").join("jot").join("session.toml");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, format!("current = 0\n{}", ws("w-last", 77, 0, "v = [\"\", \"\"]"))).unwrap();
    let mut quake = Window::hello(&s.socket(), QUAKE_WINDOW, true, 0);
    let t = quake.spawn();
    quake.says(&ws("quake", 5, 0, &one(t)));
    std::thread::sleep(A_WHILE);
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("w-last") && !text.contains("\"quake\""), "the last session saved over by the quake window's: {text}");
    // The window that comes next is told it is the first, to offer the
    // last session back.
    let mut a = s.window(1, true);
    assert!(a.layout.contains("first = true"), "not told it is the first window: {:?}", a.layout);
    // Saved from then on.
    let u = a.spawn();
    a.says(&ws("w-new", 10, 0, &one(u)));
    s.saved_with("w-new").expect("saved once a window came");
    // A second window is not the first.
    let b = s.window(2, true);
    assert!(!b.layout.contains("first = true"), "a second window told it is the first: {:?}", b.layout);
}

#[test]
fn a_pane_s_key_is_saved_in_the_saved_layout_too() {
    // A restart opens a workspace as it was saved (draft.rs): its panes
    // keep their keys, and their programs' resume, only if that has them.
    let s = Session::start();
    let mut a = s.window(1, true);
    let t = a.spawn_keyed("0011223344556677");
    a.says(&format!("{}[workspace.saved]\n{}\n", ws("w1", 10, 0, &one(t)), one(t)));
    let saved = s.saved_with("0011223344556677").expect("saved");
    let after = &saved[saved.find("[workspace.saved]").expect("a saved layout")..];
    assert!(after.contains("key = \"0011223344556677\""), "no key in the saved layout: {saved}");
}

#[test]
fn a_session_started_afresh_keeps_the_last_one_apart() {
    // The session saved before the machine restarted.
    let last = format!("current = 0\n{}", ws("w-before", 77, 0, "v = [\"\", \"\"]"));
    let before = last.clone();
    let s = Session::start_with(move |dir| {
        std::fs::create_dir_all(dir.join("state/jot")).unwrap();
        std::fs::write(dir.join("state/jot/session.toml"), &before).unwrap();
    });
    let kept = s.dir.join("state/jot/session.last.toml");
    assert_eq!(std::fs::read_to_string(&kept).ok().as_deref(), Some(last.as_str()), "not kept apart");
    // A window starting fresh, its work saved over session.toml: the kept one stays.
    let mut a = s.window(1, true);
    let t = a.spawn();
    a.says(&ws("w-new", 10, 0, &one(t)));
    s.saved_with("w-new").expect("saved");
    assert!(std::fs::read_to_string(&kept).unwrap().contains("w-before"), "the kept one was saved over");
}

/// `jot serve --boot`, as jot.service runs it: its socket's folder gone with
/// the restart.
fn booted(dir: &Path, config: &str, last: Option<&str>) -> (Session, PathBuf) {
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(dir.join("state/jot")).unwrap();
    std::fs::create_dir_all(dir.join("config/jot")).unwrap();
    std::fs::create_dir_all(dir.join("bin")).unwrap();
    std::fs::create_dir_all(dir.join("flick")).unwrap();
    // A claude that has no conversation to go on with, and says what it ran as.
    let claude = dir.join("bin/claude");
    std::fs::write(&claude, format!("#!/bin/sh\necho \"$PWD $*\" >> {}/ran\n[ $# = 0 ] || exit 1\nexec sleep 60\n", dir.display())).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
    let agy = dir.join("bin/agy");
    std::fs::write(&agy, format!("#!/bin/sh\necho \"agy $*\" >> {}/ran\nexec sleep 60\n", dir.display())).unwrap();
    std::fs::set_permissions(&agy, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(dir.join("config/jot/config.toml"), config.replace("DIR", &dir.display().to_string())).unwrap();
    if let Some(last) = last {
        std::fs::write(dir.join("state/jot/session.toml"), last.replace("DIR", &dir.display().to_string())).unwrap();
    }
    let sock = dir.join("gone/session.sock");
    let path = format!("{}:/usr/bin:/bin", dir.join("bin").display());
    let serve = Command::new(env!("CARGO_BIN_EXE_jot"))
        .args(["serve"])
        .arg(&sock)
        .arg("--boot")
        .envs(env(dir))
        .env("XDG_CONFIG_HOME", dir.join("config"))
        .env("HOME", dir)
        .env("PATH", path)
        .stderr(std::fs::File::create(dir.join("serve.log")).unwrap())
        .spawn()
        .unwrap();
    (Session { dir: dir.to_path_buf(), serve }, sock)
}

fn wait_for(what: &str, mut ok: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !ok() {
        assert!(Instant::now() < deadline, "{what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

// woodwind, 2026-12-19: /run emptied by the restart, jot.service ended with
// "No such file or directory" and nothing came back.
#[test]
fn started_at_boot_it_makes_its_socket_s_folder_and_opens_what_is_always_open() {
    let dir = std::env::temp_dir().join(format!("jot-tb{}", std::process::id()));
    let (_s, sock) = booted(&dir, "web = false\n[[workspace]]\ncwd = \"DIR/flick\"\nagents = [\"claude\"]\n", None);
    wait_for("no session at boot", || UnixStream::connect(&sock).is_ok());
    let ran = dir.join("ran");
    let want = format!("{0}/flick --continue\n{0}/flick \n", dir.display());
    wait_for("its agent not started anew", || std::fs::read_to_string(&ran).is_ok_and(|t| t == want));
}

#[test]
fn what_is_always_open_is_resumed_where_it_was_and_not_twice() {
    let dir = std::env::temp_dir().join(format!("jot-tr{}", std::process::id()));
    let last = "[resume]\naaaaaaaaaaaaaaaa = \"claude --resume x\"\n[[workspace]]\nname = \"flick\"\nid = 5\nlayout = { key = \"aaaaaaaaaaaaaaaa\", cwd = \"DIR/flick\" }\n";
    let (_s, sock) = booted(&dir, "web = false\n[[workspace]]\ncwd = \"DIR/flick\"\nagents = [\"claude\"]\n", Some(last));
    wait_for("no session at boot", || UnixStream::connect(&sock).is_ok());
    let ran = dir.join("ran");
    let want = format!("{0}/flick --resume x\n{0}/flick --continue\n{0}/flick \n", dir.display());
    wait_for("not its own, then the latest, then a new one", || std::fs::read_to_string(&ran).is_ok_and(|t| t == want));
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(std::fs::read_to_string(&ran).unwrap(), want, "started once");
}

// Asked for: a workspace added to config.toml (a synced dotfiles repository)
// opens by itself, with no window, its folder there or made later; once.
#[test]
fn one_added_to_the_config_while_it_runs_opens_by_itself() {
    let dir = std::env::temp_dir().join(format!("jot-ta{}", std::process::id()));
    let first = "web = false\n[[workspace]]\ncwd = \"DIR/flick\"\nagents = [\"claude\"]\n";
    let (_s, sock) = booted(&dir, first, None);
    wait_for("no session at boot", || UnixStream::connect(&sock).is_ok());
    let ran = || std::fs::read_to_string(dir.join("ran")).unwrap_or_default();
    wait_for("the first not started", || ran().lines().count() == 2);
    // The config a link, as from a dotfiles repository.
    let at = dir.display().to_string();
    let more = format!("{first}[[workspace]]\ncwd = \"DIR/later\"\nagents = [\"claude\", \"agy\"]\n").replace("DIR", &at);
    std::fs::write(dir.join("synced.toml"), more).unwrap();
    std::fs::remove_file(dir.join("config/jot/config.toml")).unwrap();
    std::os::unix::fs::symlink(dir.join("synced.toml"), dir.join("config/jot/config.toml")).unwrap();
    std::thread::sleep(Duration::from_millis(2500));
    assert_eq!(ran().lines().count(), 2, "nothing to open yet, nothing twice");
    std::fs::create_dir_all(dir.join("later")).unwrap();
    wait_for("the new one not started", || ran().contains(&format!("{at}/later --continue\n")) && ran().contains(&format!("{at}/later \n")) && ran().contains("agy --continue"));
    wait_for("not saved", || std::fs::read_to_string(dir.join("state/jot/session.toml")).is_ok_and(|t| t.contains("name = \"later\"") && t.contains("name = \"flick\"")));
    std::thread::sleep(Duration::from_millis(2500));
    assert_eq!(ran().lines().count(), 5, "opened once");
    let saved = std::fs::read_to_string(dir.join("state/jot/session.toml")).unwrap();
    assert_eq!(saved.matches("name = \"later\"").count(), 1, "both agents in one workspace: {saved}");
}

// Asked for: over ssh, something started in jot and left running, with no
// window, the last session there as well.
#[test]
fn jot_start_runs_a_command_in_the_session_with_no_window() {
    let last = format!("current = 0\n{}", ws("w-before", 77, 0, "cmd = \"\"\ncwd = \"/usr\""));
    let s = Session::start_with(move |dir| {
        std::fs::create_dir_all(dir.join("state/jot")).unwrap();
        std::fs::write(dir.join("state/jot/session.toml"), &last).unwrap();
    });
    let dir = s.dir.join("proj");
    std::fs::create_dir_all(&dir).unwrap();
    let at = dir.display().to_string();
    let out = s.jot(&["start", "--in", &at, "sh", "-c", "echo \"it's on\" > ran; exec sleep 60"]);
    assert!(out.contains("runs in"), "{out}");
    wait_for("not run in its folder", || std::fs::read_to_string(dir.join("ran")).is_ok_and(|t| t == "it's on\n"));
    // Again: beside it, in the same workspace; named, in one of its own.
    s.jot(&["start", "--in", &at, "sleep 61"]);
    s.jot(&["start", "--in", &at, "--name", "apart", "sleep 62"]);
    let saved = s.saved_with("apart").expect("not saved");
    assert_eq!(saved.matches("name = \"proj\"").count(), 1, "{saved}");
    assert!(saved.contains("w-before"), "the last session lost: {saved}");
    assert!(s.jot(&["start", "--in", "/not/there", "x"]).contains("not there"));
    // A window coming has them.
    let w = s.window(1, true);
    assert_eq!(w.given.len(), 4, "{}", w.layout);
}
