//! The TCP ports a pane's programs listen on ("9 · Ports and progress in
//! the header" on the "jot: ideas from Rex" canvas): a dev server's :5173
//! said in its header, a click opening it. Looked for every two seconds,
//! for this machine's panes that are running something, in /proc: the
//! listening sockets, and the processes under each pane's shell that hold
//! them.

use super::*;
use std::collections::{HashMap, HashSet};

/// How often the ports are looked for.
pub(super) const PORTS_EVERY: Duration = Duration::from_secs(2);

/// The TCP sockets listening here, by inode: their ports.
fn listening() -> HashMap<u64, u16> {
    let mut out = HashMap::new();
    for file in ["/proc/net/tcp", "/proc/net/tcp6"] {
        let Ok(text) = std::fs::read_to_string(file) else { continue };
        out.extend(text.lines().skip(1).filter_map(listen_line));
    }
    out
}

/// One line of /proc/net/tcp: its inode and port, if it listens.
/// Zero-allocation iterator scan (sl, local_address, rem_address, st, ..., inode).
fn listen_line(line: &str) -> Option<(u64, u16)> {
    let mut f = line.split_whitespace();
    let _sl = f.next()?;
    let local = f.next()?;
    let _rem = f.next()?;
    let st = f.next()?;
    if st != "0A" {
        return None;
    }
    let port = u16::from_str_radix(local.rsplit(':').next()?, 16).ok()?;
    // Fields 4..=8 are tx:rx, tr:tm, retrnsmt, uid, timeout; field 9 is inode.
    let inode: u64 = f.nth(5)?.parse().ok()?;
    (inode != 0).then_some((inode, port))
}

/// A process and every one under it.
fn family(pid: i32) -> Vec<i32> {
    let mut all = vec![pid];
    let mut seen = HashSet::with_capacity(16);
    seen.insert(pid);
    let mut i = 0;
    while i < all.len() && all.len() < 512 {
        let p = all[i];
        if let Ok(tasks) = std::fs::read_dir(format!("/proc/{p}/task")) {
            for t in tasks.flatten() {
                if let Ok(kids) = std::fs::read_to_string(t.path().join("children")) {
                    for k in kids.split_whitespace().filter_map(|k| k.parse::<i32>().ok()) {
                        if seen.insert(k) {
                            all.push(k);
                        }
                    }
                }
            }
        }
        i += 1;
    }
    all
}

/// The ports the processes under `pid` listen on, lowest first.
fn ports_of(pid: i32, listening: &HashMap<u64, u16>) -> Vec<u16> {
    if listening.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for p in family(pid) {
        let Ok(fds) = std::fs::read_dir(format!("/proc/{p}/fd")) else { continue };
        for fd in fds.flatten() {
            let Ok(link) = std::fs::read_link(fd.path()) else { continue };
            let link = link.to_string_lossy();
            if let Some(inode) = link.strip_prefix("socket:[").and_then(|s| s.strip_suffix(']')).and_then(|s| s.parse::<u64>().ok()) {
                if let Some(port) = listening.get(&inode) {
                    out.push(*port);
                }
            }
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

impl App {
    /// Starts a non-blocking background scan of listening TCP ports for busy
    /// local panes so `/proc` traversal never stalls the UI thread.
    pub(super) fn scan_ports(&mut self) {
        self.ports_at = Instant::now();
        if self.ports_rx.is_some() {
            return;
        }
        let busy: Vec<(PaneId, i32)> = self.panes.iter().filter(|(_, p)| p.pty.machine == 0 && p.pty.pid > 0 && p.pty.busy()).map(|(id, p)| (*id, p.pty.pid)).collect();
        if busy.is_empty() {
            let mut changed = false;
            for p in self.panes.values_mut() {
                if !p.ports.is_empty() {
                    p.ports.clear();
                    p.full = true;
                    changed = true;
                }
            }
            if changed {
                self.redraw();
            }
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let proxy = self.proxy.clone();
        self.ports_rx = Some(rx);
        let _ = std::thread::Builder::new().name("ports-scan".into()).spawn(move || {
            let listening = listening();
            let results: Vec<(PaneId, Vec<u16>)> = busy.into_iter().map(|(id, pid)| (id, ports_of(pid, &listening))).collect();
            let _ = tx.send(results);
            let _ = proxy.send_event(());
        });
    }

    /// Applies completed background port scan results without blocking.
    pub(super) fn poll_ports(&mut self) {
        let Some(rx) = &self.ports_rx else { return };
        match rx.try_recv() {
            Ok(results) => {
                self.ports_rx = None;
                let mut changed = false;
                for (id, p) in self.panes.iter_mut() {
                    let now = results.iter().find(|(b, _)| b == id).map(|(_, ports)| ports.clone()).unwrap_or_default();
                    if now != p.ports {
                        p.ports = now;
                        p.full = true;
                        changed = true;
                    }
                }
                if changed {
                    self.redraw();
                }
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.ports_rx = None;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
        }
    }

    /// A port's chip clicked: the page it serves, in the browser.
    pub(super) fn open_port(&self, port: u16) {
        let url = format!("http://localhost:{port}/");
        let _ = std::process::Command::new("xdg-open").arg(&url).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn();
    }
}

#[cfg(test)]
mod tests {
    use super::listen_line;

    #[test]
    fn a_listening_socket_is_read_from_proc_net_tcp() {
        // 127.0.0.1:5173 listening, inode 123456; one connected, not.
        let listen = "   0: 0100007F:1435 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 123456 1 0000000000000000 100 0 0 10 0";
        let connected = "   1: 0100007F:1435 0100007F:D2E4 01 00000000:00000000 00:00000000 00000000  1000        0 123457 1 0000000000000000 20 4 30 10 -1";
        assert_eq!(listen_line(listen), Some((123456, 5173)));
        assert_eq!(listen_line(connected), None);
        let v6 = "   2: 00000000000000000000000000000000:1F90 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 99 1 0000000000000000 100 0 0 10 0";
        assert_eq!(listen_line(v6), Some((99, 8080)));
    }
}
