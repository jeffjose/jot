//! libc, for jot in a browser: wasi's, and the calls of Linux's that jot
//! makes besides, answered for the session's machine where they can be.
//! Times are told where the browser is, not where the machine is.
#![allow(non_camel_case_types, non_upper_case_globals, clippy::missing_safety_doc)]

pub use libc::*;

use jot_web_std::{env, link};

pub type pid_t = i32;
pub type sighandler_t = usize;
pub type socklen_t = u32;
pub const SIGHUP: c_int = 1;
pub const SIGINT: c_int = 2;
pub const SIGKILL: c_int = 9;
pub const SIGTERM: c_int = 15;
pub const SOL_SOCKET: c_int = 1;
pub const SO_SNDBUF: c_int = 7;
pub const SO_RCVBUF: c_int = 8;
pub const SO_PEERCRED: c_int = 17;
pub const _SC_CLK_TCK: c_int = 2;
pub const _SC_NPROCESSORS_ONLN: c_int = 84;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ucred {
    pub pid: pid_t,
    pub uid: u32,
    pub gid: u32,
}

fn number(name: &str, or: i64) -> i64 {
    env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(or)
}

pub unsafe fn getuid() -> u32 {
    number("JOT_WEB_UID", 0) as u32
}
pub unsafe fn sysconf(what: c_int) -> c_long {
    match what {
        _SC_CLK_TCK => 100,
        _SC_NPROCESSORS_ONLN => number("JOT_WEB_CPUS", 1) as c_long,
        _ => -1,
    }
}
/// The machine's name.
pub unsafe fn gethostname(to: *mut c_char, n: usize) -> c_int {
    let name = env::var("JOT_WEB_HOST").unwrap_or_default();
    let k = name.len().min(n.saturating_sub(1));
    std::ptr::copy_nonoverlapping(name.as_ptr(), to as *mut u8, k);
    *to.add(k) = 0;
    0
}
pub unsafe fn kill(pid: pid_t, signal: c_int) -> c_int {
    let r = link::ask(36, |o| {
        o.i32(pid).i32(signal);
    });
    if r.is_ok() { 0 } else { -1 }
}
pub unsafe fn setsid() -> pid_t {
    -1
}
pub unsafe fn signal(_: c_int, _: sighandler_t) -> sighandler_t {
    0
}
pub unsafe fn isatty(_: c_int) -> c_int {
    0
}
/// Another jot in this one's place (jot restart --all): the page, loaded anew.
pub unsafe fn execv(_: *const c_char, _: *const *const c_char) -> c_int {
    link::page("{\"reload\":1}");
    -1
}
pub unsafe fn setsockopt(_: c_int, _: c_int, _: c_int, _: *const c_void, _: socklen_t) -> c_int {
    -1
}
pub unsafe fn getsockopt(_: c_int, _: c_int, _: c_int, _: *mut c_void, _: *mut socklen_t) -> c_int {
    -1
}
/// The time where the browser is: wasi has no zones.
pub unsafe fn localtime_r(t: *const time_t, out: *mut tm) -> *mut tm {
    let here = *t + link::zone(*t as i64) as time_t;
    libc::gmtime_r(&here, out)
}
/// The time now, in seconds. (wasi's time is called through a pointer its
/// type does not say may be null.)
pub unsafe fn time(to: *mut time_t) -> time_t {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()) as time_t;
    if !to.is_null() {
        *to = now;
    }
    now
}
