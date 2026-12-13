//! What std has on Linux: sockets by path, process groups, file numbers.

pub use std::os::raw;

pub mod fd {
    pub type RawFd = i32;
    pub trait AsRawFd {
        fn as_raw_fd(&self) -> RawFd;
    }
}

pub mod unix {
    pub mod net {
        use crate::link;
        use jot_web_wire as wire;
        use std::io::{self, Read, Write};
        use std::net::Shutdown;
        use std::path::Path;
        use std::sync::mpsc::{Receiver, RecvTimeoutError};
        use std::sync::{Arc, Mutex};
        use std::time::Duration;

        struct Inner {
            id: u32,
            rx: Mutex<(Receiver<Vec<u8>>, Vec<u8>, usize)>,
            wait: Mutex<Option<Duration>>,
        }

        impl Drop for Inner {
            fn drop(&mut self) {
                link::end_stream(self.id);
                link::tell(wire::SHUT, |o| {
                    o.u32(self.id);
                });
            }
        }

        /// A socket on the session's machine.
        pub struct UnixStream(Arc<Inner>);

        impl UnixStream {
            pub fn connect(path: impl AsRef<Path>) -> io::Result<UnixStream> {
                let p = path.as_ref().to_string_lossy().into_owned();
                let (id, rx) = link::stream();
                if let Err(e) = link::ask(wire::CONNECT, |o| {
                    o.bytes(p.as_bytes()).u32(id);
                }) {
                    link::end_stream(id);
                    return Err(e);
                }
                Ok(UnixStream(Arc::new(Inner { id, rx: Mutex::new((rx, Vec::new(), 0)), wait: Mutex::new(None) })))
            }
            pub fn try_clone(&self) -> io::Result<UnixStream> {
                Ok(UnixStream(self.0.clone()))
            }
            pub fn set_read_timeout(&self, d: Option<Duration>) -> io::Result<()> {
                *self.0.wait.lock().unwrap() = d;
                Ok(())
            }
            pub fn set_write_timeout(&self, _: Option<Duration>) -> io::Result<()> {
                Ok(())
            }
            pub fn shutdown(&self, _: Shutdown) -> io::Result<()> {
                link::tell(wire::SHUT, |o| {
                    o.u32(self.0.id);
                });
                Ok(())
            }
        }

        impl Read for &UnixStream {
            fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
                let wait = *self.0.wait.lock().unwrap();
                let mut g = self.0.rx.lock().unwrap();
                while g.2 == g.1.len() {
                    let next = match wait {
                        None => g.0.recv().map_err(|_| RecvTimeoutError::Disconnected),
                        Some(d) => g.0.recv_timeout(d),
                    };
                    match next {
                        Ok(v) => (g.1, g.2) = (v, 0),
                        Err(RecvTimeoutError::Disconnected) => return Ok(0),
                        Err(RecvTimeoutError::Timeout) => return Err(io::ErrorKind::WouldBlock.into()),
                    }
                }
                let n = b.len().min(g.1.len() - g.2);
                b[..n].copy_from_slice(&g.1[g.2..g.2 + n]);
                g.2 += n;
                Ok(n)
            }
        }
        impl Read for UnixStream {
            fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
                (&*self).read(b)
            }
        }
        impl Write for &UnixStream {
            fn write(&mut self, b: &[u8]) -> io::Result<usize> {
                link::tell(wire::SEND, |o| {
                    o.u32(self.0.id).bytes(b);
                });
                Ok(b.len())
            }
            /// In one message, as a key's frame is its head and its bytes.
            fn write_vectored(&mut self, v: &[io::IoSlice<'_>]) -> io::Result<usize> {
                let b: Vec<u8> = v.iter().flat_map(|s| s.iter().copied()).collect();
                self.write(&b)
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        impl Write for UnixStream {
            fn write(&mut self, b: &[u8]) -> io::Result<usize> {
                (&*self).write(b)
            }
            fn write_vectored(&mut self, v: &[io::IoSlice<'_>]) -> io::Result<usize> {
                (&*self).write_vectored(v)
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        impl crate::os::fd::AsRawFd for UnixStream {
            fn as_raw_fd(&self) -> i32 {
                -1
            }
        }

        /// None listens in a browser: the jot command reaches a window on
        /// the machine itself.
        pub struct UnixListener(std::convert::Infallible);

        impl UnixListener {
            pub fn bind(_: impl AsRef<Path>) -> io::Result<UnixListener> {
                Err(io::ErrorKind::Unsupported.into())
            }
            pub fn incoming(&self) -> std::iter::Empty<io::Result<UnixStream>> {
                std::iter::empty()
            }
        }
    }

    pub mod process {
        pub fn parent_id() -> u32 {
            1
        }

        pub trait CommandExt {
            fn process_group(&mut self, group: i32) -> &mut Self;
            /// What would be done in the child before its program: nothing
            /// is, but that it is in a group of its own (jot's uses of it
            /// are all to start it apart).
            ///
            /// # Safety
            /// As std's.
            unsafe fn pre_exec(&mut self, f: impl FnMut() -> std::io::Result<()> + Send + Sync + 'static) -> &mut Self;
            fn exec(&mut self) -> std::io::Error;
        }

        impl CommandExt for crate::process::Command {
            fn process_group(&mut self, _: i32) -> &mut Self {
                self.apart()
            }
            unsafe fn pre_exec(&mut self, _: impl FnMut() -> std::io::Result<()> + Send + Sync + 'static) -> &mut Self {
                self.apart()
            }
            fn exec(&mut self) -> std::io::Error {
                std::io::ErrorKind::Unsupported.into()
            }
        }
    }

    pub mod fs {
        /// A file's numbers.
        pub trait MetadataExt {
            fn ino(&self) -> u64;
            fn mtime(&self) -> i64;
        }

        impl MetadataExt for std::fs::Metadata {
            fn ino(&self) -> u64 {
                0
            }
            fn mtime(&self) -> i64 {
                self.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64)
            }
        }
    }
}
