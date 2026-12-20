//! server.rs, in a browser: the session is the one the page came from.

use std::io;
use std::path::Path;

pub fn run(_: &Path, _: Option<&Path>, _: bool, _: bool) {}

pub fn launch(_: &Path) -> io::Result<()> {
    Err(io::Error::other("the session has ended"))
}

/// A terminal's name for good, as the session makes them (server.rs), for a
/// workspace always open: of the time, a page having no randomness here.
pub fn new_key() -> String {
    use std::hash::{Hash, Hasher};
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64);
    let mut h = std::hash::DefaultHasher::new();
    (t, N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)).hash(&mut h);
    format!("{:016x}", h.finish())
}
