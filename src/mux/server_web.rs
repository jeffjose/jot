//! server.rs, in a browser: the session is the one the page came from.

use std::io;
use std::path::Path;

pub fn run(_: &Path, _: Option<&Path>, _: bool, _: bool) {}

pub fn launch(_: &Path) -> io::Result<()> {
    Err(io::Error::other("the session has ended"))
}
