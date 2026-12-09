//! The TCP ports a pane's programs listen on ("9 · Ports and progress in
//! the header" on the "jot: ideas from Rex" canvas): a dev server's :5173
//! said in its header, a click opening it. Looked for every two seconds,
//! for this machine's panes that are running something, in /proc: the
//! listening sockets, and the processes under each pane's shell that hold
//! them.

use super::*;
use std::collections::HashMap;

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
fn listen_line(line: &str) -> Option<(u64, u16)> {
    let f: Vec<&str> = line.split_whitespace().collect();
    // sl local_address rem_address st tx:rx tr:tm retrnsmt uid timeout inode
    if f.get(3) != Some(&"0A") {
        return None;
    }
    let port = u16::from_str_radix(f.get(1)?.rsplit(':').next()?, 16).ok()?;
    let inode: u64 = f.get(9)?.parse().ok()?;
    (inode != 0).then_some((inode, port))
}

/// A process and every one under it.
fn family(pid: i32) -> Vec<i32> {
    let mut all = vec![pid];
    let mut i = 0;
    while i < all.len() && all.len() < 512 {
        let p = all[i];
        if let Ok(tasks) = std::fs::read_dir(format!("/proc/{p}/task")) {
            for t in tasks.flatten() {
                let kids = std::fs::read_to_string(t.path().join("children")).unwrap_or_default();
                all.extend(kids.split_whitespace().filter_map(|k| k.parse::<i32>().ok()).filter(|k| !all.contains(k)).collect::<Vec<_>>());
            }
        }
        i += 1;
    }
    all
}

/// The ports the processes under `pid` listen on, lowest first.
fn ports_of(pid: i32, listening: &HashMap<u64, u16>) -> Vec<u16> {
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
    /// The ports this machine's busy panes listen on, looked for again;
    /// a header drawn again where they changed.
    pub(super) fn scan_ports(&mut self) {
        self.ports_at = Instant::now();
        let busy: Vec<(PaneId, i32)> = self.panes.iter().filter(|(_, p)| p.pty.machine == 0 && p.pty.pid > 0 && p.pty.busy()).map(|(id, p)| (*id, p.pty.pid)).collect();
        let listening = if busy.is_empty() { HashMap::new() } else { listening() };
        let mut changed = false;
        for (id, p) in self.panes.iter_mut() {
            let now = busy.iter().find(|(b, _)| b == id).map(|(_, pid)| ports_of(*pid, &listening)).unwrap_or_default();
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
