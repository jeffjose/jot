//! The environment: the session's server's, as the page gave it at the
//! start (wasi's), with what std has no answer for here.

pub use std::env::*;

use std::ffi::{OsStr, OsString};
use std::io;
use std::path::PathBuf;

pub fn current_exe() -> io::Result<PathBuf> {
    var_os("JOT_WEB_EXE").map(PathBuf::from).ok_or_else(|| io::Error::other("not known"))
}

pub fn temp_dir() -> PathBuf {
    var_os("TMPDIR").map(PathBuf::from).unwrap_or_else(|| "/tmp".into())
}

pub fn split_paths<T: AsRef<OsStr> + ?Sized>(s: &T) -> std::vec::IntoIter<PathBuf> {
    s.as_ref().to_string_lossy().split(':').map(PathBuf::from).collect::<Vec<_>>().into_iter()
}

pub fn args_os() -> std::vec::IntoIter<OsString> {
    std::env::args_os().collect::<Vec<_>>().into_iter()
}

/// wasi's is "/", which is nobody's folder to start a shell in.
pub fn current_dir() -> io::Result<PathBuf> {
    var_os("HOME").map(PathBuf::from).ok_or_else(|| io::ErrorKind::NotFound.into())
}
