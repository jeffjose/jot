//! arboard, for jot on Android: what of it jot uses, kept in memory for
//! now. Android's own clipboard (through Java) comes later.

use std::sync::Mutex;

#[derive(Debug)]
pub struct Error;
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("no clipboard yet")
    }
}
impl std::error::Error for Error {}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LinuxClipboardKind {
    Clipboard,
    Primary,
}

static HELD: Mutex<[Option<String>; 2]> = Mutex::new([None, None]);

fn slot(kind: LinuxClipboardKind) -> usize {
    match kind {
        LinuxClipboardKind::Clipboard => 0,
        LinuxClipboardKind::Primary => 1,
    }
}

#[derive(Default)]
pub struct Clipboard;

impl Clipboard {
    pub fn new() -> Result<Clipboard, Error> {
        Ok(Clipboard)
    }
    pub fn set(&mut self) -> Set<'_> {
        Set(self, LinuxClipboardKind::Clipboard)
    }
    pub fn get(&mut self) -> Get<'_> {
        Get(self, LinuxClipboardKind::Clipboard)
    }
    pub fn set_text(&mut self, t: impl Into<String>) -> Result<(), Error> {
        self.set().text(t.into())
    }
    pub fn get_text(&mut self) -> Result<String, Error> {
        self.get().text()
    }
}

pub struct Set<'a>(&'a mut Clipboard, LinuxClipboardKind);
pub struct Get<'a>(&'a mut Clipboard, LinuxClipboardKind);

pub trait SetExtLinux {
    fn clipboard(self, kind: LinuxClipboardKind) -> Self;
}
impl SetExtLinux for Set<'_> {
    fn clipboard(self, kind: LinuxClipboardKind) -> Self {
        Set(self.0, kind)
    }
}
pub trait GetExtLinux {
    fn clipboard(self, kind: LinuxClipboardKind) -> Self;
}
impl GetExtLinux for Get<'_> {
    fn clipboard(self, kind: LinuxClipboardKind) -> Self {
        Get(self.0, kind)
    }
}

impl Set<'_> {
    pub fn text(self, t: impl Into<String>) -> Result<(), Error> {
        HELD.lock().map_err(|_| Error)?[slot(self.1)] = Some(t.into());
        Ok(())
    }
    pub fn file_list(self, files: &[impl AsRef<std::path::Path>]) -> Result<(), Error> {
        let t = files.iter().map(|f| f.as_ref().display().to_string()).collect::<Vec<_>>().join("\n");
        self.text(t)
    }
}
impl Get<'_> {
    pub fn text(self) -> Result<String, Error> {
        HELD.lock().map_err(|_| Error)?[slot(self.1)].clone().ok_or(Error)
    }
}
