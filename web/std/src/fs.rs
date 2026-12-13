//! std's files, those read and written whole in one question rather than
//! the five std makes of it: the link may be a slow one.

pub use std::fs::*;

use crate::link::ask;
use jot_web_wire as wire;
use std::io;
use std::path::Path;

pub fn read(path: impl AsRef<Path>) -> io::Result<Vec<u8>> {
    let p = path.as_ref().to_string_lossy().into_owned();
    ask(wire::READ, |o| {
        o.bytes(p.as_bytes());
    })
}

pub fn read_to_string(path: impl AsRef<Path>) -> io::Result<String> {
    String::from_utf8(read(path)?).map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "stream did not contain valid UTF-8"))
}

pub fn write(path: impl AsRef<Path>, bytes: impl AsRef<[u8]>) -> io::Result<()> {
    let p = path.as_ref().to_string_lossy().into_owned();
    ask(wire::WRITE, |o| {
        o.bytes(p.as_bytes()).bytes(bytes.as_ref());
    })
    .map(|_| ())
}
