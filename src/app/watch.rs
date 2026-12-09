//! What a pane prints, watched as it comes: /tee writes it to a file as
//! well, from whenever it is asked, until stopped; /filter shows only the
//! lines of the running command with some text in them, until it ends.
//! Each is shown by a tag on the pane's caption, which a click stops.

use super::*;

/// A pane's output written to a file too, as plain text: by the session,
/// so that it goes on with no window. This is what the caption shows.
pub struct Tee {
    pub path: PathBuf,
    pub lines: usize,
    /// Not yet on: waiting for the next command to start.
    pub armed: bool,
}

/// A pane's command's lines, only those with `text` in them shown.
pub struct Filter {
    pub text: String,
    /// Not yet on: waiting for the next command to start.
    pub armed: bool,
    /// A line not ended yet, held until it is.
    partial: Vec<u8>,
    pub hidden: usize,
}

/// Where in `bytes` a shell mark starts, if it is there.
/// Anchored on the first byte (typically `0x1b`) for fast skipping.
fn mark(bytes: &[u8], which: &[u8]) -> Option<usize> {
    let first = *which.first()?;
    if bytes.len() < which.len() {
        return None;
    }
    let end = bytes.len() - which.len();
    let mut i = 0;
    while i <= end {
        let Some(rel) = bytes[i..=end].iter().position(|&b| b == first) else { return None };
        let at = i + rel;
        if &bytes[at..at + which.len()] == which {
            return Some(at);
        }
        i = at + 1;
    }
    None
}

/// Zero-alloc ASCII case-insensitive substring check (`needle_lower` must be
/// already ASCII-lowercased and non-empty).
#[inline]
fn contains_ascii_ci(haystack: &[u8], needle_lower: &[u8]) -> bool {
    let nlen = needle_lower.len();
    if nlen == 0 {
        return true;
    }
    if haystack.len() < nlen {
        return false;
    }
    let first = needle_lower[0];
    let first_is_alpha = first.is_ascii_lowercase();
    let end = haystack.len() - nlen;
    let mut i = 0;
    while i <= end {
        let b = haystack[i];
        let matched = if first_is_alpha { (b | 0x20) == first } else { b == first };
        if matched && haystack[i + 1..i + nlen].iter().zip(&needle_lower[1..]).all(|(&h, &n)| h.to_ascii_lowercase() == n) {
            return true;
        }
        i += 1;
    }
    false
}

/// Strips ANSI CSI/OSC escapes, `\r`, and `\x08` into `buf` without allocating.
fn plain_into(bytes: &[u8], buf: &mut String) {
    buf.clear();
    let text = String::from_utf8_lossy(bytes);
    let b = text.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c == 0x1b {
            i += 1;
            if i < b.len() {
                match b[i] {
                    b'[' => {
                        i += 1;
                        while i < b.len() {
                            let n = b[i];
                            i += 1;
                            if (b'@'..=b'~').contains(&n) {
                                break;
                            }
                        }
                    }
                    b']' => {
                        i += 1;
                        while i < b.len() {
                            let n = b[i];
                            i += 1;
                            if n == 0x07 || (n == 0x1b && b.get(i) == Some(&b'\\')) {
                                break;
                            }
                        }
                    }
                    _ => {
                        i += 1;
                    }
                }
            }
        } else if c == 0x08 {
            if !buf.ends_with('\n') {
                buf.pop();
            }
            i += 1;
        } else if c == b'\r' {
            i += 1;
        } else {
            // Copy contiguous run of plain bytes at once (UTF-8 safe since all
            // special bytes 0x1b, 0x08, 0x0d are < 0x80).
            let start = i;
            i += 1;
            while i < b.len() && b[i] != 0x1b && b[i] != 0x08 && b[i] != b'\r' {
                i += 1;
            }
            buf.push_str(&text[start..i]);
        }
    }
}

impl Filter {
    #[cfg(test)]
    pub(crate) fn new_active(text: &str) -> Self {
        Self { text: text.to_string(), armed: false, partial: Vec::new(), hidden: 0 }
    }

    #[inline]
    fn keeps_prepared(line: &str, needle: &str, needle_lower: &str, case_sensitive: bool, ascii: bool) -> bool {
        if case_sensitive {
            line.contains(needle)
        } else if ascii && line.is_ascii() {
            contains_ascii_ci(line.as_bytes(), needle_lower.as_bytes())
        } else {
            line.to_lowercase().contains(needle_lower)
        }
    }

    /// The bytes to show of those that came: the command's lines that
    /// match, whole; what is before it starts and after it ends, as it is.
    /// The second is true once the command ended, the filter with it.
    pub fn pass(&mut self, bytes: &[u8]) -> (Vec<u8>, bool) {
        let mut out = Vec::new();
        let mut rest = bytes;
        if self.armed {
            // Before the command starts, all as it is (the line typed).
            match mark(rest, b"\x1b]133;C") {
                Some(at) => {
                    let end = rest[at..].iter().position(|b| *b == 0x07).map_or(rest.len(), |e| at + e + 1);
                    out.extend_from_slice(&rest[..end]);
                    rest = &rest[end..];
                    self.armed = false;
                }
                None => return (rest.to_vec(), false),
            }
        }
        // The command ended (its status mark, before the next prompt): the
        // line held goes, and all from there is shown.
        let (body, tail) = match mark(rest, b"\x1b]133;D") {
            Some(at) => (&rest[..at], Some(&rest[at..])),
            None => (rest, None),
        };
        let case_sensitive = self.text.chars().any(char::is_uppercase);
        let ascii = self.text.is_ascii();
        let needle_lower = if case_sensitive { String::new() } else { self.text.to_lowercase() };
        let mut plain_buf = String::with_capacity(256);

        let mut check_line = |line: &[u8], out: &mut Vec<u8>, hidden: &mut usize| {
            let needs_strip = line.iter().any(|&b| b == 0x1b || b == 0x08 || b == b'\r');
            let matched = if !needs_strip {
                if let Ok(s) = std::str::from_utf8(line) {
                    Self::keeps_prepared(s, &self.text, &needle_lower, case_sensitive, ascii)
                } else {
                    plain_into(line, &mut plain_buf);
                    Self::keeps_prepared(&plain_buf, &self.text, &needle_lower, case_sensitive, ascii)
                }
            } else {
                plain_into(line, &mut plain_buf);
                Self::keeps_prepared(&plain_buf, &self.text, &needle_lower, case_sensitive, ascii)
            };
            if matched {
                out.extend_from_slice(line);
            } else {
                *hidden += 1;
            }
        };

        self.partial.extend_from_slice(body);
        let mut pos = 0usize;
        while let Some(rel) = self.partial[pos..].iter().position(|&b| b == b'\n') {
            let end = pos + rel + 1;
            check_line(&self.partial[pos..end], &mut out, &mut self.hidden);
            pos = end;
        }
        if pos > 0 {
            self.partial.drain(..pos);
        }
        match tail {
            Some(tail) => {
                let held = std::mem::take(&mut self.partial);
                if !held.is_empty() {
                    let mut dummy_hidden = 0;
                    check_line(&held, &mut out, &mut dummy_hidden);
                }
                out.extend_from_slice(tail);
                (out, true)
            }
            None => (out, false),
        }
    }
}

impl App {
    /// What a pane printed, through its filter and to its tee, before its
    /// terminal has it.
    pub(super) fn watch_output(&mut self, id: PaneId, bytes: Vec<u8>) -> Vec<u8> {
        let Some(p) = self.panes.get_mut(&id) else { return bytes };
        let Some(f) = &mut p.filter else { return bytes };
        let (shown, ended) = f.pass(&bytes);
        if ended {
            p.filter = None;
            p.full = true;
        }
        shown
    }

    /// /tee FILE: the running command's output written to the file as
    /// well, until it ends; at a prompt, the next command's. With --all,
    /// everything the pane prints, until stopped. With no file, a new one
    /// in /tmp/jot named for the command; with one going, it stops.
    pub(super) fn tee(&mut self, id: PaneId, arg: &str) {
        let mut words: Vec<&str> = arg.split_whitespace().collect();
        let all = words.iter().any(|w| *w == "--all");
        words.retain(|w| *w != "--all");
        let file = words.join(" ");
        if file.is_empty() && !all && self.panes.get(&id).is_some_and(|p| p.tee.is_some()) {
            return self.stop_tee(id);
        }
        let running = self.panes.get(&id).is_some_and(|p| !p.shell.at_prompt);
        let cwd = self.panes.get(&id).and_then(|p| p.pty.cwd()).unwrap_or_else(pty::home);
        let path = if file.is_empty() {
            self.tee_file(id)
        } else {
            let p = persist::expand(&file);
            if p.is_absolute() { p } else { cwd.join(p) }
        };
        // The session writes it; a file it cannot open comes back as an end.
        let armed = !all && !running;
        if let Some(p) = self.panes.get_mut(&id) {
            p.pty.mux.tee(p.pty.pane, crate::mux::TeeState { path: path.display().to_string(), lines: 0, all, armed });
            p.tee = Some(Tee { path, lines: 0, armed });
            p.full = true;
        }
        self.full = true;
        self.redraw();
    }

    /// A new file for a tee with none named: /tmp/jot/COMMAND-TIME.log,
    /// the command as the line has it, its first word.
    fn tee_file(&self, id: PaneId) -> PathBuf {
        let word = self
            .panes
            .get(&id)
            .and_then(|p| p.shell.line.clone().or_else(|| p.shell.running.as_ref().map(|r| r.2.clone())))
            .and_then(|l| l.split_whitespace().next().map(str::to_string))
            .map(|w| w.rsplit('/').next().unwrap_or(&w).chars().filter(|c| c.is_alphanumeric() || *c == '-' || *c == '_').collect::<String>())
            .filter(|w| !w.is_empty())
            .unwrap_or_else(|| "output".into());
        let stamp = unsafe {
            let t = libc::time(std::ptr::null_mut());
            let mut tm: libc::tm = std::mem::zeroed();
            if !libc::localtime_r(&t, &mut tm).is_null() {
                format!("{:04}{:02}{:02}-{:02}{:02}{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min, tm.tm_sec)
            } else {
                String::new()
            }
        };
        std::env::temp_dir().join("jot").join(format!("{word}-{stamp}.log"))
    }

    /// A tee stopped: the session told, which says where it went when it
    /// has.
    pub(super) fn stop_tee(&mut self, id: PaneId) {
        if let Some(p) = self.panes.get(&id).filter(|p| p.tee.is_some()) {
            p.pty.mux.tee_stop(p.pty.pane);
        }
    }

    /// The session ended a tee: stopped, its command done, or the file
    /// failed. Where it went said, or why not.
    pub(super) fn tee_ended(&mut self, id: PaneId, lines: u64, error: String) {
        let Some(t) = self.panes.get_mut(&id).and_then(|p| p.tee.take()) else { return };
        if let Some(p) = self.panes.get_mut(&id) {
            p.full = true;
        }
        let path = persist::shorten(&t.path);
        if error.is_empty() {
            self.toast("Saved", &format!("{lines} lines · {path}"), None, Some(id));
        } else {
            self.toast("Tee stopped", &format!("{path}: {error}"), Some(0xE5484D), Some(id));
        }
        self.full = true;
        self.redraw();
    }

    /// How many lines a tee has written, as the session counts them.
    pub(super) fn tee_lines(&mut self, id: PaneId, lines: u64) {
        if let Some(p) = self.panes.get_mut(&id) {
            if let Some(t) = &mut p.tee {
                t.lines = lines as usize;
                t.armed = false;
                p.full = true;
                self.full = true;
                self.redraw();
            }
        }
    }

    /// /filter TEXT: only the running command's lines with the text in
    /// them shown, until it ends; at a prompt, the next command's.
    /// /filter alone: stopped.
    pub(super) fn filter(&mut self, id: PaneId, arg: &str) {
        let text = arg.trim();
        if text.is_empty() {
            return self.stop_filter(id);
        }
        let running = self.panes.get(&id).is_some_and(|p| !p.shell.at_prompt);
        if let Some(p) = self.panes.get_mut(&id) {
            p.filter = Some(Filter { text: text.to_string(), armed: !running, partial: Vec::new(), hidden: 0 });
            p.full = true;
        }
        self.full = true;
        self.redraw();
    }

    pub(super) fn stop_filter(&mut self, id: PaneId) {
        let Some(p) = self.panes.get_mut(&id) else { return };
        let Some(mut f) = p.filter.take() else { return };
        // What was held of a line goes on, matching or not, as the
        // filter is no more.
        let held = std::mem::take(&mut f.partial);
        if !held.is_empty() {
            p.term.write(&held);
        }
        p.full = true;
        self.full = true;
        self.redraw();
    }
}

/// A tag on a pane's caption that can be clicked.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tag {
    /// Typing into several panes: takes this one in or out.
    Multi,
    /// Writing to a file: stops it.
    Tee,
    /// The × on a TEE tag: stops it.
    TeeStop,
    /// Lines filtered: stops it.
    Filter,
    /// To be told when the command ends: no longer.
    Notify,
    /// The minimize button: the pane shrunk to a row.
    Minimize,
    /// A port its programs listen on, in its header: a click opens it.
    Port(u16),
    /// The split buttons, on the pane you are in: a new pane beside it, or
    /// under it.
    SplitRight,
    SplitDown,
    /// The focus button: this pane alone, or all of them again.
    Focus,
    /// The close button: the pane closed, its terminal running on.
    Close,
    /// Its project's badge: the projects, to put the pane in another.
    Project,
    /// Beside its name, under the pointer: rename it; its own settings.
    Rename,
    PaneCog,
    /// A pane shown for a look (draft.rs): kept, its workspace saved so.
    Keep,
}

impl App {
    /// /notify: told when the pane's command ends, or its next one if none
    /// is running; or not, any more.
    pub(super) fn set_notify(&mut self, id: PaneId, on: bool) {
        if let Some(p) = self.panes.get_mut(&id) {
            p.shell.notify = on;
            p.full = true;
        }
        self.full = true;
        self.redraw();
    }
}
