//! Processes, run on the session's machine.

pub use std::process::{abort, exit, ExitCode};

use crate::link::{self, ask, tell};
use jot_web_wire::{self as wire, In};
use std::ffi::OsStr;
use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::mpsc::Receiver;

/// A number for this jot, for its files' names: no process's (Linux's stop
/// at 2^22), so that nothing is taken for it.
pub fn id() -> u32 {
    static ID: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *ID.get_or_init(|| {
        use std::hash::{BuildHasher, Hasher};
        1 << 30 | (std::hash::RandomState::new().build_hasher().finish() as u32 >> 2)
    })
}

enum Io {
    Null,
    Pipe,
    Inherit,
    File(std::fs::File),
}

pub struct Stdio(Io);

impl Stdio {
    pub fn null() -> Stdio {
        Stdio(Io::Null)
    }
    pub fn piped() -> Stdio {
        Stdio(Io::Pipe)
    }
    pub fn inherit() -> Stdio {
        Stdio(Io::Inherit)
    }
}

impl From<std::fs::File> for Stdio {
    fn from(f: std::fs::File) -> Stdio {
        Stdio(Io::File(f))
    }
}

pub struct Command {
    program: String,
    args: Vec<String>,
    clear: bool,
    env: Vec<(String, Option<String>)>,
    cwd: String,
    io: [Option<Stdio>; 3],
    apart: bool,
}

fn s(v: impl AsRef<OsStr>) -> String {
    v.as_ref().to_string_lossy().into_owned()
}

impl Command {
    pub fn new(program: impl AsRef<OsStr>) -> Command {
        Command { program: s(program), args: Vec::new(), clear: false, env: Vec::new(), cwd: String::new(), io: [None, None, None], apart: false }
    }
    pub fn arg(&mut self, a: impl AsRef<OsStr>) -> &mut Self {
        self.args.push(s(a));
        self
    }
    pub fn args<I: IntoIterator<Item = A>, A: AsRef<OsStr>>(&mut self, a: I) -> &mut Self {
        self.args.extend(a.into_iter().map(s));
        self
    }
    pub fn env(&mut self, k: impl AsRef<OsStr>, v: impl AsRef<OsStr>) -> &mut Self {
        self.env.push((s(k), Some(s(v))));
        self
    }
    pub fn envs<I: IntoIterator<Item = (K, V)>, K: AsRef<OsStr>, V: AsRef<OsStr>>(&mut self, e: I) -> &mut Self {
        for (k, v) in e {
            self.env(k, v);
        }
        self
    }
    pub fn env_remove(&mut self, k: impl AsRef<OsStr>) -> &mut Self {
        self.env.push((s(k), None));
        self
    }
    pub fn env_clear(&mut self) -> &mut Self {
        self.clear = true;
        self.env.clear();
        self
    }
    pub fn current_dir(&mut self, d: impl AsRef<Path>) -> &mut Self {
        self.cwd = s(d.as_ref());
        self
    }
    pub fn stdin(&mut self, v: impl Into<Stdio>) -> &mut Self {
        self.io[0] = Some(v.into());
        self
    }
    pub fn stdout(&mut self, v: impl Into<Stdio>) -> &mut Self {
        self.io[1] = Some(v.into());
        self
    }
    pub fn stderr(&mut self, v: impl Into<Stdio>) -> &mut Self {
        self.io[2] = Some(v.into());
        self
    }
    pub(crate) fn apart(&mut self) -> &mut Self {
        self.apart = true;
        self
    }
    pub fn get_program(&self) -> &OsStr {
        OsStr::new(&self.program)
    }

    fn start(&mut self, pipe: bool) -> io::Result<Child> {
        let mut kinds = Vec::new();
        for (i, io) in self.io.iter().enumerate() {
            kinds.push(match io {
                Some(Stdio(Io::Null)) => (wire::IO_NULL, 0),
                Some(Stdio(Io::Pipe)) => (wire::IO_PIPE, 0),
                Some(Stdio(Io::Inherit)) => (wire::IO_INHERIT, 0),
                Some(Stdio(Io::File(f))) => {
                    use std::os::wasi::io::AsRawFd;
                    (wire::IO_FILE, crate::wasi::handle(f.as_raw_fd() as u32).ok_or(io::ErrorKind::InvalidInput)?)
                }
                None if pipe && i > 0 => (wire::IO_PIPE, 0),
                None => (if pipe { wire::IO_NULL } else { wire::IO_INHERIT }, 0),
            });
        }
        let (out, out_rx) = link::stream();
        let (err, err_rx) = link::stream();
        let told = ask(wire::SPAWN, |o| {
            o.bytes(self.program.as_bytes()).u32(self.args.len() as u32);
            for a in &self.args {
                o.bytes(a.as_bytes());
            }
            o.u8(self.clear as u8).u32(self.env.len() as u32);
            for (k, v) in &self.env {
                o.bytes(k.as_bytes()).u8(v.is_some() as u8).bytes(v.as_deref().unwrap_or("").as_bytes());
            }
            o.bytes(self.cwd.as_bytes());
            for (k, h) in &kinds {
                o.u8(*k).u32(*h);
            }
            o.u8(self.apart as u8).u32(out).u32(err);
        });
        for (i, id) in [(1, out), (2, err)] {
            if kinds[i].0 != wire::IO_PIPE || told.is_err() {
                link::end_stream(id);
            }
        }
        let told = told?;
        let mut i = In(&told);
        let (Some(child), Some(pid)) = (i.u32(), i.u32()) else { return Err(io::ErrorKind::InvalidData.into()) };
        let piped = |i: usize| kinds[i].0 == wire::IO_PIPE;
        Ok(Child {
            child,
            pid,
            ended: None,
            stdin: piped(0).then_some(ChildStdin(child)),
            stdout: piped(1).then(|| ChildStdout(Pipe { id: out, rx: std::sync::Mutex::new(out_rx), had: Vec::new(), at: 0 })),
            stderr: piped(2).then(|| ChildStderr(Pipe { id: err, rx: std::sync::Mutex::new(err_rx), had: Vec::new(), at: 0 })),
        })
    }

    pub fn spawn(&mut self) -> io::Result<Child> {
        self.start(false)
    }
    pub fn status(&mut self) -> io::Result<ExitStatus> {
        self.start(false)?.wait()
    }
    pub fn output(&mut self) -> io::Result<Output> {
        self.start(true)?.wait_with_output()
    }
}

struct Pipe {
    id: u32,
    rx: std::sync::Mutex<Receiver<Vec<u8>>>,
    had: Vec<u8>,
    at: usize,
}

impl Drop for Pipe {
    fn drop(&mut self) {
        link::end_stream(self.id);
    }
}

impl Read for Pipe {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        while self.at == self.had.len() {
            match self.rx.get_mut().unwrap().recv() {
                Ok(v) => (self.had, self.at) = (v, 0),
                Err(_) => return Ok(0),
            }
        }
        let n = b.len().min(self.had.len() - self.at);
        b[..n].copy_from_slice(&self.had[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

pub struct ChildStdout(Pipe);
pub struct ChildStderr(Pipe);
pub struct ChildStdin(u32);

impl Read for ChildStdout {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        self.0.read(b)
    }
}
impl Read for ChildStderr {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        self.0.read(b)
    }
}
impl Write for ChildStdin {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        tell(wire::STDIN, |o| {
            o.u32(self.0).bytes(b);
        });
        Ok(b.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
impl Drop for ChildStdin {
    fn drop(&mut self) {
        tell(wire::STDIN_END, |o| {
            o.u32(self.0);
        });
    }
}

pub struct Child {
    child: u32,
    pid: u32,
    ended: Option<ExitStatus>,
    pub stdin: Option<ChildStdin>,
    pub stdout: Option<ChildStdout>,
    pub stderr: Option<ChildStderr>,
}

impl Drop for Child {
    fn drop(&mut self) {
        tell(wire::FORGET, |o| {
            o.u32(self.child);
        });
    }
}

impl Child {
    pub fn id(&self) -> u32 {
        self.pid
    }
    pub fn kill(&mut self) -> io::Result<()> {
        ask(wire::KILL_CHILD, |o| {
            o.u32(self.child).i32(9);
        })
        .map(|_| ())
    }
    pub fn wait(&mut self) -> io::Result<ExitStatus> {
        drop(self.stdin.take());
        if let Some(s) = self.ended {
            return Ok(s);
        }
        let b = ask(wire::WAIT, |o| {
            o.u32(self.child);
        })?;
        let s = ExitStatus(In(&b).i32().unwrap_or(0));
        self.ended = Some(s);
        Ok(s)
    }
    pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        if self.ended.is_none() {
            let b = ask(wire::TRY_WAIT, |o| {
                o.u32(self.child);
            })?;
            let mut i = In(&b);
            if i.u8() == Some(1) {
                self.ended = i.i32().map(ExitStatus);
            }
        }
        Ok(self.ended)
    }
    pub fn wait_with_output(mut self) -> io::Result<Output> {
        drop(self.stdin.take());
        let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
        // One after the other: what comes meanwhile is kept by the link.
        if let Some(mut o) = self.stdout.take() {
            o.read_to_end(&mut stdout)?;
        }
        if let Some(mut e) = self.stderr.take() {
            e.read_to_end(&mut stderr)?;
        }
        Ok(Output { status: self.wait()?, stdout, stderr })
    }
}

#[derive(Debug, Clone)]
pub struct Output {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// As wait(2) has it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ExitStatus(i32);

impl ExitStatus {
    pub fn success(&self) -> bool {
        self.0 == 0
    }
    pub fn code(&self) -> Option<i32> {
        (self.0 & 0x7f == 0).then_some((self.0 >> 8) & 0xff)
    }
}

impl std::fmt::Display for ExitStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.code() {
            Some(c) => write!(f, "exit status: {c}"),
            None => write!(f, "signal: {}", self.0 & 0x7f),
        }
    }
}

