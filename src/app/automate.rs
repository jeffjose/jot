//! What scripts and the `jot` command ask of jot, triggers on what
//! panes print, and the commands a workspace runs when it opens or is
//! gone to.

use super::*;
use crate::remote::Request;

/// A pattern looked for in what panes print, and what to do on it.
pub struct Trigger {
    pub pattern: regex::Regex,
    pub action: String,
    pub command: Option<String>,
}

/// Runs a shell command in the background, in `cwd`, with `env` set.
pub fn run_detached(command: &str, cwd: &std::path::Path, env: &[(&str, &str)]) {
    let mut c = std::process::Command::new("sh");
    c.arg("-c").arg(command).current_dir(cwd).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    for (k, v) in env {
        c.env(k, v);
    }
    let _ = c.spawn();
}

/// A desktop notice.
pub fn notify(title: &str, body: &str) {
    let _ = std::process::Command::new("notify-send").args(["-a", "jot", title, body]).stdin(std::process::Stdio::null()).spawn();
}

#[cfg(target_arch = "x86_64")]
#[inline(always)]
fn has_avx2() -> bool {
    use std::sync::atomic::{AtomicU8, Ordering};
    static CACHED: AtomicU8 = AtomicU8::new(0);
    match CACHED.load(Ordering::Relaxed) {
        1 => false,
        2 => true,
        _ => {
            let v = is_x86_feature_detected!("avx2");
            CACHED.store(if v { 2 } else { 1 }, Ordering::Relaxed);
            v
        }
    }
}

/// Scalar lossy reference path for `plain()`.
fn plain_scalar(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let b = text.as_bytes();
    let Some(first) = b.iter().position(|&c| c == 0x1b || c == 0x08 || c == b'\r') else {
        return text.into_owned();
    };
    let mut out = String::with_capacity(b.len());
    out.push_str(&text[..first]);
    let mut i = first;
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
            // A backspace, as a line editor rubs out: the character before goes.
            if !out.ends_with('\n') {
                out.pop();
            }
            i += 1;
        } else if c == b'\r' {
            i += 1;
        } else {
            // Copy contiguous plain UTF-8 span at once (0x1b, 0x08, 0x0d are < 0x80).
            let start = i;
            i += 1;
            while i < b.len() && b[i] != 0x1b && b[i] != 0x08 && b[i] != b'\r' {
                i += 1;
            }
            out.push_str(&text[start..i]);
        }
    }
    out
}

/// Single-pass AVX2 ANSI/BS/CR stripper. Copies 32 plain bytes/iter while tracking
/// whether any non-ASCII byte was copied so pure-ASCII outputs skip UTF-8 validation.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn plain_avx2(bytes: &[u8]) -> Option<String> {
    use std::arch::x86_64::*;
    let n = bytes.len();
    let src = bytes.as_ptr();
    // Reserve +32 extra bytes so partial-chunk SIMD stores (32 bytes written, `k` committed)
    // never need a `memcpy` call and never write past the allocation.
    let mut out: Vec<u8> = Vec::with_capacity(n + 32);
    let dst = out.as_mut_ptr();
    let mut dst_len = 0usize;
    let mut i = 0usize;

    let v_esc = _mm256_set1_epi8(0x1b);
    let v_bs = _mm256_set1_epi8(0x08);
    let v_cr = _mm256_set1_epi8(b'\r' as i8);
    let mut high_acc = _mm256_setzero_si256();
    let mut saw_bs = false;

    // Main AVX2 streaming loop: scans 32 bytes once, then drains ALL special bytes
    // inside that 32-byte chunk using bit-shifts on `mask` without re-scanning.
    // Loop bound `i + 64 <= n` guarantees `src + pos + 32 <= n` for any `pos < i + 32`.
    while i + 64 <= n {
        let base = i;
        let chunk_end = base + 32;
        let v = _mm256_loadu_si256(src.add(base) as *const __m256i);
        high_acc = _mm256_or_si256(high_acc, v);
        let spec = _mm256_or_si256(
            _mm256_or_si256(_mm256_cmpeq_epi8(v, v_esc), _mm256_cmpeq_epi8(v, v_bs)),
            _mm256_cmpeq_epi8(v, v_cr),
        );
        let mask = _mm256_movemask_epi8(spec) as u32;
        if mask == 0 {
            _mm256_storeu_si256(dst.add(dst_len) as *mut __m256i, v);
            i = chunk_end;
            dst_len += 32;
            continue;
        }
        while i < chunk_end {
            let rem = mask >> (i - base);
            if rem == 0 {
                let len = chunk_end - i;
                let w = _mm256_loadu_si256(src.add(i) as *const __m256i);
                _mm256_storeu_si256(dst.add(dst_len) as *mut __m256i, w);
                dst_len += len;
                i = chunk_end;
                break;
            }
            let k = rem.trailing_zeros() as usize;
            if k > 0 {
                let w = _mm256_loadu_si256(src.add(i) as *const __m256i);
                _mm256_storeu_si256(dst.add(dst_len) as *mut __m256i, w);
                i += k;
                dst_len += k;
            }
            let c = *src.add(i);
            if c == 0x1b {
                i += 1;
                if i < n {
                    match *src.add(i) {
                        b'[' => {
                            i += 1;
                            while i < n {
                                let ch = *src.add(i);
                                i += 1;
                                if ch.wrapping_sub(b'@') <= (b'~' - b'@') {
                                    break;
                                }
                            }
                        }
                        b']' => {
                            i += 1;
                            while i < n {
                                let ch = *src.add(i);
                                i += 1;
                                if ch == 0x07 || (ch == 0x1b && i < n && *src.add(i) == b'\\') {
                                    break;
                                }
                            }
                        }
                        _ => {
                            i += 1;
                        }
                    }
                }
            } else if c == b'\r' {
                i += 1;
            } else {
                saw_bs = true;
                if dst_len > 0 && *dst.add(dst_len - 1) != b'\n' {
                    while dst_len > 0 {
                        dst_len -= 1;
                        let popped = *dst.add(dst_len);
                        if (popped & 0xC0) != 0x80 {
                            break;
                        }
                    }
                }
                i += 1;
            }
        }
    }
    let mut high_bits = 0u32;
    // Tail (< 64 bytes remaining).
    while i < n {
        let c = *src.add(i);
        if c == 0x1b {
            i += 1;
            if i < n {
                match *src.add(i) {
                    b'[' => {
                        i += 1;
                        while i < n {
                            let ch = *src.add(i);
                            i += 1;
                            if ch.wrapping_sub(b'@') <= (b'~' - b'@') {
                                break;
                            }
                        }
                    }
                    b']' => {
                        i += 1;
                        while i < n {
                            let ch = *src.add(i);
                            i += 1;
                            if ch == 0x07 || (ch == 0x1b && i < n && *src.add(i) == b'\\') {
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
            saw_bs = true;
            if dst_len > 0 && *dst.add(dst_len - 1) != b'\n' {
                while dst_len > 0 {
                    dst_len -= 1;
                    let popped = *dst.add(dst_len);
                    if (popped & 0xC0) != 0x80 {
                        break;
                    }
                }
            }
            i += 1;
        } else if c == b'\r' {
            i += 1;
        } else {
            high_bits |= (c as u32) & 0x80;
            *dst.add(dst_len) = c;
            dst_len += 1;
            i += 1;
        }
    }
    out.set_len(dst_len);
    let non_ascii = high_bits != 0 || _mm256_movemask_epi8(high_acc) != 0;
    if !non_ascii {
        return Some(String::from_utf8_unchecked(out));
    }
    // If non-ASCII bytes and backspaces coexisted, fall back to lossy scalar so
    // any malformed UTF-8 erased by a backspace matches `from_utf8_lossy` exactly.
    if saw_bs {
        return None;
    }
    String::from_utf8(out).ok()
}

/// What a pane printed as plain lines: escape sequences taken out.
pub(crate) fn plain(bytes: &[u8]) -> String {
    #[cfg(target_arch = "x86_64")]
    {
        if bytes.len() >= 32 && has_avx2() {
            if let Some(s) = unsafe { plain_avx2(bytes) } {
                return s;
            }
        }
    }
    plain_scalar(bytes)
}

impl App {
    pub(super) fn load_triggers(&mut self) {
        self.triggers = self
            .config
            .triggers
            .iter()
            .filter_map(|t| match regex::Regex::new(&t.pattern) {
                Ok(pattern) => Some(Trigger { pattern, action: t.action.clone(), command: t.command.clone() }),
                Err(e) => {
                    eprintln!("jot: trigger {:?} not used: {e}", t.pattern);
                    None
                }
            })
            .collect();
    }

    /// What a pane printed, looked through for the triggers' patterns.
    pub(super) fn check_triggers(&mut self, id: PaneId, bytes: &[u8]) {
        if self.triggers.is_empty() {
            return;
        }
        // Skip stripping/matching if every trigger for this pane is on cooldown.
        if (0..self.triggers.len()).all(|i| self.fired.get(&(i, id)).is_some_and(|at| at.elapsed() < Duration::from_secs(3))) {
            return;
        }
        let text = plain(bytes);
        let mut place: Option<String> = None;
        let mut cwd: Option<PathBuf> = None;
        let mut toasts: Vec<(String, String)> = Vec::new();
        for (i, t) in self.triggers.iter().enumerate() {
            let key = (i, id);
            if self.fired.get(&key).is_some_and(|at| at.elapsed() < Duration::from_secs(3)) {
                continue;
            }
            let Some(line) = text.lines().find(|l| t.pattern.is_match(l)) else { continue };
            self.fired.insert(key, Instant::now());
            let line = line.trim().to_string();
            match t.action.as_str() {
                "open" => {
                    let chars: Vec<char> = line.chars().collect();
                    if let Some((a, b)) = links::urls(&chars).first() {
                        let url: String = chars[*a..*b].iter().collect();
                        let dir = cwd.get_or_insert_with(|| self.panes.get(&id).and_then(|p| p.pty.cwd()).unwrap_or_else(pty::home));
                        run_detached(&format!("xdg-open '{}'", url.replace('\'', "")), dir, &[]);
                    }
                }
                "run" => {
                    if let Some(cmd) = &t.command {
                        let dir = cwd.get_or_insert_with(|| self.panes.get(&id).and_then(|p| p.pty.cwd()).unwrap_or_else(pty::home));
                        let pl = place.get_or_insert_with(|| self.pane_name(id));
                        run_detached(cmd, dir, &[("JOT_MATCH", &line), ("JOT_PANE", pl)]);
                    }
                }
                _ => {
                    let pl = place.get_or_insert_with(|| self.pane_name(id));
                    toasts.push((pl.clone(), line.clone()));
                }
            }
        }
        for (title, body) in toasts {
            self.toast(&title, &body, None, Some(id));
        }
    }

    /// A pane by where it is: workspace and pane, counted from 1, as 1.2.
    fn pane_name(&self, id: PaneId) -> String {
        for (wi, ws) in self.workspaces.iter().enumerate() {
            let mut ids = Vec::new();
            ws.root.panes(&mut ids);
            if let Some(n) = ids.iter().position(|p| *p == id) {
                return format!("{}.{}", wi + 1, n + 1);
            }
        }
        "roaming".into()
    }

    pub(super) fn pane_named(&self, name: &str) -> Option<(usize, PaneId)> {
        if name == "focused" || name == "." {
            return self.focused().map(|id| (self.current, id));
        }
        let (w, p) = name.split_once('.').unwrap_or((name, "1"));
        let wi = w.parse::<usize>().ok()?.checked_sub(1)?;
        let mut ids = Vec::new();
        self.workspaces.get(wi)?.root.panes(&mut ids);
        Some((wi, *ids.get(p.parse::<usize>().ok()?.checked_sub(1)?)?))
    }

    /// The commands a workspace runs when it opens and when it is gone to.
    pub(super) fn run_hook(&self, wi: usize, opening: bool) {
        let Some(ws) = self.workspaces.get(wi) else { return };
        let Some(cmd) = (if opening { &ws.on_open } else { &ws.on_focus }) else { return };
        let mut ids = Vec::new();
        ws.root.panes(&mut ids);
        let cwd = ids.first().and_then(|id| self.panes.get(id)).and_then(|p| p.pty.cwd()).unwrap_or_else(pty::home);
        run_detached(cmd, &cwd, &[("JOT_WORKSPACE", &ws.name)]);
    }

    /// Answers what the `jot` command asked.
    pub(super) fn answer(&mut self, req: Request, event_loop: &ActiveEventLoop) {
        let args = &req.args;
        let reply = match args.first().map(String::as_str) {
            Some("list") if args.iter().any(|a| a == "--json") => self.list_json(),
            Some("list") => {
                let mut out = String::new();
                for (wi, ws) in self.workspaces.iter().enumerate() {
                    let mark = if wi == self.current { "  (here)" } else { "" };
                    out += &format!("{} {}{mark}\n", wi + 1, ws.name);
                    let mut ids = Vec::new();
                    ws.root.panes(&mut ids);
                    for (n, id) in ids.iter().enumerate() {
                        let Some(p) = self.panes.get(id) else {
                            out += &format!("  {}.{}  (no pane {id:x})\n", wi + 1, n + 1);
                            continue;
                        };
                        let cwd = p.pty.cwd().map(|c| persist::shorten(&c)).unwrap_or_default();
                        let focus = if *id == ws.focus { " *" } else { "" };
                        out += &format!("  {}.{}  {}  {}{focus}\n", wi + 1, n + 1, cwd, p.caption);
                    }
                }
                // -v: what is behind it, for working out what went wrong.
                if args.iter().any(|a| a == "-v") {
                    out += &self.debug_state();
                }
                out
            }
            Some("open") => match args.get(1).map(|d| persist::expand(d)) {
                Some(dir) if dir.is_dir() => {
                    let name = folder_name(&dir);
                    match self.workspaces.iter().position(|w| w.name == name) {
                        Some(wi) => self.go_to(wi),
                        None => {
                            // Named for its folder, as it is looked for above:
                            // `jot open` again goes to it.
                            self.add_workspace(&WorkspaceSpec { name: name.clone(), cwd: Some(dir.display().to_string()), ..Default::default() });
                            self.go_to(self.workspaces.len() - 1);
                        }
                    }
                    format!("{}\n", self.current + 1)
                }
                _ => "jot: open needs a folder that is there\n".into(),
            },
            // An agent's: a shell named LABEL, the command typed at it, to
            // wait on and read back (agent.rs).
            Some("split") | Some("run") if args.iter().any(|a| a == "--label") => {
                let down = args.iter().any(|a| a == "--down");
                let label = args.iter().position(|a| a == "--label").and_then(|i| args.get(i + 1)).cloned().unwrap_or_default();
                let cmd = match args.iter().position(|a| a == "--") {
                    Some(i) => args[i + 1..].join(" "),
                    None => String::new(),
                };
                if label.trim().is_empty() || label.starts_with("--") {
                    "jot: --label needs a name\n".into()
                } else {
                    self.run_labeled(label.trim(), down, cmd.trim())
                }
            }
            Some("wait") => match args.get(1) {
                Some(name) => match self.wait_on(name, &req.reply) {
                    Some(now) => now,
                    // Held: answered when the command ends.
                    None => return,
                },
                None => "jot: wait needs a pane (a label, or 1.2)\n".into(),
            },
            Some("capture") => {
                let lines = args.iter().position(|a| a == "--lines").and_then(|i| args.get(i + 1)).and_then(|n| n.parse::<u64>().ok());
                match args.get(1).and_then(|n| self.pane_labeled(n).or_else(|| self.pane_named(n))) {
                    Some((_, id)) => self.capture(id, lines),
                    None => "jot: capture needs a pane (a label, or 1.2)\n".into(),
                }
            }
            Some("split") | Some("run") => {
                let down = args.iter().any(|a| a == "--down");
                let cmd: Vec<&str> = match args.iter().position(|a| a == "--") {
                    Some(i) => args[i + 1..].iter().map(String::as_str).collect(),
                    None if args[0] == "run" => args[1..].iter().map(String::as_str).collect(),
                    None => Vec::new(),
                };
                let cwd = self.focused().and_then(|f| self.panes.get(&f)).and_then(|p| p.pty.cwd()).unwrap_or_else(pty::home);
                self.split_with(if down { Dir::Down } else { Dir::Across }, Start { cmd: cmd.join(" "), cwd, pane: None, host: None, key: None });
                format!("{}\n", self.focused().map(|f| self.pane_name(f)).unwrap_or_default())
            }
            Some("send") => match (args.get(1).and_then(|n| self.pane_labeled(n).or_else(|| self.pane_named(n))), args.get(2)) {
                (Some((_, id)), Some(text)) => {
                    if let Some(p) = self.panes.get(&id) {
                        // --submit: then Enter, as a prompt to an agent is
                        // sent; text of several lines pasted as one input
                        // (bracketed, when the program asked for it), so its
                        // lines are not each sent; one line typed (a paste
                        // and Enter leave Python's prompt waiting for more).
                        if args.iter().any(|a| a == "--submit") {
                            let mut bytes = if text.contains('\n') { p.term.encode_paste(text) } else { text.as_bytes().to_vec() };
                            bytes.push(b'\r');
                            p.pty.write(&bytes);
                        } else {
                            p.pty.write(text.replace('\n', "\r").as_bytes());
                        }
                    }
                    String::new()
                }
                _ => "jot: send needs a pane (a label, or 1.2) and text\n".into(),
            },
            // From the quake window: a terminal shown here, this window forward.
            Some("present") => match args.get(2).and_then(|s| s.parse::<u64>().ok()) {
                Some(sid) => {
                    let host = args.get(1).cloned().unwrap_or_default();
                    self.present_terminal(&host, sid);
                    String::new()
                }
                None => "jot: present needs a machine and a terminal\n".into(),
            },
            Some("focus") => match args.get(1).and_then(|n| self.pane_labeled(n).or_else(|| self.pane_named(n))) {
                Some((wi, id)) => {
                    self.go_to(wi);
                    self.set_focus(id);
                    self.relayout();
                    String::new()
                }
                None => "jot: no pane by that name\n".into(),
            },
            // `jot click M:T`: what a click on terminal T of machine M's row in
            // the sidebar does (taken into the pane you are in, or gone to),
            // for tests to do it as a hand does, where it is drawn aside.
            Some("click") => {
                let at = args.get(1).and_then(|a| a.split_once(':')).and_then(|(m, t)| Some((m.parse::<usize>().ok()?, t.parse::<u64>().ok()?)));
                match at {
                    Some((k, sid)) => {
                        let shown = self.views(crate::mux::app_id(k, sid)).into_iter().find(|v| self.ws().root.contains(*v)).or_else(|| self.views(crate::mux::app_id(k, sid)).first().copied());
                        let hit = match shown {
                            Some(id) => sidebar::SideHit::Pane(id),
                            None => sidebar::SideHit::Free(k, sid),
                        };
                        self.side_row_click(hit);
                        String::new()
                    }
                    None => "jot: click needs a terminal, as machine:number (jot list -v)\n".into(),
                }
            }
            Some("tree") => self.tree(),
            Some("notify") => {
                self.toast("jot", &args[1..].join(" "), None, None);
                String::new()
            }
            // `jot --quake`, to the quake window: shown, or hidden.
            Some("toggle") if crate::quake_mode() => {
                self.quake_toggle();
                String::new()
            }
            // `jot restart`, to the quake window: itself again as the jot
            // installed now (`exe`), in this same process. Its workspaces
            // told to the session first; its connections and its socket
            // close with the exec, and the new one takes them up, and its
            // terminals, as the quake window coming back. Hidden, it stays
            // hidden.
            Some("restart") if crate::quake_mode() => match args.get(1).filter(|e| !e.is_empty()) {
                Some(exe) => {
                    if super::quake::wayland::restart(exe, !self.quake_shown, &self.config) {
                        self.save_scrollback();
                        self.save();
                        let _ = req.reply.send("restarting\n".into());
                        let _ = std::fs::remove_file(crate::remote::quake_socket_path());
                        event_loop.exit();
                        return;
                    }
                    let mut argv = vec!["--quake-window"];
                    if !self.quake_shown {
                        argv.push("--quake-hidden");
                    }
                    self.exec_again(exe, &argv);
                    "restarting\n".into()
                }
                None => "jot: restart needs the jot to start\n".into(),
            },
            _ => format!("jot: one of {} is needed\n", crate::remote::COMMANDS.join(", ")),
        };
        let _ = event_loop;
        let _ = req.reply.send(reply);
    }
}

impl App {
    /// `jot restart`, told by the session: this window closed and
    /// opened again as the jot at `exe`, as the same window (--again, its
    /// name in the session), which takes back its workspaces, terminals and
    /// place.
    pub(super) fn reopen_as(&mut self, exe: &str) {
        if crate::quake_mode() {
            return;
        }
        crate::debuglog::log(format!("reopening as {exe}"));
        let id = format!("{:x}", crate::mux::window_id());
        // A window on another machine's session (jot ssh HOST) opens on it again.
        let host = self.machines.first().and_then(|m| m.host.clone());
        let mut args: Vec<&str> = host.as_deref().map(|h| vec!["ssh", h]).unwrap_or_default();
        args.extend(["--again", &id]);
        self.exec_again(exe, &args);
    }

    /// This process become the jot at `exe` again, with `args` (exec): the
    /// workspaces told to the session first; its connections close with the
    /// exec, and the new one takes them up as this window coming back.
    fn exec_again(&mut self, exe: &str, args: &[&str]) {
        self.save();
        let exe = std::ffi::CString::new(exe).unwrap_or_default();
        let argv: Vec<std::ffi::CString> = std::iter::once("jot").chain(args.iter().copied()).filter_map(|a| std::ffi::CString::new(a).ok()).collect();
        // After the answer has gone, and what was saved with it.
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(60));
            let mut ptrs: Vec<*const libc::c_char> = argv.iter().map(|a| a.as_ptr()).collect();
            ptrs.push(std::ptr::null());
            unsafe { libc::execv(exe.as_ptr(), ptrs.as_ptr()) };
            eprintln!("jot: could not start again: {}", std::io::Error::last_os_error());
        });
    }
}

impl App {
    /// The palette's Restart jot: `jot restart`, run apart from the
    /// window (which it closes and opens again), as the jot installed now.
    pub(super) fn restart_all(&mut self) {
        let exe = std::env::current_exe().map(|e| PathBuf::from(e.to_string_lossy().trim_end_matches(" (deleted)"))).unwrap_or_else(|_| PathBuf::from("jot"));
        crate::debuglog::log(format!("restart as {}", exe.display()));
        self.save();
        super::open_detached(&exe, &["restart".as_ref()]);
    }
}

#[cfg(test)]
mod plain_tests {
    use super::*;

    #[test]
    fn avx2_plain_matches_scalar_bit_for_bit() {
        let mut cases: Vec<Vec<u8>> = vec![
            b"".to_vec(),
            b"short plain text".to_vec(),
            b"\x1b[32m2026-12-09T10:15:00Z\x1b[0m \x1b[1;34mINFO\x1b[0m worker-1: ok\r\n".to_vec(),
            b"abc\x08def\n\x08ghi\r\n\x1b]0;window title\x07after osc\x1b]133;C\x1b\\after st\n".to_vec(),
            "hello café \x1b[31m🚀\x1b[0m world\r\n".as_bytes().to_vec(),
            "café\x08!\x1b[32mok\x1b[0m\r\n".as_bytes().to_vec(),
            b"\x1b[38;2;255;128;0mtruecolor\x1b[0m \xff\xfe bad utf8 \x1b[1mbold\x1b[0m\r\n".to_vec(),
            b"trailing esc \x1b".to_vec(),
            b"trailing csi \x1b[1;3".to_vec(),
        ];
        let mut long = Vec::new();
        for i in 0..200 {
            long.extend_from_slice(format!("\x1b[32mLINE-{i:04}\x1b[0m \x1b[1;34mINFO\x1b[0m payload=1234567890abcdef\r\n").as_bytes());
        }
        cases.push(long);
        for c in &cases {
            assert_eq!(plain(c), plain_scalar(c), "mismatch for len={}", c.len());
        }
    }
}
