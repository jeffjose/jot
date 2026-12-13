//! std, for jot in a browser (wasm32-wasip1-threads). jot's crate root
//! names this crate `std`, so jot's own code is the same in both: threads,
//! time, locks and paths are std's, as they are on that target; files go
//! through std's too, down to wasi.rs here; what that target has none of
//! (processes, Unix sockets) is here, under std's names. All of it is the
//! session's machine's, asked over the link (link.rs).

pub use std::*;

pub mod link;
pub use known::draws_here;
mod known;
mod wasi;

pub mod env;
pub mod fs;
pub mod net;
pub mod os;
pub mod process;
