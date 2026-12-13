//! arboard, for jot in a browser: the browser's clipboard, asked of the
//! page. What is selected (X11's other one) the browser has none of: it is
//! kept here.

use jot_web_std::link::{ask_page, page, quoted};
use std::time::Duration;

#[derive(Debug)]
pub struct Error;
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the browser gave no clipboard")
    }
}
impl std::error::Error for Error {}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LinuxClipboardKind {
    Clipboard,
    Primary,
}

#[derive(Default)]
pub struct Clipboard {
    selected: Option<String>,
}

impl Clipboard {
    pub fn new() -> Result<Clipboard, Error> {
        Ok(Clipboard::default())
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
        let t = t.into();
        match self.1 {
            LinuxClipboardKind::Primary => self.0.selected = Some(t),
            LinuxClipboardKind::Clipboard => page(&format!("{{\"copy\":{}}}", quoted(&t))),
        }
        Ok(())
    }
}
impl Get<'_> {
    pub fn text(self) -> Result<String, Error> {
        match self.1 {
            LinuxClipboardKind::Primary => self.0.selected.clone().ok_or(Error),
            LinuxClipboardKind::Clipboard => {
                let b = ask_page("{\"paste\":1}", Duration::from_secs(20)).ok_or(Error)?;
                match b.split_first() {
                    Some((1, t)) => Ok(String::from_utf8_lossy(t).into_owned()),
                    _ => Err(Error),
                }
            }
        }
    }
}
