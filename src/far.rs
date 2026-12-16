//! Files on another machine, for a pane that is there: a terminal of a
//! jot machine's (skyfall), or `ssh host` typed in a pane here. A path in
//! such a pane is that machine's, so whether it is a file, a folder or
//! nothing is asked of that machine, never this one's disk ("jot: remote
//! panes" canvas, boards 2 and 3).
//!
//! The asking goes over ssh, as the user has it set up: one quiet `sh` on
//! the other machine per machine, kept while it is used, a path a line in,
//! an answer a line out. Nothing is installed there. All of it on threads
//! of its own: until an answer comes a path is "not known yet" (no chip),
//! as a network share's is (fsprobe.rs), and the window is woken when it
//! comes.
//!
//! A login typed in a pane (`ssh skyfall`) is read from the ssh command
//! running, its options kept (user, port, key, jump host), never guessed
//! from the screen. Its folder there comes from the shell there: the
//! folder its prompt reports (OSC 7, the title), else its login shell
//! found by age (the one shell under sshd as old as the ssh here) and
//! that shell's folder read. Where none of it can be sure, a path is not
//! looked up at all: it is something to copy, as written.

use crate::fsprobe::Meta;
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// How long an answer about a path is kept.
const KEEP: Duration = Duration::from_secs(20);
/// Unused this long, the connection to a machine is let go.
const IDLE: Duration = Duration::from_secs(300);
/// After it failed, how long before trying it again.
const RETRY: Duration = Duration::from_secs(30);
/// How often the folder of a login is asked again while it is looked at.
const CWD_EVERY: Duration = Duration::from_millis(1500);
/// The most asked at once.
const BATCH: usize = 64;

/// The other machine's side: a shell reading what is asked, a line each.
///   p PATH  d (a folder), f (anything else there), m (nothing)
///   s AGE   the one login shell (under sshd, on a terminal) about AGE
///           seconds old: its pid; - for none, or more than one
///   w PID   that shell's folder; - when it is gone, or something in it
///           (tmux, ssh, su) makes its folder not the one shown
///   f PID   what is in front of that shell, when it is ssh (a hop on to
///           another machine): its age in seconds and its command line,
///           its words split by \x1f; - when it is not
/// No single quote in it: it is sent inside one, to whatever the login
/// shell is (bash, tcsh, fish).
const SCRIPT: &str = concat!(
    "printf \"jot-far\\n\"; ",
    "while IFS= read -r l; do a=${l#??}; case $l in ",
    "\"p \"*) case $a in \"~\") q=$HOME;; \"~/\"*) q=$HOME/${a#??};; *) q=$a;; esac; ",
    "if [ -d \"$q\" ]; then echo d; elif [ -e \"$q\" ]; then echo f; else echo m; fi;; ",
    "\"s \"*) n=0; r=-; for s in $(ps -u \"$(id -u)\" -o pid=,ppid=,sid=,etimes=,tty= 2>/dev/null | ",
    "awk -v a=\"$a\" \"\\$1==\\$3 && \\$5!=\\\"?\\\" {d=\\$4-a; if (d<0) d=-d; if (d<=2) print \\$1\\\":\\\"\\$2}\"); do ",
    "c=$(ps -o comm= -p ${s#*:} 2>/dev/null); case $c in sshd*) n=$((n+1)); r=${s%:*};; esac; done; ",
    "[ $n = 1 ] || r=-; echo $r;; ",
    "\"w \"*) t=$(ps -o tpgid= -p \"$a\" 2>/dev/null | tr -d \" \"); c=$(ps -o comm= -p \"$t\" 2>/dev/null); ",
    "case $c in \"\"|tmux*|screen*|ssh|mosh*|docker*|podman*|kubectl|su|sudo|zellij|et) echo -;; ",
    "*) readlink \"/proc/$a/cwd\" 2>/dev/null || echo -;; esac;; ",
    "\"f \"*) t=$(ps -o tpgid= -p \"$a\" 2>/dev/null | tr -d \" \"); c=$(ps -o comm= -p \"$t\" 2>/dev/null); ",
    "if [ -z \"$t\" ] || [ \"$t\" = \"$a\" ] || [ \"$c\" != ssh ]; then echo -; else e=$(ps -o etimes= -p \"$t\" | tr -d \" \"); ",
    "printf \"%s \" \"$e\"; tr \"\\\\000\" \"\\\\037\" < /proc/$t/cmdline; echo; fi;; ",
    "*) echo -;; esac; done"
);

/// What is asked of the other machine.
enum Ask {
    Path(String),
    /// The login shell of this login, by the age of its ssh here.
    Shell(Arc<Far>),
    /// This login's folder, its shell known.
    Folder(Arc<Far>, u32),
    /// What is in front of that shell there (a hop on, ssh).
    Front(Arc<Far>, u32),
}

impl Ask {
    fn write_line(&self, out: &mut String) {
        use std::fmt::Write;
        match self {
            Ask::Path(p) => {
                out.push_str("p ");
                out.push_str(p);
                out.push('\n');
            }
            Ask::Shell(f) => {
                let _ = writeln!(out, "s {}", f.age().unwrap_or(u64::MAX / 2));
            }
            Ask::Folder(_, pid) => {
                let _ = writeln!(out, "w {pid}");
            }
            Ask::Front(_, pid) => {
                let _ = writeln!(out, "f {pid}");
            }
        }
    }
}

#[derive(Default)]
struct Known {
    paths: HashMap<String, (Instant, Meta)>,
    asked: HashSet<String>,
    /// Failed: not tried again until then, and what it said.
    down: Option<(Instant, String)>,
}

/// One way to reach a machine: ssh's options and its host. Shared by every
/// pane that reaches it so.
pub struct Line {
    host: String,
    opts: Vec<String>,
    /// Where ssh is run from (its -i key may be named from there).
    dir: Option<PathBuf>,
    /// A hop's: the machine its ssh runs on, which reaches it as the user's
    /// own ssh did, with that machine's keys and known hosts.
    via: Option<Arc<Line>>,
    key: String,
    known: Mutex<Known>,
    tx: Mutex<Option<Sender<Ask>>>,
}

/// `s` in single quotes for any login shell (sh, bash, tcsh, fish): a quote
/// in it closed, given as \', and opened again.
fn squote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

impl Line {
    /// The command each machine after the first is reached by, run by the
    /// login shell of the one before it, innermost the script: `exec ssh …
    /// host2 'exec ssh … host3 '\''exec sh -c …'\'''`.
    fn onward(chain: &[&Line]) -> String {
        match chain.split_first() {
            None => format!("exec sh -c {}", squote(SCRIPT)),
            Some((next, rest)) => {
                let opts: Vec<String> = next.opts.iter().map(|o| squote(o)).collect();
                format!("exec ssh -T -o BatchMode=yes -o ConnectTimeout=10 -o ForwardX11=no {} {} {}", opts.join(" "), squote(&next.host), squote(&Self::onward(rest)))
            }
        }
    }

    /// A machine reached by an ssh run on `parent`'s.
    fn through(parent: &Arc<Line>, host: &str, opts: Vec<String>) -> Arc<Line> {
        let key = format!("{}\0>{}\0{host}", parent.key, opts.join("\0"));
        let mut l = lines().lock().unwrap_or_else(|e| e.into_inner());
        l.entry(key.clone()).or_insert_with(|| Arc::new(Line { host: host.to_string(), opts, dir: None, via: Some(parent.clone()), key, known: Mutex::new(Known::default()), tx: Mutex::new(None) })).clone()
    }
}

fn lines() -> &'static Mutex<HashMap<String, Arc<Line>>> {
    static L: OnceLock<Mutex<HashMap<String, Arc<Line>>>> = OnceLock::new();
    L.get_or_init(|| Mutex::new(HashMap::new()))
}

impl Line {
    fn get(host: &str, opts: Vec<String>, dir: Option<PathBuf>) -> Arc<Line> {
        let key = format!("{}\0{host}", opts.join("\0"));
        let mut l = lines().lock().unwrap_or_else(|e| e.into_inner());
        l.entry(key.clone()).or_insert_with(|| Arc::new(Line { host: host.to_string(), opts, dir, via: None, key, known: Mutex::new(Known::default()), tx: Mutex::new(None) })).clone()
    }

    fn down(&self) -> bool {
        self.known.lock().ok().and_then(|k| k.down.as_ref().map(|(until, _)| *until > Instant::now())).unwrap_or(false)
    }

    fn send(self: &Arc<Self>, ask: Ask) {
        let mut tx = self.tx.lock().unwrap_or_else(|e| e.into_inner());
        let ask = match tx.as_ref() {
            Some(t) => match t.send(ask) {
                Ok(()) => return,
                Err(e) => e.0,
            },
            None => ask,
        };
        let (t, rx) = channel::<Ask>();
        let _ = t.send(ask);
        *tx = Some(t);
        let me = self.clone();
        let _ = std::thread::Builder::new().name("far".into()).spawn(move || me.work(rx));
    }

    /// What a path there is: as last found, else Unknown (asked now).
    fn meta(self: &Arc<Self>, path: &str) -> Meta {
        let mut k = self.known.lock().unwrap_or_else(|e| e.into_inner());
        let prev = k.paths.get(path).copied();
        if let Some((at, m)) = prev {
            if at.elapsed() < KEEP {
                return m;
            }
        }
        if k.down.as_ref().is_some_and(|(until, _)| *until > Instant::now()) {
            return Meta::Unknown;
        }
        if !k.asked.contains(path) {
            let owned = path.to_string();
            k.asked.insert(owned.clone());
            drop(k);
            self.send(Ask::Path(owned));
        }
        // An old answer, while it is asked again.
        prev.map_or(Meta::Unknown, |(_, m)| m)
    }

    /// The thread that asks: the shell there started when needed, what is
    /// waiting sent at once and answered in order.
    fn work(self: Arc<Self>, rx: std::sync::mpsc::Receiver<Ask>) {
        let mut conn: Option<(std::process::Child, std::process::ChildStdin, BufReader<std::process::ChildStdout>)> = None;
        let mut write_buf = String::with_capacity(4096);
        let mut line_buf = String::with_capacity(256);
        loop {
            let first = match rx.recv_timeout(IDLE) {
                Ok(a) => a,
                Err(RecvTimeoutError::Timeout) => {
                    if let Some((mut c, ..)) = conn.take() {
                        let _ = c.kill();
                        let _ = c.wait();
                    }
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => break,
            };
            let mut batch = Vec::with_capacity(16);
            batch.push(first);
            while batch.len() < BATCH {
                match rx.try_recv() {
                    Ok(a) => batch.push(a),
                    Err(_) => break,
                }
            }
            if conn.is_none() {
                match self.connect() {
                    Ok(c) => conn = Some(c),
                    Err(why) => {
                        self.failed(&batch, why);
                        continue;
                    }
                }
            }
            let Some((_, w, r)) = conn.as_mut() else { continue };
            write_buf.clear();
            for a in &batch {
                a.write_line(&mut write_buf);
            }
            let mut answers = Vec::with_capacity(batch.len());
            let mut ok = w.write_all(write_buf.as_bytes()).and_then(|_| w.flush()).is_ok();
            while ok && answers.len() < batch.len() {
                line_buf.clear();
                ok = matches!(r.read_line(&mut line_buf), Ok(n) if n > 0);
                answers.push(line_buf.trim_end_matches(['\n', '\r']).to_string());
            }
            if !ok {
                if let Some((mut c, ..)) = conn.take() {
                    let _ = c.kill();
                    let _ = c.wait();
                }
                self.failed(&batch, "the connection closed".into());
                continue;
            }
            self.answered(batch, answers);
        }
    }

    fn connect(&self) -> Result<(std::process::Child, std::process::ChildStdin, BufReader<std::process::ChildStdout>), String> {
        use std::process::{Command, Stdio};
        // The machine reached first, and those reached from it in turn (a
        // hop's: the user's ssh within ssh, done the same way).
        let mut chain: Vec<&Line> = vec![self];
        while let Some(v) = chain.last().and_then(|l| l.via.as_deref()) {
            chain.push(v);
        }
        chain.reverse();
        let root = chain[0];
        let mut cmd = Command::new("ssh");
        cmd.args(["-T", "-o", "BatchMode=yes", "-o", "ConnectTimeout=10", "-o", "ServerAliveInterval=15", "-o", "ServerAliveCountMax=2"]);
        cmd.args(["-o", "ClearAllForwardings=yes", "-o", "PermitLocalCommand=no", "-o", "RemoteCommand=none", "-o", "RequestTTY=no", "-o", "ForwardX11=no"]);
        // (A hop's onward ssh may log in with the keys the user forwards.)
        if chain.len() == 1 {
            cmd.args(["-o", "ForwardAgent=no"]);
        }
        // A connection shared with another ssh only where it outlives that
        // one (ControlPersist): else the user's own ssh, the first, would
        // wait at its exit for this one to end.
        if !shares(&root.host, &root.opts, root.dir.as_deref()) {
            cmd.args(["-o", "ControlMaster=no", "-o", "ControlPath=none"]);
        }
        cmd.args(&root.opts).arg(&root.host).arg(Self::onward(&chain[1..]));
        if let Some(d) = root.dir.as_ref().filter(|d| d.is_dir()) {
            cmd.current_dir(d);
        }
        let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| format!("ssh: {e}"))?;
        let (Some(w), Some(out)) = (child.stdin.take(), child.stdout.take()) else { return Err("ssh: no pipes".into()) };
        let err = child.stderr.take();
        let mut r = BufReader::new(out);
        // What its login prints first (a banner, a motd) is passed over.
        let mut line = String::new();
        for _ in 0..200 {
            line.clear();
            match r.read_line(&mut line) {
                Ok(n) if n > 0 => {
                    if line.trim_end() == "jot-far" {
                        return Ok((child, w, r));
                    }
                }
                _ => break,
            }
        }
        let _ = child.kill();
        let _ = child.wait();
        let mut said = String::new();
        if let Some(mut e) = err {
            use std::io::Read;
            let _ = e.read_to_string(&mut said);
        }
        Err(said.lines().map(str::trim).filter(|l| !l.is_empty()).last().unwrap_or("it did not answer").to_string())
    }

    fn failed(&self, batch: &[Ask], why: String) {
        if let Ok(mut k) = self.known.lock() {
            k.down = Some((Instant::now() + RETRY, why));
            for a in batch {
                if let Ask::Path(p) = a {
                    k.asked.remove(p);
                }
            }
        }
        for a in batch {
            match a {
                Ask::Shell(f) | Ask::Folder(f, _) => f.cwd_answer(None, None),
                Ask::Front(f, pid) => f.front_answer(*pid, None),
                Ask::Path(_) => {}
            }
        }
        crate::fsprobe::answered();
    }

    fn answered(&self, batch: Vec<Ask>, answers: Vec<String>) {
        let now = Instant::now();
        let mut followups = Vec::new();
        if let Ok(mut k) = self.known.lock() {
            k.down = None;
            for (a, said) in batch.iter().zip(&answers) {
                if let Ask::Path(p) = a {
                    let m = match said.as_str() {
                        "d" => Meta::Dir,
                        "f" => Meta::File,
                        _ => Meta::Missing,
                    };
                    k.asked.remove(p);
                    k.paths.insert(p.clone(), (now, m));
                }
            }
            if k.paths.len() > 4000 {
                k.paths.retain(|_, (at, _)| at.elapsed() < KEEP);
            }
        }
        for (a, said) in batch.into_iter().zip(answers) {
            match a {
                Ask::Path(_) => {}
                Ask::Shell(f) => match said.parse::<u32>() {
                    Ok(pid) => {
                        f.cwd_answer(Some(pid), None);
                        followups.push(Ask::Folder(f, pid));
                    }
                    Err(_) => f.cwd_answer(None, None),
                },
                Ask::Folder(f, pid) => f.cwd_answer(Some(pid), Some(said).filter(|s| s.starts_with('/'))),
                Ask::Front(f, pid) => f.front_answer(pid, Some(said)),
            }
        }
        // (The folder of a shell just found: asked at once, next.)
        if !followups.is_empty() {
            if let Ok(tx) = self.tx.lock() {
                if let Some(t) = tx.as_ref() {
                    for a in followups {
                        let _ = t.send(a);
                    }
                }
            }
        }
        crate::fsprobe::answered();
    }
}

/// Whether ssh shares a connection to this host and keeps it after the
/// first ssh ends (`ControlPersist`), as `ssh -G` says.
fn shares(host: &str, opts: &[String], dir: Option<&Path>) -> bool {
    let mut cmd = std::process::Command::new("ssh");
    cmd.args(opts).arg("-G").arg(host).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    if let Some(d) = dir.filter(|d| d.is_dir()) {
        cmd.current_dir(d);
    }
    let Ok(out) = cmd.output() else { return false };
    let text = String::from_utf8_lossy(&out.stdout);
    let get = |k: &str| text.lines().find_map(|l| l.strip_prefix(k).and_then(|v| v.strip_prefix(' ')).map(str::trim)).unwrap_or("");
    !matches!(get("controlmaster"), "" | "false" | "no") && !matches!(get("controlpersist"), "" | "no" | "false") && !matches!(get("controlpath"), "" | "none")
}

#[derive(Default)]
struct Folder {
    pid: Option<u32>,
    /// Asked without finding the shell: given up after a few.
    tries: u8,
    path: Option<PathBuf>,
    at: Option<Instant>,
    asking: bool,
}

/// Where a pane (or some of its rows) is: a machine reached by ssh, and,
/// for a login typed here, its own folder there.
pub struct Far {
    /// As shown (the host, without its user), and the host as ssh was
    /// given it when no other option was (to tell one of jot's machines).
    /// A login's, once its command has been read.
    who: OnceLock<(String, Option<String>)>,
    line: OnceLock<Option<Arc<Line>>>,
    /// The ssh's process group here, for its age.
    pgrp: i32,
    /// A hop's (ssh run on the machine before it): its age there when it
    /// was found, and when; its age now is from these.
    born: Option<(u64, Instant)>,
    /// What is in front of each shell there it was asked about (its pid):
    /// an ssh on to another machine, its age and words; when last known,
    /// and whether it is being asked.
    front: Mutex<HashMap<u32, (Option<Instant>, Option<(u64, Vec<String>)>, bool)>>,
    folder: Mutex<Folder>,
}

/// How often what is in front of a shell is asked again (a hop begun or
/// ended), while it is looked at.
const FRONT_EVERY: Duration = Duration::from_millis(1500);

impl Far {
    /// A jot machine's terminal: its host as config.toml has it.
    pub fn machine(host: &str) -> Arc<Far> {
        static M: OnceLock<Mutex<HashMap<String, Arc<Far>>>> = OnceLock::new();
        let mut m = M.get_or_init(|| Mutex::new(HashMap::new())).lock().unwrap_or_else(|e| e.into_inner());
        if let Some(existing) = m.get(host) {
            return existing.clone();
        }
        let (line, who) = (OnceLock::new(), OnceLock::new());
        let _ = line.set(Some(Line::get(host, Vec::new(), None)));
        let _ = who.set((shown(host), Some(host.to_string())));
        let far = Arc::new(Far { who, line, pgrp: 0, born: None, front: Mutex::new(HashMap::new()), folder: Mutex::new(Folder::default()) });
        m.insert(host.to_string(), far.clone());
        far
    }

    /// Somewhere jot cannot see into (ssh inside a jot machine's pane,
    /// mosh, a container): paths there are copied as written, nothing more.
    pub fn unsure(name: &str) -> Arc<Far> {
        let (line, who) = (OnceLock::new(), OnceLock::new());
        let _ = line.set(None);
        let _ = who.set((name.to_string(), None));
        Arc::new(Far { who, line, pgrp: 0, born: None, front: Mutex::new(HashMap::new()), folder: Mutex::new(Folder::default()) })
    }

    /// `ssh …` running in a pane here as process group `pgrp`: its command
    /// read from /proc on a thread of its own (in the browser /proc is the
    /// session's machine's, and far). Not known yet until it has been.
    pub fn login(pgrp: i32) -> Arc<Far> {
        let me = Arc::new(Far { who: OnceLock::new(), line: OnceLock::new(), pgrp, born: None, front: Mutex::new(HashMap::new()), folder: Mutex::new(Folder::default()) });
        let it = me.clone();
        let read = move || {
            let argv: Vec<String> = std::fs::read(format!("/proc/{pgrp}/cmdline")).unwrap_or_default().split(|b| *b == 0).filter(|a| !a.is_empty()).map(|a| String::from_utf8_lossy(a).into_owned()).collect();
            let parsed = parse_ssh(&argv);
            let name = parsed.as_ref().map(|(_, h)| shown(h)).unwrap_or_else(|| "ssh".into());
            let plain = parsed.as_ref().filter(|(o, _)| o.is_empty()).map(|(_, h)| h.clone());
            let _ = it.who.set((name, plain));
            let line = parsed.map(|(opts, host)| Line::get(&host, opts, std::fs::read_link(format!("/proc/{pgrp}/cwd")).ok()));
            let _ = it.line.set(line);
            crate::fsprobe::answered();
        };
        if std::thread::Builder::new().name("far-login".into()).spawn(read).is_err() {
            let _ = me.line.set(None);
        }
        me
    }

    /// As shown: the host, without its user ("ssh" until known).
    pub fn name(&self) -> String {
        self.who.get().map_or_else(|| "ssh".into(), |w| w.0.clone())
    }

    /// The host as ssh was given it, with no other option: to match one of
    /// jot's machines.
    pub fn plain_host(&self) -> Option<&str> {
        self.who.get().and_then(|w| w.1.as_deref())
    }

    /// Whether paths here are only copied: jot cannot look (an unsure
    /// place), or the machine did not answer.
    pub fn blind(&self) -> bool {
        match self.line.get() {
            Some(Some(l)) => l.down(),
            Some(None) => true,
            None => false,
        }
    }

    /// What `path` is there (absolute, or from ~): as last found, asked
    /// now when not known.
    pub fn meta(&self, path: &Path) -> Meta {
        let s = path.to_string_lossy();
        if !(s.starts_with('/') || s == "~" || s.starts_with("~/")) || s.contains('\n') {
            return Meta::Missing;
        }
        match self.line.get() {
            Some(Some(l)) => l.meta(&s),
            _ => Meta::Unknown,
        }
    }

    /// Whether jot cannot see into it at all (mosh, a container): a place,
    /// but not one with a machine to ask.
    pub fn unsure_place(&self) -> bool {
        matches!(self.line.get(), Some(None)) && self.pgrp <= 0 && self.born.is_none()
    }

    /// The shell there this login or hop reached, once found by its age.
    pub fn shell_pid(&self) -> Option<u32> {
        self.folder.lock().ok()?.pid
    }

    /// An ssh run on this machine, in shell `pid` there, to another (`argv`,
    /// as long running as `age` seconds): that one, reached through this
    /// one's: an ssh run there on to it, as the user's own was, with that
    /// machine's keys; its shell found by age as a login's.
    pub fn hop(&self, age: u64, argv: &[String]) -> Option<Arc<Far>> {
        let (opts, host) = parse_ssh(argv)?;
        let Some(Some(parent)) = self.line.get() else { return None };
        let name = shown(&host);
        let plain = opts.is_empty().then(|| host.clone());
        let (who, line) = (OnceLock::new(), OnceLock::new());
        let _ = who.set((name, plain));
        let _ = line.set(Some(Line::through(parent, &host, opts)));
        Some(Arc::new(Far { who, line, pgrp: 0, born: Some((age, Instant::now())), front: Mutex::new(HashMap::new()), folder: Mutex::new(Folder::default()) }))
    }

    /// What is in front of shell `pid` there, when it is an ssh on to
    /// another machine: its age and words, as last found; asked again now
    /// and then while it is wanted.
    pub fn front(self: &Arc<Self>, pid: u32) -> Option<(u64, Vec<String>)> {
        let Some(Some(line)) = self.line.get() else { return None };
        let (ask, out) = {
            let mut m = self.front.lock().ok()?;
            let e = m.entry(pid).or_insert((None, None, false));
            let ask = !e.2 && e.0.is_none_or(|t| t.elapsed() >= FRONT_EVERY);
            if ask {
                e.2 = true;
            }
            (ask, e.1.clone())
        };
        if ask {
            line.send(Ask::Front(self.clone(), pid));
        }
        out
    }

    fn front_answer(&self, pid: u32, said: Option<String>) {
        let Ok(mut m) = self.front.lock() else { return };
        let e = m.entry(pid).or_insert((None, None, false));
        e.2 = false;
        e.0 = Some(Instant::now());
        // (Not answered: as it was.)
        let Some(said) = said else { return };
        e.1 = said.split_once(' ').and_then(|(age, words)| {
            let words: Vec<String> = words.split('\x1f').filter(|w| !w.is_empty()).map(String::from).collect();
            Some((age.trim().parse().ok()?, words)).filter(|(_, w)| !w.is_empty())
        });
    }

    /// How long its ssh has run, in seconds: here, from /proc; a hop's,
    /// from what its machine said.
    fn age(&self) -> Option<u64> {
        if let Some((age, at)) = self.born {
            return Some(age + at.elapsed().as_secs());
        }
        let stat = std::fs::read_to_string(format!("/proc/{}/stat", self.pgrp)).ok()?;
        let start: u64 = stat.rsplit_once(')')?.1.split_whitespace().nth(19)?.parse().ok()?;
        let up: f64 = std::fs::read_to_string("/proc/uptime").ok()?.split_whitespace().next()?.parse().ok()?;
        Some((up - start as f64 / 100.0).max(0.0) as u64)
    }

    fn cwd_answer(&self, pid: Option<u32>, path: Option<String>) {
        let Ok(mut f) = self.folder.lock() else { return };
        f.asking = pid.is_some() && path.is_none() && f.pid.is_none();
        match (pid, path) {
            (Some(p), Some(path)) => {
                f.pid = Some(p);
                f.path = Some(PathBuf::from(path));
                f.at = Some(Instant::now());
                f.asking = false;
            }
            (Some(p), None) if f.pid.is_none() => f.pid = Some(p),
            (Some(_), None) => {
                // Its shell gone, or something else in front: not known.
                f.path = None;
                f.at = Some(Instant::now());
                f.asking = false;
            }
            (None, _) => {
                f.tries += 1;
                f.at = Some(Instant::now());
                f.asking = false;
            }
        }
    }

    /// A login's folder there, as last found by its shell; asked again
    /// now and then while it is wanted. None until known.
    pub fn cwd(self: &Arc<Self>) -> Option<PathBuf> {
        if self.pgrp <= 0 && self.born.is_none() {
            return None;
        }
        let Some(Some(line)) = self.line.get() else { return None };
        let (ask, path) = {
            let mut f = self.folder.lock().ok()?;
            let due = !f.asking && f.at.is_none_or(|t| t.elapsed() >= CWD_EVERY);
            let ask = if due {
                match f.pid {
                    Some(pid) => {
                        f.asking = true;
                        Some(Ask::Folder(self.clone(), pid))
                    }
                    None if f.tries < 3 => {
                        f.asking = true;
                        Some(Ask::Shell(self.clone()))
                    }
                    None => None,
                }
            } else {
                None
            };
            (ask, f.path.clone())
        };
        if let Some(a) = ask {
            line.send(a);
        }
        path
    }
}

/// A host as shown: without its user.
fn shown(host: &str) -> String {
    host.rsplit('@').next().unwrap_or(host).to_string()
}

/// An ssh command line (as /proc has it): the options kept for reaching
/// the same machine the same way, and the host. None when it is not a
/// login to one (ssh -G, -O, -V), or not ssh at all.
pub fn parse_ssh(argv: &[String]) -> Option<(Vec<String>, String)> {
    // (A script named ssh runs as `sh …/ssh host`.)
    let at = argv.iter().position(|a| a.rsplit('/').next() == Some("ssh"))?;
    const WITH_ARG: &str = "BbcDEeFIiJLlmOoPpQRSWw";
    const KEEP: &str = "46CFiJlopcmS";
    let mut opts = Vec::new();
    let mut host = None;
    let mut i = at + 1;
    while i < argv.len() {
        let a = &argv[i];
        if a == "--" {
            if host.is_none() {
                host = argv.get(i + 1).cloned();
            }
            break;
        }
        if let Some(flags) = a.strip_prefix('-').filter(|f| !f.is_empty()) {
            let chars: Vec<char> = flags.chars().collect();
            let mut j = 0;
            while j < chars.len() {
                let c = chars[j];
                if matches!(c, 'G' | 'O' | 'V' | 'Q' | 'W' | 'N') {
                    return None;
                }
                if WITH_ARG.contains(c) {
                    let rest: String = chars[j + 1..].iter().collect();
                    let value = if rest.is_empty() {
                        i += 1;
                        argv.get(i)?.clone()
                    } else {
                        rest
                    };
                    if KEEP.contains(c) {
                        opts.push(format!("-{c}"));
                        opts.push(value);
                    }
                    break;
                }
                if KEEP.contains(c) {
                    opts.push(format!("-{c}"));
                }
                j += 1;
            }
            i += 1;
            continue;
        }
        match host {
            None => host = Some(a.clone()),
            // After the host, the command to run there: still there.
            Some(_) => break,
        }
        i += 1;
    }
    let host = host.filter(|h| !h.is_empty() && !h.starts_with('-'))?;
    Some((opts, host))
}

/// The folder an OSC 7 report names (`file://host/path`), when it is
/// another machine's: not this one's own shell's.
pub fn reported_folder(pwd: &str) -> Option<PathBuf> {
    let rest = pwd.strip_prefix("file://")?;
    let (host, path) = rest.split_at(rest.find('/')?);
    if host.is_empty() || is_this_machine(host) {
        return None;
    }
    Some(PathBuf::from(decode(path)))
}

/// The folder a title says, as many Linux shells set it (`me@skyfall: ~/x`),
/// when it is another machine's.
pub fn titled_folder(title: &str) -> Option<PathBuf> {
    let (who, rest) = title.split_once(':')?;
    let (_, host) = who.split_once('@')?;
    if host.contains(char::is_whitespace) || host.is_empty() || is_this_machine(host) {
        return None;
    }
    let path = rest.trim();
    if path.contains('…') || !(path.starts_with('/') || path == "~" || path.starts_with("~/")) {
        return None;
    }
    Some(PathBuf::from(path))
}

fn is_this_machine(host: &str) -> bool {
    fn first(h: &str) -> &str {
        h.split('.').next().unwrap_or(h)
    }
    let me = first(crate::mux::hostname());
    host == "localhost" || (!me.is_empty() && first(host).eq_ignore_ascii_case(me))
}

fn decode(s: &str) -> String {
    let b = s.as_bytes();
    if !b.contains(&b'%') {
        return s.to_string();
    }
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn an_ssh_line_gives_its_host_and_the_options_that_reach_it() {
        assert_eq!(parse_ssh(&v("ssh skyfall")), Some((vec![], "skyfall".into())));
        assert_eq!(parse_ssh(&v("/usr/bin/ssh -p 2222 -i key me@box")), Some((v("-p 2222 -i key"), "me@box".into())));
        assert_eq!(parse_ssh(&v("ssh -tt -p2222 -L 8080:x:80 box htop")), Some((v("-p 2222"), "box".into())));
        assert_eq!(parse_ssh(&v("ssh -J jump -o User=x box")), Some((v("-J jump -o User=x"), "box".into())));
        assert_eq!(parse_ssh(&v("ssh -vA box")), Some((vec![], "box".into())));
        assert_eq!(parse_ssh(&v("sh /tmp/bin/ssh fakehost")), Some((vec![], "fakehost".into())));
        assert_eq!(parse_ssh(&v("ssh -G box")), None);
        assert_eq!(parse_ssh(&v("ssh -O exit box")), None);
        assert_eq!(parse_ssh(&v("ssh")), None);
        assert_eq!(parse_ssh(&v("scp a b:")), None);
    }

    /// host1 → host2: host2 reached through host1's connection, its % for
    /// the ssh inside, its words quoted for sh; a hop of a hop, through
    /// both.
    #[test]
    fn a_hop_is_reached_through_the_machine_before_it() {
        let first = Far::machine("hop-test-host1");
        let two = first.hop(12, &v("ssh -l me host2")).unwrap();
        assert_eq!((two.name(), two.plain_host()), ("host2".to_string(), None));
        assert_eq!(two.age(), Some(12));
        let Some(Some(l2)) = two.line.get() else { panic!() };
        assert_eq!((l2.host.as_str(), l2.opts.clone(), l2.via.as_ref().unwrap().host.as_str()), ("host2", v("-l me"), "hop-test-host1"));
        let three = two.hop(3, &v("ssh host3")).unwrap();
        let Some(Some(l3)) = three.line.get() else { panic!() };
        assert_eq!(three.plain_host(), Some("host3"));
        // What hop-test-host1's login shell is given: on to host2, and from
        // there on to host3, the script last, each quoted for the shell
        // before it.
        let onward = Line::onward(&[l2, l3]);
        assert!(onward.starts_with("exec ssh -T -o BatchMode=yes -o ConnectTimeout=10 -o ForwardX11=no '-l' 'me' 'host2' 'exec ssh "), "{onward}");
        assert!(onward.contains("'\\''host3'\\''"), "{onward}");
        // As each machine's shell reads it, its last word is what the next
        // is given: two machines on, the script.
        let last_word = |cmd: &str| {
            let out = std::process::Command::new("sh").arg("-c").arg("eval \"set -- $1\"; eval \"printf %s \\\"\\${$#}\\\"\"").arg("sh").arg(cmd).output().unwrap();
            String::from_utf8(out.stdout).unwrap()
        };
        let at_host2 = last_word(&onward);
        assert!(at_host2.starts_with("exec ssh ") && at_host2.contains("'host3'"), "{at_host2}");
        assert_eq!(last_word(&at_host2), format!("exec sh -c '{SCRIPT}'"));
    }

    /// What the far side says of a shell's front: its age and words, split
    /// by \x1f; or nothing in front.
    #[test]
    fn what_is_in_front_of_a_shell_is_read() {
        let f = Far::machine("front-test-host");
        f.front_answer(7, Some("41 ssh\x1f-p\x1f2222\x1fbox".into()));
        assert_eq!(f.front.lock().unwrap().get(&7).unwrap().1, Some((41, v("ssh -p 2222 box"))));
        f.front_answer(7, Some("-".into()));
        assert_eq!(f.front.lock().unwrap().get(&7).unwrap().1, None);
    }

    #[test]
    fn a_folder_is_taken_only_from_another_machine() {
        let me = crate::mux::hostname().to_string();
        assert_eq!(reported_folder("file://skyfall-x9/home/j/My%20Docs"), Some(PathBuf::from("/home/j/My Docs")));
        assert_eq!(reported_folder(&format!("file://{me}/home/j")), None);
        assert_eq!(reported_folder("/home/j"), None);
        assert_eq!(titled_folder("j@skyfall-x9: ~/media"), Some(PathBuf::from("~/media")));
        assert_eq!(titled_folder(&format!("j@{me}: ~/media")), None);
        assert_eq!(titled_folder("vim notes.txt"), None);
        assert_eq!(titled_folder("j@skyfall-x9: …/deep/path"), None);
    }

    /// The other machine's side, run here by sh: what it says of paths.
    #[test]
    fn the_far_side_answers_a_line_for_a_line() {
        use std::process::{Command, Stdio};
        let mut c = Command::new("sh").arg("-c").arg(SCRIPT).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let home = std::env::var("HOME").unwrap();
        let mut i = c.stdin.take().unwrap();
        i.write_all(b"p /\np /proc/self/status\np /no/such/thing\np ~\np ~/\nw 1\nzzz\ns 999999999\n").unwrap();
        drop(i);
        let out = c.wait_with_output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        let got: Vec<&str> = text.lines().collect();
        assert_eq!(got[0], "jot-far");
        assert_eq!(&got[1..5], ["d", "f", "m", "d"], "{text}");
        assert_eq!(got[5], if std::path::Path::new(&home).is_dir() { "d" } else { "m" });
        assert_eq!(got.len(), 9, "{text}");
        assert_eq!(got[7], "-");
        assert_eq!(got[8], "-");
    }
}
