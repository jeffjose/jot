//! The command running, as a row at the bottom of its pane (the "jot:
//! command bar redesign" canvas, row 4). A command that only prints (a
//! build, tests, a server's log) gets one row once it has run a moment:
//! a dot, its line, how long, its processes and memory; Stop, + Next
//! (the command line, Alt ;) and ⌄ to hide it. With the command line
//! open the row is its top (the dock), with Restart and Notify.
//!
//! A program that takes the keyboard (vim, less, claude, a REPL: raw
//! mode or the alternate screen) never gets the row: the header says it
//! runs, and Alt ; floats the command line over the pane's bottom, the
//! program not resized. Hidden is remembered for the command, for as
//! long as the window is open.
//!
//! Typing while a command that only prints runs, and has just printed a
//! whole line, opens the command line with the keys in it, rather than
//! losing them to a program that is not reading.

use super::*;
use crate::canvas::mix;

/// What the job running in a pane is, for the row.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Job {
    /// It only prints: the row is for it.
    Prints,
    /// It takes the keyboard: full screen (vim, less) or raw (claude, a
    /// REPL, ssh). No row; the command line floats over it.
    Keys { full_screen: bool },
}

/// How long a command runs before its row comes: a quick `ls` never
/// shows one.
const ROW_AFTER: Duration = Duration::from_millis(1500);
/// How long ago it must have printed for a key to be taken as meant for
/// the command line (a build printing away), not for it (`cat`, `read`).
const CATCH_WITHIN: Duration = Duration::from_secs(2);
/// How often its processes and memory are read again.
const STATS_EVERY: Duration = Duration::from_secs(2);

impl App {
    /// The job running in pane `id`, its start and its line; None at the
    /// prompt, or without the shell's marks to tell.
    pub(super) fn running_job(&self, id: PaneId) -> Option<(Job, Instant, String)> {
        let p = self.panes.get(&id)?;
        let s = &p.shell;
        if s.at_prompt || !s.marked || !p.pty.busy() {
            return None;
        }
        let (since, _, cmd) = s.running.as_ref()?;
        let full_screen = p.term.alt_screen();
        let kind = if full_screen || p.pty.raw { Job::Keys { full_screen } } else { Job::Prints };
        Some((kind, *since, commands::without_cd(cmd).trim().to_string()))
    }

    /// Whether the command line floats over the pane rather than taking
    /// rows from it: the program running takes the keyboard.
    pub(super) fn bar_floats(&self, id: PaneId) -> bool {
        matches!(self.running_job(id), Some((Job::Keys { .. }, ..)))
    }

    /// Whether pane `id` shows its job's row: a command that only prints,
    /// run a moment, not hidden.
    pub(super) fn job_row_shown(&self, id: PaneId) -> bool {
        match self.running_job(id) {
            Some((Job::Prints, since, cmd)) => since.elapsed() >= ROW_AFTER && !self.job_hidden.contains(&cmd),
            _ => false,
        }
    }

    /// The job's row hidden (⌄), or shown again; for its command.
    pub(super) fn hide_job_row(&mut self, id: PaneId, hide: bool) {
        let Some((_, _, cmd)) = self.running_job(id) else { return };
        if hide {
            self.job_hidden.insert(cmd);
            if self.bar.as_ref().is_some_and(|b| b.pane == id) {
                self.bar = None;
            }
        } else {
            self.job_hidden.remove(&cmd);
        }
        if let Some(p) = self.panes.get_mut(&id) {
            p.full = true;
        }
        self.relayout();
    }

    /// Whether the row of pane `id`'s job is hidden by hand.
    pub(super) fn job_row_hidden(&self, id: PaneId) -> bool {
        matches!(self.running_job(id), Some((Job::Prints, _, cmd)) if self.job_hidden.contains(&cmd))
    }

    /// The tooltip on what a pane's header says it runs: the whole command,
    /// when it started and for how long, where, its processes and memory,
    /// and what a click does.
    pub(super) fn job_tip(&self, id: PaneId) -> String {
        let Some(p) = self.panes.get(&id) else { return String::new() };
        // Nothing running: the chip is its ⌄ (and ✓ for a moment).
        if self.pane_doing(id).is_none_or(|d| d.ok.is_some()) {
            return "History".into();
        }
        let job = self.running_job(id);
        let (cmd, since) = match &job {
            Some((_, since, cmd)) => (cmd.clone(), *since),
            None => (p.pty.foreground().unwrap_or_default(), p.fg_since.1),
        };
        let t = since.elapsed();
        let started = std::time::SystemTime::now().checked_sub(t).and_then(|s| s.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| hms(d.as_secs())).unwrap_or_default();
        let mut lines = vec![cmd, format!("Started {started}  ·  running {}", clock(t))];
        if let Some(cwd) = p.pty.cwd() {
            lines.push(format!("In {}", super::promptchips::tilde(&cwd)));
        }
        if let Some((_, s)) = self.job_stats.get(&id).filter(|(_, s)| !s.is_empty()) {
            lines.push(s.clone());
        }
        lines.push("Click: history  ·  right click: Stop, Kill…".into());
        lines.join("\n")
    }

    /// Its processes and memory, read from /proc every few seconds: "3
    /// procs · 1.2 GB". Nothing for a pane on another machine.
    fn job_stats(&mut self, id: PaneId) -> String {
        if let Some((at, s)) = self.job_stats.get(&id) {
            if at.elapsed() < STATS_EVERY {
                return s.clone();
            }
        }
        let said = self
            .panes
            .get(&id)
            .filter(|p| !p.pty.remote())
            .map(|p| p.pty.foreground_group())
            .filter(|g| *g > 0)
            .map(|group| {
                let procs = info::tree(group);
                let kb: f64 = procs.iter().filter_map(|(_, pid)| info::status(*pid, "VmRSS")).map(|v| v.trim_end_matches(" kB").trim().parse::<f64>().unwrap_or(0.0)).sum();
                let n = procs.len();
                let mem = if kb > 0.0 { format!(" · {}", info::memory(&format!("{kb} kB"))) } else { String::new() };
                format!("{n} proc{}{mem}", if n == 1 { "" } else { "s" })
            })
            .unwrap_or_default();
        self.job_stats.insert(id, (Instant::now(), said.clone()));
        said
    }

    /// Once an event or a second: the panes whose command line or job row
    /// came or went laid out again, and each job row's clock moved on.
    pub(super) fn job_rows_tick(&mut self) {
        let mut ids = Vec::new();
        self.ws().root.panes(&mut ids);
        let stale = ids.iter().any(|id| self.panes.get(id).is_some_and(|p| p.bar_h != self.bar_height(*id)));
        if stale {
            self.relayout();
        }
        if self.job_clock.elapsed() >= Duration::from_secs(1) {
            self.job_clock = Instant::now();
            let ticking: Vec<PaneId> = ids.iter().copied().filter(|id| self.job_row_shown(*id) || self.job_row_hidden(*id)).collect();
            for id in &ticking {
                if let Some(p) = self.panes.get_mut(id) {
                    p.full = true;
                }
            }
            // A header's clock (a command running, row or not): its header
            // alone drawn again, not the pane. Its tooltip's processes and
            // memory read while it is pointed at.
            let mut clocks: Vec<PaneId> = Vec::new();
            for id in ids {
                let now = self.pane_doing(id).is_some();
                let Some(p) = self.panes.get_mut(&id) else { continue };
                // Once more after its clock stops: the command done.
                if (now || p.clocked) && !ticking.contains(&id) {
                    p.caption_due = true;
                    clocks.push(id);
                }
                p.clocked = now;
            }
            for id in &clocks {
                // Its load, for the header to say when it is heavy.
                self.sample_load(*id);
                if self.multi_lit == Some((*id, super::watch::Tag::Job)) {
                    self.job_stats(*id);
                }
            }
            // Those with their row shown too; and none kept for what ended.
            for id in &ticking {
                self.sample_load(*id);
            }
            let running: Vec<PaneId> = self.job_load.keys().copied().filter(|id| self.pane_doing(*id).is_some_and(|d| d.ok.is_none())).collect();
            self.job_load.retain(|id, _| running.contains(id));
            if !ticking.is_empty() || !clocks.is_empty() {
                self.redraw();
            }
        }
        self.job_stats.retain(|id, _| self.panes.contains_key(id));
    }

    /// A key typed into pane `id` while a command that only prints runs:
    /// the command line opened with it, when the command has just printed
    /// a whole line (a build at work, not `cat` or a question waiting).
    /// True when the key was taken.
    pub(super) fn catch_key(&mut self, id: PaneId, text: &str) -> bool {
        let plain = !self.mods.control_key() && !self.mods.alt_key() && !self.mods.super_key();
        if !plain || self.bar.is_some() || !catchable(text) || self.input_targets(id).len() != 1 || self.copy_mode.is_some() {
            return false;
        }
        // Only once it has run long enough to have its row: typing ahead
        // of a quick command is for the shell, as ever.
        if !matches!(self.running_job(id), Some((Job::Prints, since, _)) if since.elapsed() >= ROW_AFTER) {
            return false;
        }
        let Some(p) = self.panes.get(&id) else { return false };
        if p.printed.elapsed() > CATCH_WITHIN || p.term.cursor().x != 0 {
            return false;
        }
        self.close_slash();
        let mut field = crate::field::TextField::new(text);
        field.anchor = None;
        self.bar = Some(bar::Bar { pane: id, field, back: None, selected: 0, pick: None, focused: true });
        self.relayout();
        true
    }

    /// What follows the command running (or the last one) in the pane's
    /// history, then its history, newest last: what the command line
    /// offers, starting with what is typed.
    pub(super) fn bar_suggestions(&self, id: PaneId, typed: &str) -> Vec<(String, bool)> {
        let Some(p) = self.panes.get(&id) else { return Vec::new() };
        // The commands in the order they ran (the history keeps each once).
        let ran: Vec<String> = p.shell.blocks.iter().map(|b| commands::without_cd(&b.command).trim().to_string()).filter(|c| !c.is_empty()).collect();
        let after = self.running_job(id).map(|(_, _, c)| c).or_else(|| ran.last().cloned());
        suggest(&ran, &p.shell.history, after.as_deref(), typed, 6)
    }

    /// The job's row in `r`: its dot, line, clock and stats; then, from the
    /// right, ⌄, and + Next (or, in the dock, Notify and Restart), and
    /// Stop (Kill with Shift).
    pub(super) fn draw_job_row(&mut self, id: PaneId, r: Rect, dock: bool) {
        let Some((_, since, cmd)) = self.running_job(id) else { return };
        let stats = self.job_stats(id);
        let c = self.cur_theme.chrome();
        let scale = self.scale;
        let px = |v: f32| (v * scale).round() as i32;
        let (uh, mh) = (self.fonts.ui.height, self.fonts.mono.height);
        let mid = r.y + r.h / 2;
        let (pointer, shift) = (self.pointer, self.mods.shift_key());
        let lift = if self.cur_theme.dark { 0xFFFFFF } else { 0x000000 };
        let notify = self.panes.get(&id).is_some_and(|p| p.shell.notify);
        let progress = self.panes.get(&id).and_then(|p| p.shell.progress);
        // From the right: each button a soft pill under the pointer.
        let bh = r.h - px(10.0);
        let mut right = r.x + r.w - px(8.0);
        let mut button = |app: &mut App, hit: bar::BarHit, glyph: Option<char>, word: &str, key: &str, lead: bool| {
            let (iw, gap) = (px(12.0), px(6.0));
            let ww = if word.is_empty() { 0 } else { app.fonts.ui.width(word) };
            let kw = if key.is_empty() { 0 } else { gap + app.fonts.small.width(key) };
            let w = if word.is_empty() { bh } else { px(8.0) + iw + gap + ww + kw + px(10.0) };
            let b = Rect { x: right - w, y: mid - bh / 2, w, h: bh };
            let lit = b.contains(pointer.0, pointer.1);
            // Quiet chips, as the quick bar's (J2 on the "jot: not built
            // yet" canvas): a word's button on a soft ground always, lifted
            // under the pointer; a mark alone only then. No color: the one
            // turned on (Notifying) in full ink.
            if !word.is_empty() {
                app.canvas.round_fill(b, px(6.0), lift, if lit { 26 } else { 12 });
            } else if lit {
                app.canvas.round_fill(b, px(6.0), lift, 24);
            }
            let ink = if lit || lead { c.text } else { c.dim };
            let ix = if word.is_empty() { b.x + (b.w - iw) / 2 } else { b.x + px(8.0) };
            let ir = Rect { x: ix, y: mid - iw / 2, w: iw, h: iw };
            match (hit, glyph) {
                // Stop: a square, drawn, in the button's ink.
                (bar::BarHit::Stop, _) => {
                    let s = Rect { x: ir.x + px(1.5), y: ir.y + px(1.5), w: iw - px(3.0), h: iw - px(3.0) };
                    app.canvas.ring(s, px(2.0), px(1.75).max(1), ink);
                }
                (_, Some(g)) => app.canvas.icon_in(g, ir, iw, ink),
                _ => {}
            }
            if !word.is_empty() {
                let end = app.canvas.text(&mut app.fonts.ui, word, (ix + iw + gap) as f32, mid - uh / 2, ink, b);
                if !key.is_empty() {
                    let sh = app.fonts.small.height;
                    app.canvas.text(&mut app.fonts.small, key, (end + gap) as f32, mid - sh / 2, c.faint, b);
                }
            }
            app.bar_hits.push((b, id, hit));
            right = b.x - px(4.0);
        };
        // In a narrow pane the buttons are their marks alone; in a very
        // narrow one only Stop, + Next and ⌄ are left. The line always
        // keeps some room.
        let (compact, tiny) = (r.w < px(560.0), r.w < px(300.0));
        let word = |w: &'static str| if compact { "" } else { w };
        button(self, bar::BarHit::Hide, Some(crate::canvas::icons::CHEVRON_DOWN), "", "", false);
        if dock {
            if !tiny {
                button(self, bar::BarHit::Notify, Some(crate::canvas::icons::BELL), word(if notify { "Notifying" } else { "Notify" }), "", notify);
                button(self, bar::BarHit::Restart, Some(crate::canvas::icons::RESTART), word("Restart"), "", false);
            }
        } else {
            button(self, bar::BarHit::Next, Some(crate::canvas::icons::PLUS), word("Next"), if compact { "" } else { "Alt ;" }, false);
        }
        button(self, bar::BarHit::Stop, None, word(if shift { "Kill" } else { "Stop" }), "", false);
        // The dot: amber while it runs; a ring filled as far as its
        // program says it has got, when it says.
        let d = px(8.0);
        let dot = Rect { x: r.x + px(12.0), y: mid - d / 2, w: d, h: d };
        match progress {
            Some(pc) => {
                self.canvas.round_fill(dot, d / 2, 0xFFC53D, 70);
                let f = (d * pc.min(100) as i32 / 100).max(1);
                self.canvas.round_fill(Rect { w: f, ..dot }, d / 2, 0xFFC53D, 255);
            }
            None => self.canvas.round_fill(dot, d / 2, 0xFFC53D, 255),
        }
        let x = dot.x + d + px(10.0);
        let room = (right - px(12.0) - x).max(0);
        let clock = clock(since.elapsed());
        let tail = if stats.is_empty() { clock } else { format!("{clock} · {stats}") };
        let tail_w = self.fonts.small.width(&tail);
        let cmd_w = self.fonts.mono.width(&cmd).min((room - tail_w - px(10.0)).max(room / 2));
        let end = self.canvas.text_fit(&mut self.fonts.mono, &cmd, x, mid - mh / 2, cmd_w, c.text, r);
        if end + px(10.0) + tail_w <= x + room {
            let sh = self.fonts.small.height;
            self.canvas.text(&mut self.fonts.small, &tail, (end + px(10.0)) as f32, mid - sh / 2, c.dim, r);
        }
    }

    /// A hidden job's thread: 2 px at the pane's bottom, amber, as far as
    /// its program says it has got, else all the way, faint.
    pub(super) fn draw_job_thread(&mut self, id: PaneId) {
        if !self.job_row_hidden(id) || self.bar.as_ref().is_some_and(|b| b.pane == id) {
            return;
        }
        let Some(p) = self.panes.get(&id) else { return };
        let (rect, progress) = (p.rect, p.shell.progress);
        let h = self.px(2.0).max(2);
        let line = Rect { x: rect.x, y: rect.y + rect.h - h, w: rect.w, h };
        self.canvas.fill(line, mix(self.cur_theme.bg, 0xFFC53D, 90));
        if let Some(pc) = progress {
            self.canvas.fill(Rect { w: rect.w * pc.min(100) as i32 / 100, ..line }, 0xFFC53D);
        }
        self.damage.push(line);
    }
}

/// Whether a key's text may open the command line: something to type,
/// not a control or a lone space.
fn catchable(text: &str) -> bool {
    !text.is_empty() && !text.chars().any(char::is_control) && !text.trim().is_empty()
}

/// A job's clock: 42s, 1:42, 1:02:03.
pub fn clock(t: Duration) -> String {
    let s = t.as_secs();
    match s {
        0..=59 => format!("{s}s"),
        60..=3599 => format!("{}:{:02}", s / 60, s % 60),
        _ => format!("{}:{:02}:{:02}", s / 3600, s % 3600 / 60, s % 60),
    }
}

/// The rest of the newest command in `history` that starts with what is
/// typed: the ghost after the cursor, → to take it.
pub fn ghost<'a>(history: &'a [String], typed: &str) -> Option<&'a str> {
    if typed.is_empty() {
        return None;
    }
    history.iter().rev().find(|h| h.starts_with(typed) && h.len() > typed.len()).map(|h| &h[typed.len()..])
}

/// What to offer: the commands that followed `after` in `ran` (each
/// command in the order run), most often first (marked true), then the
/// `history` (each once), newest first; each starting with `typed` and not
/// it, each once, `n` at most. The list is drawn rising from the line, so
/// it is returned nearest-last: the best at the end, by the line.
pub fn suggest(ran: &[String], history: &[String], after: Option<&str>, typed: &str, n: usize) -> Vec<(String, bool)> {
    let fits = |c: &str| c.starts_with(typed) && c != typed && !c.trim().is_empty();
    let mut out: Vec<(String, bool)> = Vec::new();
    if let Some(after) = after.filter(|a| !a.is_empty()) {
        let mut next: Vec<(String, usize, usize)> = Vec::new();
        for (i, w) in ran.windows(2).enumerate() {
            if w[0].trim() == after && w[1].trim() != after {
                match next.iter_mut().find(|(c, ..)| *c == w[1]) {
                    Some(e) => {
                        e.1 += 1;
                        e.2 = i;
                    }
                    None => next.push((w[1].clone(), 1, i)),
                }
            }
        }
        next.sort_by(|a, b| b.1.cmp(&a.1).then(b.2.cmp(&a.2)));
        out.extend(next.into_iter().map(|(c, ..)| (c, true)).filter(|(c, _)| fits(c)));
    }
    for h in history.iter().rev() {
        if out.len() >= n {
            break;
        }
        if fits(h) && after != Some(h.trim()) && !out.iter().any(|(c, _)| c == h) {
            out.push((h.clone(), false));
        }
    }
    out.truncate(n);
    out.reverse();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn what_followed_comes_nearest_the_line() {
        let ran = h(&["cargo build", "git push", "ls", "cargo build", "git push", "cargo build", "cargo test"]);
        let hist = h(&["ls", "git push", "cargo build", "cargo test"]);
        let s = suggest(&ran, &hist, Some("cargo build"), "", 6);
        // Best last: git push followed it twice, cargo test once.
        assert_eq!(s.last().unwrap(), &("git push".to_string(), true));
        assert_eq!(s[s.len() - 2], ("cargo test".to_string(), true));
        // The rest of the history after, without the command itself.
        assert!(s.iter().any(|(c, f)| c == "ls" && !f));
        assert!(!s.iter().any(|(c, _)| c == "cargo build"));
    }

    #[test]
    fn typed_narrows_and_each_comes_once() {
        let hist = h(&["git pull", "git push", "git push", "make"]);
        let s = suggest(&[], &hist, None, "git p", 6);
        assert_eq!(s, vec![("git pull".to_string(), false), ("git push".to_string(), false)]);
        assert!(suggest(&[], &hist, None, "git push", 6).is_empty());
    }

    #[test]
    fn ghost_is_the_newest_that_starts_so() {
        let hist = h(&["git push origin dev", "git pull", "git push"]);
        assert_eq!(ghost(&hist, "git pu"), Some("sh"));
        assert_eq!(ghost(&hist, "git push "), Some("origin dev"));
        assert_eq!(ghost(&hist, "git push"), Some(" origin dev"));
        assert_eq!(ghost(&hist, ""), None);
        assert_eq!(ghost(&hist, "zzz"), None);
    }

    #[test]
    fn only_typing_is_caught() {
        assert!(catchable("g"));
        assert!(catchable("é"));
        assert!(!catchable(" "));
        assert!(!catchable("\r"));
        assert!(!catchable("\u{3}"));
        assert!(!catchable(""));
    }

    /// nvidia-smi's lists: each process's memory on the GPU (a process on
    /// two cards, summed), the cards' memory summed, the busiest card.
    #[test]
    fn the_gpu_is_read_as_nvidia_smi_says_it() {
        let g = super::parse_gpu("1838, 21904\n2985, 202\n1838, 100\n", "24564, 87\n12288, 3\n");
        assert_eq!(g.per_pid.get(&1838), Some(&22004));
        assert_eq!(g.per_pid.get(&2985), Some(&202));
        assert_eq!((g.total_mib, g.busy), (36852, 87));
    }

    /// A process is known by its program and its first word that is not a
    /// flag; code given with -c is not a name.
    #[test]
    fn a_process_is_known_by_what_it_runs() {
        let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(super::proc_name_of(&a(&["/usr/bin/rustc", "--crate-name", "jot", "--edition=2021"])).as_deref(), Some("rustc jot"));
        assert_eq!(super::proc_name_of(&a(&["python3", "-c", "a = 1; print(a)"])).as_deref(), Some("python3"));
        assert_eq!(super::proc_name_of(&a(&["python", "/home/j/train.py", "--lr", "3"])).as_deref(), Some("python train.py"));
    }

    #[test]
    fn clocks() {
        assert_eq!(clock(Duration::from_secs(42)), "42s");
        assert_eq!(clock(Duration::from_secs(102)), "1:42");
        assert_eq!(clock(Duration::from_secs(3723)), "1:02:03");
    }
}

/// A moment (seconds since the epoch) as the clock on the wall had it:
/// "21:57:01".
fn hms(at: u64) -> String {
    let t = at as libc::time_t;
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        format!("{:02}:{:02}:{:02}", tm.tm_hour, tm.tm_min, tm.tm_sec)
    }
}

/// When something began, `ago` before now, as the wall clock had it: "21:57".
pub(super) fn wall(ago: Duration) -> String {
    std::time::SystemTime::now()
        .checked_sub(ago)
        .and_then(|s| s.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| hms(d.as_secs())[..5].to_string())
        .unwrap_or_default()
}


/// A running command's load, sampled once a second (11 on the "jot: not
/// built yet" canvas, B; its card, 14b): its tree's CPU ticks then, the CPU
/// it took since (100 a core), its memory, and since when it has kept to
/// over HEAVY_CPU; each of its processes the same; its CPU over the last
/// minute; its memory half a minute ago, to tell it climbing.
pub(super) struct Load {
    at: Instant,
    ticks: u64,
    pub pct: f32,
    pub kb: f64,
    high: Option<Instant>,
    pub procs: Vec<Proc>,
    /// Its CPU every HIST_EVERY, oldest first, HIST_LEN of them.
    pub hist: std::collections::VecDeque<f32>,
    hist_at: Instant,
    kb_was: std::collections::VecDeque<(Instant, f64)>,
}

/// One of a command's processes: its pid, a name to know it by (`rustc
/// jot`), its CPU (100 a core) and memory.
pub(super) struct Proc {
    pub pid: i32,
    pub name: String,
    ticks: u64,
    pub pct: f32,
    pub kb: f64,
}

const HIST_EVERY: Duration = Duration::from_secs(5);
pub(super) const HIST_LEN: usize = 12;

/// A command shows its load only past these: memory, or CPU kept up for
/// HEAVY_FOR.
pub(super) const HEAVY_KB: f64 = 2.0 * 1024.0 * 1024.0;
const HEAVY_CPU: f32 = 400.0;
const HEAVY_FOR: Duration = Duration::from_secs(30);

/// A process's CPU time so far, in clock ticks (utime + stime).
fn cpu_ticks(pid: i32) -> u64 {
    let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else { return 0 };
    let rest = stat.rsplit_once(')').map(|(_, r)| r).unwrap_or("");
    let f: Vec<&str> = rest.split_whitespace().collect();
    let n = |i: usize| f.get(i).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
    n(11) + n(12)
}

/// A process's name to know it by: its program, and the first word after
/// it that is not a flag, short ("rustc jot", "python train.py").
fn proc_name(pid: i32) -> String {
    let raw = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
    let args: Vec<String> = raw.split(|b| *b == 0).filter(|a| !a.is_empty()).map(|a| String::from_utf8_lossy(a).into_owned()).collect();
    proc_name_of(&args).unwrap_or_else(|| info::status(pid, "Name").unwrap_or_default())
}

fn proc_name_of(args: &[String]) -> Option<String> {
    let base = |s: &str| s.rsplit('/').next().unwrap_or(s).to_string();
    let prog = base(args.first()?);
    let word = args.iter().skip(1).find(|a| !a.starts_with('-') && !a.contains(char::is_whitespace) && !a.contains(';') && a.len() < 60).map(|a| base(a));
    let name = match word {
        Some(w) if !w.is_empty() => format!("{prog} {w}"),
        _ => prog,
    };
    Some(name.chars().take(28).collect())
}

/// This machine's memory, in kB: all of it, and what is free to use.
pub(super) fn machine_memory() -> Option<(f64, f64)> {
    let text = std::fs::read_to_string("/proc/meminfo").ok()?;
    let kb = |key: &str| text.lines().find_map(|l| l.strip_prefix(key)?.trim().trim_end_matches(" kB").trim().parse::<f64>().ok());
    Some((kb("MemTotal:")?, kb("MemAvailable:")?))
}

/// This machine's cores.
pub(super) fn cores() -> u32 {
    (unsafe { libc::sysconf(libc::_SC_NPROCESSORS_ONLN) }).max(1) as u32
}

/// The GPU, as nvidia-smi says it, read apart from the window (it takes a
/// moment) and at most every few seconds, while asked for: each process's
/// memory on it (MiB), all its memory, and how busy it is (%). Nothing on a
/// machine without one.
#[derive(Clone, Default)]
pub(super) struct Gpu {
    pub per_pid: HashMap<i32, u64>,
    pub total_mib: u64,
    pub busy: u32,
}

struct GpuRead {
    at: Option<Instant>,
    reading: bool,
    none: bool,
    last: Gpu,
}

static GPU: std::sync::OnceLock<std::sync::Mutex<GpuRead>> = std::sync::OnceLock::new();

pub(super) fn gpu() -> Option<Gpu> {
    let cell = GPU.get_or_init(|| std::sync::Mutex::new(GpuRead { at: None, reading: false, none: false, last: Gpu::default() }));
    let mut g = cell.lock().ok()?;
    if g.none {
        return None;
    }
    if !g.reading && g.at.is_none_or(|t| t.elapsed() >= Duration::from_secs(3)) {
        g.reading = true;
        std::thread::spawn(|| {
            let run = |args: &[&str]| std::process::Command::new("nvidia-smi").args(args).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
            let apps = run(&["--query-compute-apps=pid,used_memory", "--format=csv,noheader,nounits"]);
            let card = run(&["--query-gpu=memory.total,utilization.gpu", "--format=csv,noheader,nounits"]);
            let Some(cell) = GPU.get() else { return };
            let Ok(mut g) = cell.lock() else { return };
            g.reading = false;
            g.at = Some(Instant::now());
            let (Some(apps), Some(card)) = (apps, card) else {
                g.none = true;
                return;
            };
            g.last = parse_gpu(&apps, &card);
        });
    }
    Some(g.last.clone())
}

fn parse_gpu(apps: &str, card: &str) -> Gpu {
    let mut gpu = Gpu::default();
    for l in apps.lines() {
        let mut f = l.split(',').map(str::trim);
        if let (Some(Ok(pid)), Some(Ok(mib))) = (f.next().map(str::parse::<i32>), f.next().map(str::parse::<u64>)) {
            *gpu.per_pid.entry(pid).or_default() += mib;
        }
    }
    // Every card: their memory summed, the busiest.
    for l in card.lines() {
        let mut f = l.split(',').map(str::trim);
        gpu.total_mib += f.next().and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
        gpu.busy = gpu.busy.max(f.next().and_then(|v| v.parse::<u32>().ok()).unwrap_or(0));
    }
    gpu
}

impl App {
    /// The load of pane `id`'s command, read again: its process group's
    /// tree on this machine (another's is not read).
    pub(super) fn sample_load(&mut self, id: PaneId) {
        let Some(group) = self.panes.get(&id).filter(|p| !p.pty.remote()).map(|p| p.pty.foreground_group()).filter(|g| *g > 0) else {
            self.job_load.remove(&id);
            return;
        };
        let hz = (unsafe { libc::sysconf(libc::_SC_CLK_TCK) }).max(1) as f32;
        let now = Instant::now();
        let was: Vec<(i32, u64)> = self.job_load.get(&id).map(|l| l.procs.iter().map(|p| (p.pid, p.ticks)).collect()).unwrap_or_default();
        let dt = self.job_load.get(&id).map_or(0.0, |l| now.duration_since(l.at).as_secs_f32());
        let procs: Vec<Proc> = info::tree(group)
            .into_iter()
            .map(|(_, pid)| {
                let ticks = cpu_ticks(pid);
                let kb = info::status(pid, "VmRSS").map(|v| v.trim_end_matches(" kB").trim().parse::<f64>().unwrap_or(0.0)).unwrap_or(0.0);
                let pct = was.iter().find(|(p, _)| *p == pid).filter(|_| dt > 0.2).map_or(0.0, |(_, t)| ticks.saturating_sub(*t) as f32 / hz / dt * 100.0);
                let name = self.job_load.get(&id).and_then(|l| l.procs.iter().find(|p| p.pid == pid).map(|p| p.name.clone())).unwrap_or_else(|| proc_name(pid));
                Proc { pid, name, ticks, pct, kb }
            })
            .collect();
        let ticks: u64 = procs.iter().map(|p| p.ticks).sum();
        let kb: f64 = procs.iter().map(|p| p.kb).sum();
        let l = self.job_load.entry(id).or_insert(Load { at: now, ticks, pct: 0.0, kb, high: None, procs: Vec::new(), hist: Default::default(), hist_at: now, kb_was: Default::default() });
        if dt > 0.2 {
            l.pct = ticks.saturating_sub(l.ticks) as f32 / hz / dt * 100.0;
            l.at = now;
            l.ticks = ticks;
            l.procs = procs;
        }
        l.kb = kb;
        l.high = if l.pct >= HEAVY_CPU { l.high.or(Some(now)) } else { None };
        if l.hist.is_empty() || now.duration_since(l.hist_at) >= HIST_EVERY {
            l.hist_at = now;
            l.hist.push_back(l.pct);
            while l.hist.len() > HIST_LEN {
                l.hist.pop_front();
            }
            l.kb_was.push_back((now, kb));
            while l.kb_was.front().is_some_and(|(t, _)| now.duration_since(*t) > Duration::from_secs(35)) {
                l.kb_was.pop_front();
            }
        }
    }

    /// Whether its memory has grown by a tenth or more in the last half
    /// minute.
    pub(super) fn climbing(&self, id: PaneId) -> bool {
        self.job_load.get(&id).is_some_and(|l| l.kb_was.front().is_some_and(|(t, kb)| t.elapsed() >= Duration::from_secs(25) && l.kb > kb * 1.1 + 64.0 * 1024.0))
    }

    /// Whether its CPU has kept over HEAVY_CPU for HEAVY_FOR, and since when.
    pub(super) fn busy_since(&self, id: PaneId) -> Option<Instant> {
        self.job_load.get(&id)?.high.filter(|t| t.elapsed() >= HEAVY_FOR)
    }

    /// What a heavy command says beside its clock: its memory past 2 GB,
    /// its CPU kept past 400% for 30 s; nothing for one that is not.
    pub(super) fn heavy(&self, id: PaneId) -> Option<String> {
        let l = self.job_load.get(&id)?;
        let mut said = Vec::new();
        if l.high.is_some_and(|t| t.elapsed() >= HEAVY_FOR) {
            said.push(format!("{:.0}%", l.pct));
        }
        if l.kb >= HEAVY_KB {
            said.push(info::memory(&format!("{} kB", l.kb)));
        }
        (!said.is_empty()).then(|| said.join(" · "))
    }
}
