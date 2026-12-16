//! A pane's own command line, on Alt ;: a slim box at the bottom of the
//! pane, pushing its text up, that works whatever the pane is running.
//! A command typed in it runs at the prompt when the shell is waiting,
//! or waits its turn behind the command running, and runs at the prompt
//! once that ends: done, or stopped (Ctrl C, a signal); a failure holds
//! it. Ctrl Enter, or ▶ on one in the queue, sends it now: the command
//! running is stopped and it runs next. Each can be taken out (×); with
//! Shift, ▶ runs it beside the shell instead, leaving the command running,
//! in the pane's folder, with $JOB the running job's process group. A
//! `/` opens the slash commands, these among them: /stop and /kill, for
//! the job running.

use super::slash::Row;
use super::*;
use crate::field::TextField;

/// The command line open, for a pane.
pub struct Bar {
    pub pane: PaneId,
    pub field: TextField,
    /// Where in the history ↑ ↓ have got to, None for what is being typed.
    pub back: Option<usize>,
    /// The slash command picked, when a `/` is typed.
    pub selected: usize,
    /// The suggestion picked with ↑ ↓, if any (jobrow.rs).
    pub pick: Option<usize>,
    /// It has the keys. A click outside it gives them back to the pane,
    /// the line staying open (not greedy); a click in it, or Alt ;, takes
    /// them again.
    pub focused: bool,
    /// A waiting command taken back into the line to change (its place in
    /// the queue, and what it was): Enter puts it back there, Esc as it was.
    pub reinsert: Option<(usize, String)>,
    /// How many lines a long command wraps to in its box (as last drawn).
    pub lines: usize,
}

/// What can be clicked on a bar.
#[derive(Clone, Copy, Debug)]
pub enum BarHit {
    /// Opens the bar, from the strip a closed one leaves.
    Open,
    Remove(usize),
    /// A command waiting on another pane, taken out.
    RemoveAfter(usize),
    RunNow(usize),
    /// On a waiting command's item: taken into the line to change; moved
    /// up one; the item itself (held, dragged to reorder).
    Edit(usize),
    Up(usize),
    Item(usize),
    /// Lets a queue held by a failed command go on.
    Resume,
    /// Clears what a command run now printed.
    Dismiss,
    /// The line emptied (×); the line and what waits hidden (⌄).
    Clear,
    Hide,
}

const QUEUE_SHOWN: usize = 5;
const OUTPUT_SHOWN: usize = 10;

impl App {
    fn bar_row_h(&self) -> i32 {
        self.fonts.ui.height + self.px(12.0)
    }

    /// The height of a line of output in the bar.
    fn bar_line_h(&self) -> i32 {
        self.fonts.mono.height + self.px(4.0)
    }

    /// The height the bar is drawn, laid out or floating (computes `running_job_meta` once).
    fn bar_drawn_h(&self, id: PaneId) -> i32 {
        let job = self.running_job_meta(id);
        self.bar_drawn_h_with_job(id, job)
    }

    fn bar_drawn_h_with_job(&self, id: PaneId, job: Option<(super::jobrow::Job, Instant)>) -> i32 {
        let Some(p) = self.panes.get(&id) else { return 0 };
        let s = &p.shell;
        let floats = matches!(job, Some((super::jobrow::Job::Keys { .. }, _)));
        let is_open = self.bar.as_ref().is_some_and(|b| b.pane == id);
        let (hidden, shown) = match job {
            Some((super::jobrow::Job::Prints, since)) => {
                let h = self.job_hidden.contains(&(id, since));
                (h, !h && since.elapsed() >= super::jobrow::ROW_AFTER)
            }
            _ => (false, false),
        };
        let (rows, out) = if is_open {
            let (head, out) = s.ran.as_ref().map_or((0, 0), |(_, text, _)| (1, text.lines().count().clamp(1, OUTPUT_SHOWN)));
            (1 + s.queue.len().min(QUEUE_SHOWN) + s.after.len().min(QUEUE_SHOWN) + head, out)
        } else if floats || hidden {
            (0, 0)
        } else {
            (s.queue.len().min(QUEUE_SHOWN) + s.after.len().min(QUEUE_SHOWN) + usize::from(shown), 0)
        };
        if rows == 0 && out == 0 {
            return 0;
        }
        let box_shown = is_open || (!floats && !hidden && shown);
        let extra = if box_shown {
            let lines = self.bar.as_ref().filter(|b| b.pane == id).map_or(1, |b| b.lines.max(1));
            let queued = !s.queue.is_empty() || !s.after.is_empty();
            self.px(if queued { 16.0 } else { 10.0 }) + (lines as i32 - 1) * (self.fonts.mono.height + self.px(4.0))
        } else {
            0
        };
        rows as i32 * self.bar_row_h() + out as i32 * self.bar_line_h() + self.px(if out > 0 { 14.0 } else { 10.0 }) + extra
    }

    /// Whether the line to type the next command in shows on pane `id`.
    fn bar_box_shown(&self, id: PaneId) -> bool {
        if self.bar.as_ref().is_some_and(|b| b.pane == id) {
            return true;
        }
        matches!(self.running_job_meta(id), Some((super::jobrow::Job::Prints, since)) if since.elapsed() >= super::jobrow::ROW_AFTER && !self.job_hidden.contains(&(id, since)))
    }

    /// The height the bar takes from a pane: none when it floats.
    pub(super) fn bar_height(&self, id: PaneId) -> i32 {
        let job = self.running_job_meta(id);
        if matches!(job, Some((super::jobrow::Job::Keys { .. }, _))) {
            return 0;
        }
        self.bar_drawn_h_with_job(id, job)
    }

    /// Alt ;: the focused pane's command line, open; open but without the
    /// keys, given them; open with them, shut.
    pub(super) fn toggle_bar(&mut self) {
        let mine = self.bar.as_ref().is_some_and(|b| Some(b.pane) == self.focused());
        if let Some(b) = self.bar.as_mut().filter(|b| !b.focused && mine) {
            b.focused = true;
            self.bar_changed();
            return;
        }
        if let Some(b) = self.bar.take() {
            self.forget_ran(b.pane);
        } else {
            let Some(id) = self.focused() else { return };
            self.close_slash();
            self.bar = Some(Bar { pane: id, field: TextField::default(), back: None, selected: 0, pick: None, focused: true, reinsert: None, lines: 1 });
        }
        self.relayout();
        self.full = true;
        self.redraw();
    }

    /// The bar shut: what a finished run printed goes with it.
    fn forget_ran(&mut self, id: PaneId) {
        if let Some(p) = self.panes.get_mut(&id) {
            if p.shell.ran.as_ref().is_some_and(|r| r.2.is_some()) {
                p.shell.ran = None;
            }
        }
    }

    pub(super) fn close_bar(&mut self) {
        if let Some(b) = self.bar.take() {
            self.forget_ran(b.pane);
            self.relayout();
        }
    }

    /// The slash commands for what is typed, when it starts with `/`.
    fn bar_rows_for(&self, text: &str) -> Vec<Row> {
        match text.strip_prefix('/') {
            Some(typed) => self.slash_rows(typed, false),
            None => Vec::new(),
        }
    }

    /// A key while the bar is open: all of them are its.
    pub(super) fn bar_key(&mut self, event: &winit::event::KeyEvent, event_loop: &ActiveEventLoop) {
        let PhysicalKey::Code(code) = event.physical_key else { return };
        let Some(b) = &self.bar else { return };
        // The keyboard went to another pane: the bar goes.
        if Some(b.pane) != self.focused() {
            return self.close_bar();
        }
        let text = b.field.string();
        let rows = self.bar_rows_for(&text);
        // Without a `/`: what the pane ran after this command, and its
        // history, as a list rising from the line (jobrow.rs).
        let offered = if rows.is_empty() { self.bar_suggestions(b.pane, &text) } else { Vec::new() };
        let pick = b.pick.filter(|i| *i < offered.len());
        let at_end = b.field.cursor == b.field.text.len() && b.field.selection().is_none();
        let ghost = self.panes.get(&b.pane).and_then(|p| super::jobrow::ghost(&p.shell.history, &text)).map(str::to_string);
        let set = |app: &mut App, line: &str| {
            if let Some(b) = &mut app.bar {
                b.field = TextField::new(line);
                b.pick = None;
                b.selected = 0;
            }
        };
        match code {
            // A suggestion picked: back to the line first.
            KeyCode::Escape if pick.is_some() => {
                if let Some(b) = &mut self.bar {
                    b.pick = None;
                }
            }
            // A waiting command being changed: back where it was, as it was.
            KeyCode::Escape if b.reinsert.is_some() => return self.queue_put_back(false),
            KeyCode::Escape => return self.close_bar(),
            // ↑ in an empty line, commands waiting: the last one taken
            // back into the line to change (as Claude Code's queue).
            KeyCode::ArrowUp if text.is_empty() && b.reinsert.is_none() && rows.is_empty() && self.panes.get(&b.pane).is_some_and(|p| !p.shell.queue.is_empty()) => {
                let id = b.pane;
                let last = self.panes.get(&id).map_or(0, |p| p.shell.queue.len() - 1);
                return self.queue_take(id, last);
            }
            // ↑ again on a waiting command taken back, unchanged: it goes
            // back where it was and ↑ goes on into the history.
            KeyCode::ArrowUp if pick.is_none() && rows.is_empty() && b.reinsert.as_ref().is_some_and(|(_, c)| *c == text) => {
                self.queue_put_back(false);
                self.bar_history_step(true);
            }
            // ↑ ↓ in an empty line, or one ↑ already filled: back through
            // what was run from here and forth again, in the line, as a
            // shell does (the list rising from it is for what is typed).
            KeyCode::ArrowUp | KeyCode::ArrowDown if pick.is_none() && rows.is_empty() && (text.is_empty() || b.back.is_some()) => {
                self.bar_history_step(code == KeyCode::ArrowUp);
            }
            KeyCode::Enter | KeyCode::NumpadEnter => {
                if let Some(row) = rows.get(b.selected).cloned() {
                    return self.bar_slash(&row, event_loop);
                }
                if let Some(i) = pick {
                    set(self, &offered[i].0);
                }
                return self.bar_submit();
            }
            KeyCode::Tab if pick.is_some() => {
                let line = offered[pick.unwrap_or(0)].0.clone();
                set(self, &line);
            }
            KeyCode::Tab => {
                // The pick's name filled in, and a space after one that
                // takes a word.
                if let Some(row) = rows.get(b.selected) {
                    let name = row.label.strip_suffix(" …").map(|n| format!("/{n} ")).unwrap_or_else(|| format!("/{}", row.label));
                    if let Some(b) = &mut self.bar {
                        b.field = TextField::new(&name);
                        b.selected = 0;
                    }
                }
            }
            KeyCode::ArrowUp | KeyCode::ArrowDown if !rows.is_empty() => {
                if let Some(b) = &mut self.bar {
                    b.selected = if code == KeyCode::ArrowDown { (b.selected + 1).min(rows.len() - 1) } else { b.selected.saturating_sub(1) };
                }
            }
            // Up into the suggestions (the best is nearest the line), down
            // out of them again.
            KeyCode::ArrowUp | KeyCode::ArrowDown if !offered.is_empty() => {
                let n = offered.len();
                if let Some(b) = &mut self.bar {
                    b.pick = match (code, pick) {
                        (KeyCode::ArrowUp, None) => Some(n - 1),
                        (KeyCode::ArrowUp, Some(i)) => Some(i.saturating_sub(1)),
                        (_, Some(i)) if i + 1 < n => Some(i + 1),
                        _ => None,
                    };
                }
            }
            // → at the end of the line: the ghost taken, as fish does.
            KeyCode::ArrowRight if at_end && pick.is_none() && ghost.is_some() && !self.mods.control_key() && !self.mods.alt_key() => {
                let line = format!("{text}{}", ghost.unwrap_or_default());
                set(self, &line);
            }
            KeyCode::ArrowUp | KeyCode::ArrowDown => self.bar_history_step(code == KeyCode::ArrowUp),
            // Ctrl C, as at a prompt: the line cleared; an empty one, the
            // bar shut. With text selected it copies, as it does elsewhere.
            KeyCode::KeyC if self.mods.control_key() && !self.mods.shift_key() && b.field.selection().is_none() => {
                if text.is_empty() {
                    return self.close_bar();
                }
                if let Some(b) = &mut self.bar {
                    b.field = TextField::default();
                    b.back = None;
                    b.selected = 0;
                }
            }
            // A space after !!, !str, !?str or !$: the word made what it
            // stands for, from what the pane ran, as tcsh's magic space.
            KeyCode::Space if !self.mods.control_key() && !self.mods.alt_key() && self.bar_expand() => {}
            _ => {
                let pasted = if self.mods.control_key() && code == KeyCode::KeyV { self.clip_get(false) } else { None };
                let copied: std::cell::RefCell<Option<String>> = std::cell::RefCell::new(None);
                let mods = self.mods;
                if let Some(b) = &mut self.bar {
                    let copied = &copied;
                    if b.field.key(code, mods, event.text.as_deref(), &mut || pasted.clone(), &mut |t| *copied.borrow_mut() = Some(t)) == crate::field::Outcome::Changed {
                        b.selected = 0;
                        b.pick = None;
                        b.back = None;
                    }
                }
                if let Some(t) = copied.into_inner() {
                    self.clip_set(t, false);
                }
            }
        }
        self.bar_changed();
    }

    /// One step back (`up`) through what was run from here, or forth again;
    /// past the newest, the line empty.
    fn bar_history_step(&mut self, up: bool) {
        let Some(b) = &mut self.bar else { return };
        let Some(history) = self.panes.get(&b.pane).map(|p| &p.shell.history) else { return };
        let back = match (up, b.back) {
            (true, None) if !history.is_empty() => Some(history.len() - 1),
            (true, Some(i)) => Some(i.saturating_sub(1)),
            (false, Some(i)) if i + 1 < history.len() => Some(i + 1),
            (false, Some(_)) => None,
            (_, at) => at,
        };
        b.back = back;
        b.field = TextField::new(back.and_then(|i| history.get(i)).map_or("", String::as_str));
        b.pick = None;
    }

    /// The bar drawn again, the pane laid out again if its height changed.
    fn bar_changed(&mut self) {
        let lines = self.bar_lines_now();
        if let Some(b) = &mut self.bar {
            b.lines = lines;
        }
        if let Some(id) = self.bar.as_ref().map(|b| b.pane) {
            if let Some(p) = self.panes.get_mut(&id) {
                p.full = true;
            }
        }
        self.full = true;
        self.relayout();
    }

    /// Whether the pane's shell is waiting at its prompt, so a command can
    /// be typed into it now; without the shell's marks, it is taken to be.
    pub(super) fn pane_waiting(&self, id: PaneId) -> bool {
        self.panes.get(&id).is_some_and(|p| !p.shell.marked || (p.shell.at_prompt && !p.pty.busy()))
    }

    /// Enter: the command run at the prompt, or put in the queue behind
    /// what is running.
    pub(super) fn bar_submit(&mut self) {
        let Some(b) = &self.bar else { return };
        let (id, cmd) = (b.pane, b.field.string().trim().to_string());
        // A waiting command changed: back in its place, while the one
        // running still runs.
        if b.reinsert.is_some() && !self.pane_waiting(id) {
            return self.queue_put_back(true);
        }
        if let Some(b) = &mut self.bar {
            b.reinsert = None;
        }
        // A command ending in /edit: it, in the long-command editor, and
        // back here after.
        if let Some(before) = cmd.strip_suffix("/edit").filter(|b| b.is_empty() || b.ends_with(char::is_whitespace)) {
            let before = before.trim().to_string();
            if !before.is_empty() {
                return self.open_editor_with(id, &before, true);
            }
        }
        if cmd.is_empty() {
            return;
        }
        // @N cmd: waits for pane N's command to end, then runs here. If
        // pane N is not running anything, it runs as any other would.
        let (cmd, after) = match cmd.strip_prefix('@').and_then(|r| r.split_once(char::is_whitespace)) {
            Some((name, rest)) => match self.pane_by_number(name) {
                Some(t) if t != id && !self.pane_waiting(t) => (rest.trim().to_string(), Some(t)),
                Some(_) => (rest.trim().to_string(), None),
                None => {
                    self.toast("No such pane", &format!("@{name}: pane N in this workspace, or W.P"), None, Some(id));
                    return;
                }
            },
            None => (cmd, None),
        };
        if let Some(t) = after {
            if let Some(p) = self.panes.get_mut(&id) {
                p.shell.after.push((t, cmd));
            }
            if let Some(b) = &mut self.bar {
                b.field = TextField::default();
                b.back = None;
            }
            return self.bar_changed();
        }
        let waiting = self.pane_waiting(id);
        // Beside a program that takes the keyboard and runs for hours
        // (claude, a REPL): run now, beside it, rather than queued behind
        // it; Shift queues it all the same. A full-screen one (vim) is
        // waited for.
        let beside = !waiting && !self.mods.shift_key() && !self.mods.control_key() && matches!(self.running_job(id), Some((super::jobrow::Job::Keys { full_screen: false }, ..)));
        let Some(p) = self.panes.get_mut(&id) else { return };
        p.shell.history.retain(|h| *h != cmd);
        p.shell.history.push(cmd.clone());
        if waiting {
            // Whatever was half typed at the prompt goes first (Ctrl U).
            p.pty.write(format!("\x15{cmd}\r").as_bytes());
            p.shell.entered = Some(cmd);
            self.bar = None;
        } else {
            p.shell.queue.push(cmd);
            let last = p.shell.queue.len() - 1;
            if let Some(b) = &mut self.bar {
                b.field = TextField::default();
                b.back = None;
                b.pick = None;
            }
            if beside {
                self.run_now(id, last);
                return self.bar_changed();
            }
            // Ctrl Enter: not behind the command running, but now, as a
            // message sent while one is being answered.
            if self.mods.control_key() {
                return self.send_now(id, last);
            }
        }
        self.bar_changed();
    }

    /// A slash command taken in the bar: it applies to the bar's pane, and
    /// what would go on the command line goes in the bar instead.
    fn bar_slash(&mut self, row: &Row, event_loop: &ActiveEventLoop) {
        let Some(id) = self.bar.as_ref().map(|b| b.pane) else { return };
        // One that takes a word, with none yet: its name in the box.
        if let Some(name) = row.label.strip_suffix(" …") {
            if let Some(b) = &mut self.bar {
                b.field = TextField::new(&format!("/{name} "));
                b.selected = 0;
            }
            return self.bar_changed();
        }
        let label = row.label.clone();
        let (name, arg) = label.split_once(' ').map(|(n, a)| (n.to_string(), a.to_string())).unwrap_or((label.clone(), String::new()));
        let Some(c) = self.slash_commands().into_iter().find(|c| c.name == name) else { return };
        use super::slash::Does;
        let put = |app: &mut App, text: &str| {
            if let Some(b) = &mut app.bar {
                b.field = TextField::new(text);
                b.selected = 0;
            }
            app.bar_changed();
        };
        match c.does {
            Does::Insert(text) => put(self, &text),
            Does::Run(cmd) => {
                put(self, &cmd);
                self.bar_submit();
            }
            other => {
                self.close_bar();
                self.slash_apply(id, other, &arg, event_loop);
            }
        }
    }

    /// The pane's running job's process group, when something other than
    /// the shell has the terminal.
    fn job(&self, id: PaneId) -> Option<libc::pid_t> {
        let p = self.panes.get(&id)?;
        let pgrp = p.pty.foreground_group();
        (pgrp > 0 && pgrp != p.pty.pid).then_some(pgrp)
    }

    /// Ctrl C to the pane, as pressing it there does.
    pub(super) fn stop_job(&mut self, id: PaneId) {
        self.meant_end(id);
        if let Some(p) = self.panes.get(&id) {
            p.pty.write(&[0x03]);
        }
    }

    /// The command running is being stopped by hand (Ctrl C pressed in the
    /// pane, /stop, /kill, a queued one sent now): its end is meant, and
    /// what is queued behind it goes on however it ends, as after its
    /// finishing. Told to the session before the key is, so that it knows
    /// by the time the shell says the command ended.
    pub(super) fn meant_end(&mut self, id: PaneId) {
        let Some(p) = self.panes.get_mut(&id) else { return };
        if p.shell.at_prompt || p.shell.running.is_none() || p.shell.restarting {
            return;
        }
        p.shell.restarting = true;
        p.shell.paused = false;
        self.sync_queue(id);
    }

    /// A queued command sent now (▶, or Ctrl Enter in the bar): to the
    /// front of the queue, and the command running stopped (Ctrl C), so
    /// that it runs next, at the prompt, as any queued one does. With the
    /// shell waiting already, it runs at once.
    pub(super) fn send_now(&mut self, id: PaneId, i: usize) {
        let Some(p) = self.panes.get_mut(&id) else { return };
        if i >= p.shell.queue.len() {
            return;
        }
        let cmd = p.shell.queue.remove(i);
        p.shell.queue.insert(0, cmd);
        p.shell.paused = false;
        if self.pane_waiting(id) {
            self.sync_queue(id);
        } else {
            self.stop_job(id);
        }
        self.bar_changed();
        self.relayout();
    }

    /// The running job killed: SIGTERM, and SIGKILL if asked again within
    /// a few seconds.
    pub(super) fn kill_job(&mut self, id: PaneId) {
        if self.job(id).is_none() {
            return self.toast("Nothing running", "The shell has the pane to itself", None, Some(id));
        }
        self.meant_end(id);
        let Some(p) = self.panes.get_mut(&id) else { return };
        let hard = p.shell.killed_at.is_some_and(|t| t.elapsed() < Duration::from_secs(10));
        let signal = if hard { libc::SIGKILL } else { libc::SIGTERM };
        p.pty.signal(signal, true);
        p.shell.killed_at = Some(Instant::now());
    }

    /// A queued command run now, beside the shell rather than in it: in
    /// the pane's folder, with $JOB its running job's process group. What
    /// it prints is shown in the bar as it comes.
    fn run_now(&mut self, id: PaneId, i: usize) {
        let Some(p) = self.panes.get_mut(&id) else { return };
        if i >= p.shell.queue.len() {
            return;
        }
        let cmd = p.shell.queue.remove(i);
        let cwd = p.pty.cwd().unwrap_or_else(pty::home);
        p.shell.ran = Some((cmd.clone(), String::new(), None));
        let job = self.job(id).map(|g| g.to_string()).unwrap_or_default();
        let (done, proxy) = (self.ran.clone(), self.proxy.clone());
        std::thread::spawn(move || {
            let out = std::process::Command::new("sh").arg("-c").arg(format!("exec 2>&1; {cmd}")).current_dir(cwd).env("JOB", job).stdin(std::process::Stdio::null()).output();
            let (text, status) = match out {
                Ok(o) => (String::from_utf8_lossy(&o.stdout).into_owned(), o.status.code().unwrap_or(-1)),
                Err(e) => (e.to_string(), -1),
            };
            if let Ok(mut d) = done.lock() {
                d.push((id, text, status));
            }
            let _ = proxy.send_event(());
        });
        self.bar_changed();
    }

    /// What commands run now printed, to their bars.
    pub(super) fn collect_ran(&mut self) {
        let finished: Vec<(PaneId, String, i32)> = self.ran.lock().map(|mut d| std::mem::take(&mut *d)).unwrap_or_default();
        if finished.is_empty() {
            return;
        }
        for (id, text, status) in finished {
            if let Some(p) = self.panes.get_mut(&id) {
                if let Some(ran) = &mut p.shell.ran {
                    ran.1 = text;
                    ran.2 = Some(status);
                }
            }
        }
        self.bar_changed();
    }

    /// A click on a bar: true when it was on one.
    pub(super) fn bar_click(&mut self) -> bool {
        let (x, y) = self.pointer;
        let Some((_, id, hit)) = self.bar_hits.iter().rev().find(|(r, _, _)| r.contains(x, y)).cloned() else { return false };
        match hit {
            BarHit::Open => {
                self.set_focus(id);
                if self.bar.as_ref().is_none_or(|b| b.pane != id) {
                    self.bar = None;
                    self.toggle_bar();
                }
            }
            BarHit::Remove(i) => {
                if let Some(p) = self.panes.get_mut(&id) {
                    if i < p.shell.queue.len() {
                        p.shell.queue.remove(i);
                    }
                    if p.shell.queue.is_empty() {
                        p.shell.paused = false;
                    }
                }
                self.bar_changed();
                self.relayout();
            }
            // ▶: sent now, in the shell, the command running stopped; with
            // Shift, run beside the shell instead, leaving it running.
            // ✎: taken out of the queue into the line, to change; Enter puts
            // it back in its place, Esc as it was.
            BarHit::Edit(i) => self.queue_take(id, i),
            // ^: one place earlier.
            BarHit::Up(i) => {
                if let Some(p) = self.panes.get_mut(&id) {
                    if i > 0 && i < p.shell.queue.len() {
                        p.shell.queue.swap(i, i - 1);
                    }
                }
                self.bar_changed();
            }
            // The item held: dragged to another place (queue_drag_move).
            BarHit::Item(i) => {
                self.queue_drag = Some((id, i));
                self.bar_changed();
            }
            BarHit::RunNow(i) if self.mods.shift_key() => self.run_now(id, i),
            BarHit::RunNow(i) => self.send_now(id, i),
            BarHit::RemoveAfter(i) => {
                if let Some(p) = self.panes.get_mut(&id) {
                    if i < p.shell.after.len() {
                        p.shell.after.remove(i);
                    }
                }
                self.bar_changed();
            }
            BarHit::Resume => {
                if let Some(p) = self.panes.get_mut(&id) {
                    p.shell.paused = false;
                }
                // At the prompt already: the next one goes now.
                if self.pane_waiting(id) {
                    self.run_next(id);
                }
                self.bar_changed();
            }
            BarHit::Clear => {
                if let Some(b) = self.bar.as_mut().filter(|b| b.pane == id) {
                    b.field = TextField::default();
                    b.back = None;
                    b.pick = None;
                    b.focused = true;
                }
                self.bar_changed();
            }
            // ⌄: the line and what waits out of the way, while the job runs
            // (the header's menu, or Tab, brings them back); with nothing
            // running, the line shut.
            BarHit::Hide => {
                let typed = self.bar.as_ref().is_some_and(|b| b.pane == id && !b.field.text.is_empty());
                if self.job_row_shown(id) && !typed {
                    self.bar = None;
                    self.hide_job_row(id, true);
                } else {
                    self.close_bar();
                }
                self.full = true;
                self.relayout();
            }
            BarHit::Dismiss => {
                if let Some(p) = self.panes.get_mut(&id) {
                    p.shell.ran = None;
                }
                self.bar_changed();
            }
        }
        true
    }

    /// The next queued command, typed at the prompt.
    pub(super) fn run_next(&mut self, id: PaneId) {
        self.sync_queue(id);
    }

    /// The bar of a pane, or the strip its waiting queue leaves, at the
    /// bottom of the pane above its caption.
    pub(super) fn draw_bar(&mut self, id: PaneId) {
        if self.bar_floats(id) {
            return;
        }
        let h = self.bar_height(id);
        if h == 0 {
            return;
        }
        let Some(p) = self.panes.get(&id) else { return };
        let area = Rect { x: p.rect.x, y: p.rect.y + p.rect.h - h, w: p.rect.w, h };
        self.draw_bar_in(id, area, false);
    }

    /// The command line over a program that takes the keyboard (vim,
    /// claude): floating at the pane's bottom, drawn again each frame over
    /// what changed, the program not resized (jobrow.rs).
    pub(super) fn draw_bar_float(&mut self) {
        let Some(id) = self.bar.as_ref().map(|b| b.pane) else { return };
        if !self.bar_floats(id) {
            return;
        }
        let h = self.bar_drawn_h(id);
        let Some(rect) = self.panes.get(&id).map(|p| p.rect) else { return };
        let m = self.px(10.0);
        let area = Rect { x: rect.x + m, y: rect.y + rect.h - h - m, w: rect.w - 2 * m, h };
        let s = self.px(20.0);
        self.float_save(Rect { x: area.x - s, y: area.y - s, w: area.w + 2 * s, h: area.h + 2 * s });
        let c = self.cur_theme.chrome();
        self.canvas.panel(area, self.px(8.0), c.panel, c.edge);
        self.draw_bar_in(id, area, true);
    }

    fn draw_bar_in(&mut self, id: PaneId, area: Rect, floating: bool) {
        let Some(p) = self.panes.get(&id) else { return };
        let (queue, paused, ran, after) = (p.shell.queue.clone(), p.shell.paused, p.shell.ran.clone(), p.shell.after.clone());
        let ground = if floating { self.cur_theme.chrome().panel } else { p.theme.bg };
        // Each pane waited on, named as @ names it.
        let after: Vec<(String, String)> = after.into_iter().map(|(t, cmd)| (self.pane_number(t), cmd)).collect();
        let busy = !self.pane_waiting(id);
        let c = self.cur_theme.chrome();
        let scale = self.scale;
        let px = |v: f32| (v * scale).round() as i32;
        let (uh, sh) = (self.fonts.ui.height, self.fonts.small.height);
        let row_h = self.bar_row_h();
        let (mh, line_h) = (self.fonts.mono.height, self.bar_line_h());
        let open = self.bar.as_ref().is_some_and(|b| b.pane == id);
        self.bar_hits.retain(|(_, p, _)| *p != id);
        // On the terminal's own ground (QU14 on the "jot: not built yet"
        // canvas): no strip, no line; what waits sits just above the line
        // typed into, as part of the pane.
        if !floating {
            self.canvas.fill(area, ground);
        }
        let pad = px(12.0);
        let mut y = area.y + px(4.0);
        let ib = row_h - px(8.0);
        let (pt_x, pt_y) = self.pointer;
        let dim = mix(ground, c.text, 150);
        let faint = mix(ground, c.text, 90);
        // A small square button, its glyph.
        let button = |app: &mut App, r: Rect, hit: BarHit, icon: char| {
            let lit = r.contains(app.pointer.0, app.pointer.1);
            if lit {
                app.canvas.round_fill(r, px(4.0), mix(ground, c.text, 40), 255);
            }
            app.canvas.icon_in(icon, r, ib * 6 / 10, if lit { c.text } else { mix(ground, c.text, 170) });
            app.bar_hits.push((r, id, hit));
        };
        // What a command run now printed, its last lines.
        if let Some((cmd, text, status)) = ran.as_ref().filter(|_| open) {
            let state = match status {
                None => "running…".to_string(),
                Some(0) => "done".to_string(),
                Some(n) => format!("exit {n}"),
            };
            let head = format!("ran  {cmd}");
            let end = self.canvas.text_fit(&mut self.fonts.small, &head, area.x + pad, y + (row_h - sh) / 2, area.w / 2, dim, area);
            self.canvas.text(&mut self.fonts.small, &state, (end + px(10.0)) as f32, y + (row_h - sh) / 2, faint, area);
            button(self, Rect { x: area.x + area.w - pad - ib, y: y + (row_h - ib) / 2, w: ib, h: ib }, BarHit::Dismiss, crate::canvas::icons::CLOSE);
            y += row_h;
            let lines: Vec<&str> = text.lines().collect();
            let shown = &lines[lines.len().saturating_sub(OUTPUT_SHOWN)..];
            for line in shown.iter().copied().chain(std::iter::once("").take(usize::from(shown.is_empty()))) {
                self.canvas.text_fit(&mut self.fonts.mono, line, area.x + pad, y + (line_h - mh) / 2, area.w - pad * 2, c.text, area);
                y += line_h;
            }
            y += px(6.0);
        }
        // Each waiting command its own item, outlined dashed (not run
        // yet): `$` and the command; under the pointer its edge firms up
        // and Edit, Run now, Move up and Remove show. Held, it is dragged
        // to another place. What waits on another pane says `@N` instead.
        let mut items: Vec<(String, String, Option<usize>, Option<usize>)> = Vec::new();
        for (i, (n, cmd)) in after.iter().enumerate().take(QUEUE_SHOWN) {
            items.push((format!("@{n}"), cmd.clone(), None, Some(i)));
        }
        for (i, cmd) in queue.iter().enumerate().take(QUEUE_SHOWN) {
            items.push(("$".into(), cmd.clone(), Some(i), None));
        }
        let held = self.queue_drag.filter(|(p, _)| *p == id).map(|(_, i)| i);
        for (prefix, cmd, q, a) in items {
            let ih = row_h - px(4.0);
            let iy = y + (row_h - ih) / 2;
            let pw = self.fonts.mono.width(&prefix);
            let cw = self.fonts.mono.width(&cmd);
            let base_w = px(10.0) + pw + px(8.0) + cw + px(10.0);
            let max_w = area.w - pad * 2;
            let probe = Rect { x: area.x + pad, y: iy, w: base_w.min(max_w), h: ih };
            let lit = held.is_some_and(|h| Some(h) == q) || (held.is_none() && Rect { w: base_w + 4 * ib + px(12.0), ..probe }.contains(pt_x, pt_y));
            let acts: Vec<(BarHit, char)> = match (q, a) {
                (Some(i), _) => vec![(BarHit::Edit(i), crate::canvas::icons::PENCIL), (BarHit::RunNow(i), crate::canvas::icons::PLAY), (BarHit::Up(i), crate::canvas::icons::CHEVRON_UP), (BarHit::Remove(i), crate::canvas::icons::CLOSE)],
                (None, Some(i)) => vec![(BarHit::RemoveAfter(i), crate::canvas::icons::CLOSE)],
                _ => Vec::new(),
            };
            let acts_w = if lit { acts.len() as i32 * (ib + px(2.0)) + px(6.0) } else { 0 };
            let r = Rect { w: (base_w + acts_w).min(max_w), ..probe };
            if lit {
                self.canvas.round_fill(r, px(7.0), mix(ground, c.text, 14), 255);
                self.canvas.ring(r, px(7.0), 1, mix(ground, c.text, 90));
            } else {
                self.dashed_ring(r, mix(ground, c.text, 70));
            }
            let ty = iy + (ih - mh) / 2;
            let mut tx = r.x + px(10.0);
            tx = self.canvas.text(&mut self.fonts.mono, &prefix, tx as f32, ty, faint, r) + px(8.0);
            let paused_first = q == Some(0) && paused;
            let room = r.x + r.w - acts_w - px(10.0) - tx;
            self.canvas.text_fit(&mut self.fonts.mono, &cmd, tx, ty, room.max(0), if paused_first { mix(dim, 0xE5484D, 140) } else { dim }, r);
            // The item itself: dragged to reorder; a click opens the line.
            if let Some(i) = q {
                self.bar_hits.push((r, id, BarHit::Item(i)));
            } else {
                self.bar_hits.push((r, id, BarHit::Open));
            }
            if lit {
                let mut bx = r.x + r.w - px(4.0) - acts.len() as i32 * (ib + px(2.0));
                for (hit, icon) in acts {
                    button(self, Rect { x: bx, y: iy + (ih - ib) / 2, w: ib, h: ib }, hit, icon);
                    bx += ib + px(2.0);
                }
            }
            if paused_first {
                self.bar_hits.push((Rect { x: r.x, y: r.y, w: px(10.0) + pw, h: r.h }, id, BarHit::Resume));
            }
            y += row_h;
        }
        // The line typed into: a box a little taller than a row, set off
        // from what waits above it; `$` and what is typed, a long command
        // wrapped onto more lines; at its right ⌄ hides it (with what
        // waits) and × empties it.
        if !self.bar_box_shown(id) {
            self.damage.push(area);
            return;
        }
        if !queue.is_empty() || !after.is_empty() {
            y += px(6.0);
        }
        let (field_w, cols) = self.bar_box_cols(area.w);
        let lines = self.bar.as_ref().filter(|b| b.pane == id).map_or(1, |b| b.lines.max(1));
        let one_h = row_h + px(6.0);
        let wl = mh + px(4.0);
        let boxr = Rect { x: area.x + pad - px(4.0), y: y + px(2.0), w: area.w - 2 * pad + px(8.0), h: one_h + (lines as i32 - 1) * wl };
        let focused_box = self.bar.as_ref().is_some_and(|b| b.pane == id && b.focused);
        self.canvas.round_fill(boxr, px(8.0), mix(ground, 0x000000, 40), 255);
        self.canvas.ring(boxr, px(8.0), 1, if focused_box { mix(ground, c.text, 110) } else { mix(ground, c.text, 55) });
        let top = boxr.y + (one_h - mh) / 2;
        let ty = boxr.y + (one_h - uh) / 2;
        let gx = self.canvas.text(&mut self.fonts.mono, "$", (boxr.x + px(10.0)) as f32, top, faint, boxr) + px(8.0);
        // The whole box opens the line; its buttons, drawn after, win.
        self.bar_hits.push((boxr, id, BarHit::Open));
        let typed_any = self.bar.as_ref().is_some_and(|b| b.pane == id && !b.field.text.is_empty());
        let by = boxr.y + (one_h - ib) / 2;
        let mut bx = boxr.x + boxr.w - px(6.0) - ib;
        button(self, Rect { x: bx, y: by, w: ib, h: ib }, BarHit::Hide, crate::canvas::icons::CHEVRON_DOWN);
        if typed_any {
            bx -= ib + px(2.0);
            button(self, Rect { x: bx, y: by, w: ib, h: ib }, BarHit::Clear, crate::canvas::icons::CLOSE);
        }
        let right = boxr.x + boxr.w - px(6.0) - 2 * (ib + px(2.0)) - px(6.0);
        if !open {
            self.canvas.text(&mut self.fonts.ui, "Next command…", gx as f32, ty, faint, boxr);
            let hint = "Tab to type · Enter queues";
            let hw = self.fonts.small.width(hint);
            if hw * 2 < field_w {
                self.canvas.text(&mut self.fonts.small, hint, (right - hw) as f32, boxr.y + (one_h - sh) / 2, faint, boxr);
            }
            self.damage.push(area);
            return;
        }
        let Some(b) = &self.bar else { return };
        let (field, focused) = (b.field.clone(), b.focused);
        self.bar_area = Some(area);
        // The rest of the newest command starting so, faint after the
        // cursor: → takes it.
        let typed = field.string();
        let at_end = field.cursor == field.text.len() && field.selection().is_none();
        let ghost = if at_end && focused {
            self.panes.get(&id).and_then(|p| super::jobrow::ghost(&p.shell.history, &typed)).map(str::to_string)
        } else {
            None
        };
        use super::jobrow::Job;
        let (hint, place) = match self.running_job(id) {
            Some((Job::Keys { full_screen: true }, _, cmd)) => {
                let prog = commands::program_word(&cmd).unwrap_or(cmd);
                (format!("Runs when {prog} exits · Esc back"), format!("Next command, when {prog} exits"))
            }
            Some((Job::Keys { full_screen: false }, ..)) => ("Enter runs beside · Shift Enter queues".to_string(), "A command to run beside it".to_string()),
            _ if busy => ("Enter queues · Ctrl Enter now".to_string(), "Next command…".to_string()),
            _ => ("Enter runs".to_string(), "A command · / for commands".to_string()),
        };
        let hint = if !focused {
            "Click or Tab to type here".to_string()
        } else if ghost.is_some() {
            format!("→ accept · {hint}")
        } else {
            hint
        };
        // The hint only where the line leaves room for it.
        let used = self.fonts.mono.width_chars(&field.text) + ghost.as_deref().map_or(0, |g| self.fonts.mono.width(g));
        let hw = self.fonts.small.width(&hint);
        if lines == 1 && hw * 2 < field_w && used + hw + px(24.0) < field_w {
            self.canvas.text(&mut self.fonts.small, &hint, (right - hw) as f32, boxr.y + (one_h - sh) / 2, faint, boxr);
        }
        let field_clip = Rect { x: gx, y: boxr.y, w: field_w, h: boxr.h };
        if field.text.is_empty() {
            self.canvas.text_fit(&mut self.fonts.ui, &place, gx, ty, field_w / 2, faint, field_clip);
        }
        // Each line its piece of the text, the selection and the caret
        // where they fall in it.
        let n = field.text.len();
        let sel = field.selection();
        let mut end = gx;
        let starts = wrap_starts(&field.text, cols);
        for (k, &s) in starts.iter().enumerate() {
            let e = starts.get(k + 1).copied().unwrap_or(n);
            let caret_here = focused && (field.cursor >= s && field.cursor < e || (field.cursor == e && k + 1 == starts.len()));
            let mut piece = TextField { text: field.text[s..e].to_vec(), cursor: field.cursor.clamp(s, e) - s, anchor: None };
            if let Some((a, bb)) = sel {
                let (la, lb) = (a.clamp(s, e) - s, bb.clamp(s, e) - s);
                if la < lb {
                    let at_b = field.cursor == bb;
                    piece.anchor = Some(if at_b { la } else { lb });
                    piece.cursor = if at_b { lb } else { la };
                }
            }
            let ly = top + k as i32 * wl;
            end = piece.draw(&mut self.canvas, &mut self.fonts.mono, gx, ly, if focused { c.text } else { dim }, mix(ground, c.text, 60), caret_here, field_clip);
        }
        if let Some(g) = &ghost {
            let ly = top + (starts.len() as i32 - 1) * wl;
            self.canvas.text_fit(&mut self.fonts.mono, g, end + px(1.0), ly, (field_clip.x + field_clip.w - end).max(0), faint, field_clip);
        }
        self.damage.push(area);
        // Where the slash commands rise from: drawn over everything, after
        // the panes, so that what the pane prints does not cover them.
        self.bar_list_at = Some((gx - px(12.0), area.y - px(4.0)));
        self.bar_field = Some((Rect { x: gx, y: boxr.y, w: field_w, h: boxr.h }, gx));
        self.bar_wrap = (cols, top, wl);
    }

    /// The box's room for text, in pixels and characters, in a bar
    /// `area_w` wide: the same for drawing and for laying out.
    fn bar_box_cols(&mut self, area_w: i32) -> (i32, usize) {
        let ib = self.bar_row_h() - self.px(8.0);
        let boxw = area_w - 2 * self.px(12.0) + self.px(8.0);
        let lead = self.px(10.0) + self.fonts.mono.width("$") + self.px(8.0);
        let reserve = self.px(6.0) + 2 * (ib + self.px(2.0)) + self.px(6.0);
        let cw = self.fonts.mono.width("M").max(1);
        let w = (boxw - lead - reserve).max(cw);
        (w, (w / cw).max(1) as usize)
    }

    /// How many lines the open line's text wraps to, for its pane's width.
    fn bar_lines_now(&mut self) -> usize {
        let Some((id, text)) = self.bar.as_ref().map(|b| (b.pane, b.field.text.clone())) else { return 1 };
        let Some(w) = self.panes.get(&id).map(|p| p.rect.w) else { return 1 };
        let w = if self.bar_floats(id) { w - 2 * self.px(10.0) } else { w };
        let (_, cols) = self.bar_box_cols(w);
        wrap_starts(&text, cols).len()
    }

    /// A rounded box outlined in dashes: what is not run yet.
    fn dashed_ring(&mut self, r: Rect, color: u32) {
        let (dash, gap) = (self.px(4.0), self.px(3.0));
        let rad = self.px(7.0);
        let mut x = r.x + rad;
        while x < r.x + r.w - rad {
            let w = dash.min(r.x + r.w - rad - x);
            self.canvas.fill(Rect { x, y: r.y, w, h: 1 }, color);
            self.canvas.fill(Rect { x, y: r.y + r.h - 1, w, h: 1 }, color);
            x += dash + gap;
        }
        let mut y = r.y + rad;
        while y < r.y + r.h - rad {
            let h = dash.min(r.y + r.h - rad - y);
            self.canvas.fill(Rect { x: r.x, y, w: 1, h }, color);
            self.canvas.fill(Rect { x: r.x + r.w - 1, y, w: 1, h }, color);
            y += dash + gap;
        }
        // The corners, whole, their curve.
        for (cx, cy) in [(r.x, r.y), (r.x + r.w - rad, r.y), (r.x, r.y + r.h - rad), (r.x + r.w - rad, r.y + r.h - rad)] {
            let clip_was = self.canvas.clip.replace(Rect { x: cx, y: cy, w: rad, h: rad });
            self.canvas.ring(r, rad, 1, color);
            self.canvas.clip = clip_was;
        }
    }
}

impl App {
    /// The next queued command typed at the prompt, once one is due and
    /// the shell's line editor has the terminal (out of line mode).
    pub(super) fn queue_tick(&mut self, id: PaneId) {
        self.sync_queue(id);
    }

    /// The pane's queue told to the session if it changed here: the
    /// session types each at the prompt when it comes, window or not.
    pub(super) fn sync_queue(&mut self, id: PaneId) {
        let Some(p) = self.panes.get_mut(&id) else { return };
        // Fast path: nothing queued or changed (99.9% of ticks and output chunks).
        if p.shell.paused == p.shell.synced.paused
            && p.shell.restarting == p.shell.synced.restarting
            && p.shell.after.is_empty()
            && p.shell.synced.after.is_empty()
            && p.shell.queue == p.shell.synced.items
        {
            return;
        }
        // In the session's names; waits on a pane on another machine are the
        // window's alone.
        let m = p.pty.machine;
        let after = p.shell.after.iter().map(|(t, c)| (crate::mux::split_id(*t), c)).filter(|((tm, _), _)| *tm == m).map(|((_, t), c)| (t, c.clone())).collect();
        let now = crate::mux::Queue { items: p.shell.queue.clone(), paused: p.shell.paused, after, restarting: p.shell.restarting };
        if now != p.shell.synced {
            p.shell.synced = now.clone();
            p.pty.mux.queue(p.pty.pane, now);
        }
    }

    /// Every pane's queue told, those changed (zero allocation on steady state).
    pub(super) fn sync_queues(&mut self) {
        for p in self.panes.values_mut() {
            if !p.pty.speaks.get() {
                continue;
            }
            if p.shell.queue.is_empty()
                && p.shell.after.is_empty()
                && !p.shell.paused
                && !p.shell.restarting
                && p.shell.synced.items.is_empty()
                && p.shell.synced.after.is_empty()
                && !p.shell.synced.paused
                && !p.shell.synced.restarting
            {
                continue;
            }
            let m = p.pty.machine;
            let after = p.shell.after.iter().map(|(t, c)| (crate::mux::split_id(*t), c)).filter(|((tm, _), _)| *tm == m).map(|((_, t), c)| (t, c.clone())).collect();
            let now = crate::mux::Queue { items: p.shell.queue.clone(), paused: p.shell.paused, after, restarting: p.shell.restarting };
            if now != p.shell.synced {
                p.shell.synced = now.clone();
                p.pty.mux.queue(p.pty.pane, now);
            }
        }
    }

    /// The session typed a queued command at the prompt: out of the
    /// queue here too, and the command its block is named for.
    pub(super) fn queue_ran(&mut self, id: PaneId, cmd: String) {
        let Some(p) = self.panes.get_mut(&id) else { return };
        if let Some(i) = p.shell.queue.iter().position(|c| *c == cmd) {
            p.shell.queue.remove(i);
        }
        p.shell.synced.items = p.shell.queue.clone();
        p.shell.entered = Some(cmd);
        self.full = true;
        self.relayout();
    }
}

impl App {
    /// The pointer over a bar's buttons: the one under it lit, and the
    /// hand. True when it is on one.
    pub(super) fn bar_hover(&mut self, x: i32, y: i32) -> bool {
        let at = self.bar_hits.iter().rposition(|(r, _, _)| r.contains(x, y));
        if at != self.bar_lit {
            for i in [self.bar_lit, at].into_iter().flatten() {
                if let Some(p) = self.bar_hits.get(i).and_then(|(_, id, _)| self.panes.get_mut(id)) {
                    p.full = true;
                }
            }
            self.bar_lit = at;
            self.redraw();
        }
        if at.is_some() {
            if let Some(w) = &self.window {
                w.set_cursor(CursorIcon::Default);
            }
        }
        at.is_some()
    }
}

/// What a history word stands for: `!!` the last command, `!$` its last
/// word, `!?str` the latest with str in it, `!str` the latest starting
/// with str. None when it is not one, or nothing matches.
pub fn expand_bang(word: &str, history: &[String]) -> Option<String> {
    let rest = word.strip_prefix('!')?;
    let last = history.last();
    match rest {
        "" => None,
        "!" => last.cloned(),
        "$" => last.and_then(|l| l.split_whitespace().last()).map(str::to_string),
        _ => match rest.strip_prefix('?') {
            Some(s) => {
                let s = s.trim_end_matches('?');
                history.iter().rev().find(|h| h.contains(s)).cloned()
            }
            None => history.iter().rev().find(|h| h.starts_with(rest)).cloned(),
        },
    }
}

impl App {
    /// The word before the cursor expanded, if it is a history word that
    /// matches, and a space after it. True when it was.
    fn bar_expand(&mut self) -> bool {
        let Some(b) = &self.bar else { return false };
        let history = self.panes.get(&b.pane).map(|p| p.shell.history.clone()).unwrap_or_default();
        let Some(b) = &mut self.bar else { return false };
        let before: String = b.field.text[..b.field.cursor].iter().collect();
        let start = before.rfind(char::is_whitespace).map_or(0, |i| i + 1);
        let Some(with) = expand_bang(&before[start..], &history) else { return false };
        let from = before[..start].chars().count();
        let mut text: Vec<char> = b.field.text[..from].to_vec();
        text.extend(with.chars());
        text.push(' ');
        let cursor = text.len();
        text.extend_from_slice(&b.field.text[b.field.cursor..]);
        b.field.text = text;
        b.field.cursor = cursor;
        b.field.anchor = None;
        b.selected = 0;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::{bar_offers, expand_bang};

    /// Opening the line shows nothing over the pane: its suggestions come
    /// once something is typed, or ↑ goes into them.
    #[test]
    fn suggestions_wait_for_typing() {
        assert!(!bar_offers("", None));
        assert!(bar_offers("g", None));
        assert!(bar_offers("", Some(2)));
    }

    #[test]
    fn bangs() {
        let h: Vec<String> = ["cargo build --release", "git status", "ls -la /tmp"].iter().map(|s| s.to_string()).collect();
        assert_eq!(expand_bang("!!", &h).as_deref(), Some("ls -la /tmp"));
        assert_eq!(expand_bang("!$", &h).as_deref(), Some("/tmp"));
        assert_eq!(expand_bang("!car", &h).as_deref(), Some("cargo build --release"));
        assert_eq!(expand_bang("!?stat", &h).as_deref(), Some("git status"));
        assert_eq!(expand_bang("!nope", &h), None);
        assert_eq!(expand_bang("hello", &h), None);
    }
}

/// Whether the command line shows its suggestions: once something is
/// typed in it, or ↑ has gone into them; not merely for being open.
fn bar_offers(typed: &str, pick: Option<usize>) -> bool {
    !typed.is_empty() || pick.is_some()
}

impl App {
    /// The bar's slash commands, rising from its line, over everything.
    pub(super) fn draw_bar_list(&mut self) {
        let Some(b) = &self.bar else { return };
        if !b.focused {
            return;
        }
        let (id, text, selected, pick) = (b.pane, b.field.string(), b.selected, b.pick);
        let Some((x, y)) = self.bar_list_at else { return };
        let Some(bounds) = self.panes.get(&id).map(|p| p.rect) else { return };
        let rows = self.bar_rows_for(&text);
        if !rows.is_empty() {
            let first = selected.saturating_sub(7);
            self.draw_command_list(&rows, selected, first, x, y, y, true, bounds);
            return;
        }
        // What it offers from the pane's history (jobrow.rs): the best by
        // the line, nothing picked until ↑. Only once something is typed,
        // or ↑ pressed: opening the line alone shows nothing over the pane.
        if !bar_offers(&text, pick) {
            return;
        }
        let offered = self.bar_suggestions(id, &text);
        if offered.is_empty() {
            return;
        }
        let rows: Vec<Row> = offered.into_iter().map(|(cmd, next)| Row { label: cmd, what: String::new(), kind: if next { "suggested" } else { "history" }, bare: true }).collect();
        let first = rows.len().saturating_sub(8);
        self.draw_command_list(&rows, pick.unwrap_or(usize::MAX), first, x, y, y, true, bounds);
    }
}

impl App {
    /// A pane named as @ names it: N, the Nth pane of this workspace, or
    /// W.P, pane P of workspace W, counted from 1 as captions show them.
    pub(super) fn pane_by_number(&self, name: &str) -> Option<PaneId> {
        let (w, p) = match name.split_once('.') {
            Some((w, p)) => (w.parse::<usize>().ok()?.checked_sub(1)?, p),
            None => (self.current, name),
        };
        let mut ids = Vec::new();
        self.workspaces.get(w)?.root.panes(&mut ids);
        ids.get(p.parse::<usize>().ok()?.checked_sub(1)?).copied()
    }

    /// The commands waiting on pane `done`'s command, now it has ended:
    /// into their panes' queues, held if it failed.
    pub(super) fn release_after(&mut self, done: PaneId, failed: bool) {
        let waiting: Vec<PaneId> = self.panes.iter().filter(|(_, p)| p.shell.after.iter().any(|(t, _)| *t == done)).map(|(id, _)| *id).collect();
        for id in waiting {
            let Some(p) = self.panes.get_mut(&id) else { continue };
            let (go, stay): (Vec<_>, Vec<_>) = std::mem::take(&mut p.shell.after).into_iter().partition(|(t, _)| *t == done);
            p.shell.after = stay;
            p.shell.queue.extend(go.into_iter().map(|(_, cmd)| cmd));
            if failed {
                p.shell.paused = true;
            }
            p.shell.queue_due = true;
            p.full = true;
            self.queue_tick(id);
        }
        self.relayout();
    }
}

impl App {
    /// A pane's number as @ takes it: N in this workspace, W.P elsewhere.
    fn pane_number(&self, id: PaneId) -> String {
        for (wi, ws) in self.workspaces.iter().enumerate() {
            let mut ids = Vec::new();
            ws.root.panes(&mut ids);
            if let Some(n) = ids.iter().position(|p| *p == id) {
                return if wi == self.current { format!("{}", n + 1) } else { format!("{}.{}", wi + 1, n + 1) };
            }
        }
        "?".into()
    }
}

impl App {
    /// The bar's text field at a point, and the place in its text there.
    fn bar_field_at(&mut self, x: i32, y: i32) -> Option<usize> {
        let (r, tx) = self.bar_field?;
        if !r.contains(x, y) || self.bar.is_none() {
            return None;
        }
        let b = self.bar.as_ref()?;
        let field = b.field.clone();
        Some(self.bar_index(&field, x - tx, y))
    }

    /// A press in the bar's field, as in a text box: the cursor there;
    /// with Shift, the selection to there; twice, the word; three times,
    /// all. True when it was in the field.
    pub(super) fn bar_field_press(&mut self) -> bool {
        let (x, y) = self.pointer;
        let Some(at) = self.bar_field_at(x, y) else { return false };
        let n = match self.bar_clicks {
            Some((t, n)) if t.elapsed() < Duration::from_millis(400) => n % 3 + 1,
            _ => 1,
        };
        self.bar_clicks = Some((Instant::now(), n));
        let shift = self.mods.shift_key();
        if let Some(b) = &mut self.bar {
            match n {
                2 => b.field.select_word(at),
                3 => b.field.select_all(),
                _ => {
                    b.field.place(at, shift);
                    // A drag from here selects; the anchor stays.
                    b.field.anchor = Some(b.field.anchor.unwrap_or(at));
                }
            }
        }
        self.bar_drag = n == 1;
        self.bar_changed();
        true
    }

    /// The pointer moved: a drag in the field takes the selection along.
    pub(super) fn bar_field_drag(&mut self, x: i32, y: i32) -> bool {
        if !self.bar_drag {
            return false;
        }
        let Some((r, tx)) = self.bar_field else { return false };
        let Some(b) = &self.bar else { return false };
        let field = b.field.clone();
        let dx = x.clamp(r.x, r.x + r.w) - tx;
        let at = self.bar_index(&field, dx, y.clamp(r.y, r.y + r.h - 1));
        if let Some(b) = &mut self.bar {
            if b.field.cursor != at {
                b.field.cursor = at;
                self.bar_changed();
            }
        }
        true
    }

    /// The button let go: a click with no drag leaves no selection.
    pub(super) fn bar_field_release(&mut self) {
        if std::mem::take(&mut self.bar_drag) {
            if let Some(b) = &mut self.bar {
                if b.field.anchor == Some(b.field.cursor) {
                    b.field.anchor = None;
                    self.bar_changed();
                }
            }
        }
    }

    /// The pointer over the field: the text cursor. True when it is.
    pub(super) fn bar_field_hover(&mut self, x: i32, y: i32) -> bool {
        let over = self.bar.is_some() && self.bar_field.is_some_and(|(r, _)| r.contains(x, y));
        if over {
            if let Some(w) = &self.window {
                w.set_cursor(CursorIcon::Text);
            }
        }
        over
    }

    /// A right click in the field: what a text box offers.
    pub(super) fn bar_field_menu(&mut self) -> bool {
        let (x, y) = self.pointer;
        if self.bar_field_at(x, y).is_none() {
            return false;
        }
        let has = self.bar.as_ref().is_some_and(|b| b.field.selection().is_some());
        let c = |label: &str, hint: &str, action| Some(crate::palette::Item { label: label.into(), hint: hint.into(), action });
        use crate::palette::Action;
        let items = vec![
            if has { c("Cut", "Ctrl X", Action::FieldCut) } else { None },
            if has { c("Copy", "Ctrl C", Action::FieldCopy) } else { None },
            c("Paste", "Ctrl V", Action::FieldPaste),
            None,
            c("Select all", "Ctrl A", Action::FieldSelectAll),
        ];
        let items: Vec<_> = items.into_iter().enumerate().filter(|(i, it)| it.is_some() || *i > 0).map(|(_, it)| it).collect();
        self.open_items_menu(items);
        true
    }

    /// What the field's menu chose.
    pub(super) fn bar_field_do(&mut self, action: &crate::palette::Action) {
        use crate::palette::Action;
        match action {
            Action::FieldCut => {
                if let Some(s) = self.bar.as_mut().and_then(|b| b.field.cut()) {
                    self.clip_set(s, false);
                }
            }
            Action::FieldCopy => {
                if let Some(s) = self.bar.as_ref().and_then(|b| b.field.selected()) {
                    self.clip_set(s, false);
                }
            }
            Action::FieldPaste => {
                if let Some(s) = self.clip_get(false) {
                    if let Some(b) = &mut self.bar {
                        b.field.insert(&s);
                    }
                }
            }
            Action::FieldSelectAll => {
                if let Some(b) = &mut self.bar {
                    b.field.select_all();
                }
            }
            _ => return,
        }
        self.bar_changed();
    }
}

impl App {
    /// A command run in a pane: at its prompt when its shell is waiting,
    /// else queued behind what it is running.
    pub(super) fn run_or_queue(&mut self, id: PaneId, cmd: String) {
        let waiting = self.pane_waiting(id);
        let Some(p) = self.panes.get_mut(&id) else { return };
        if waiting {
            p.pty.write(format!("\x15{cmd}\r").as_bytes());
            p.shell.entered = Some(cmd);
        } else {
            p.shell.queue.push(cmd);
            p.full = true;
            self.relayout();
        }
        self.redraw();
    }
}

impl App {
    /// /restart: the running command stopped (Ctrl C) and run again once
    /// the prompt is back; with nothing running, the last one run again.
    pub(super) fn restart(&mut self, id: PaneId) {
        self.restart_with(id, false);
    }

    /// As /restart; `hard` kills the command's processes outright (SIGKILL)
    /// rather than asking with Ctrl C.
    pub(super) fn restart_with(&mut self, id: PaneId, hard: bool) {
        let job = self.job(id);
        let Some(p) = self.panes.get_mut(&id) else { return };
        let running = p.shell.running.as_ref().map(|r| r.2.trim().to_string()).filter(|c| !c.is_empty());
        match running {
            Some(cmd) if !p.shell.at_prompt => {
                // A restart already waiting (Ctrl R, then Ctrl Shift R when that
                // did not stop it) is not queued twice.
                if !(p.shell.restarting && p.shell.queue.first() == Some(&cmd)) {
                    p.shell.queue.insert(0, cmd);
                }
                p.shell.paused = false;
                p.shell.restarting = true;
                match (hard, job) {
                    (true, Some(_)) => p.pty.signal(libc::SIGKILL, true),
                    _ => p.pty.write(&[0x03]),
                }
                p.full = true;
                self.relayout();
            }
            _ => {
                let last = p.shell.blocks.iter().rev().map(|b| b.command.trim().to_string()).find(|c| !c.is_empty());
                if let Some(cmd) = last {
                    self.run_or_queue(id, cmd);
                }
            }
        }
    }
}

impl App {
    /// Ctrl R and Ctrl Shift R: true when they were jot's, not the
    /// program's.
    pub(super) fn reload_key(&mut self, hard: bool) -> bool {
        let Some(id) = self.focused() else { return false };
        let ours = self.panes.get(&id).is_some_and(|p| p.shell.marked && !p.term.alt_screen());
        if ours {
            self.restart_with(id, hard);
        }
        ours
    }
}

impl App {
    /// Waiting command `i` of pane `id` taken back into its line, to change
    /// (✎, or ↑ in an empty line for the last): out of the queue; Enter
    /// puts it back where it was, Esc as it was.
    pub(super) fn queue_take(&mut self, id: PaneId, i: usize) {
        let Some(cmd) = self.panes.get_mut(&id).and_then(|p| (i < p.shell.queue.len()).then(|| p.shell.queue.remove(i))) else { return };
        self.set_focus(id);
        if self.bar.as_ref().is_none_or(|b| b.pane != id) {
            self.bar = None;
            self.toggle_bar();
        }
        if let Some(b) = &mut self.bar {
            b.field = TextField::new(&cmd);
            b.focused = true;
            b.back = None;
            b.pick = None;
            b.reinsert = Some((i, cmd));
        }
        self.bar_changed();
    }

    /// The command taken back to change, put back where it was (`edited`:
    /// as the line has it now; else as it was).
    pub(super) fn queue_put_back(&mut self, edited: bool) {
        let Some(b) = &mut self.bar else { return };
        let Some((i, was)) = b.reinsert.take() else { return };
        let cmd = if edited { b.field.string().trim().to_string() } else { was };
        b.field = TextField::default();
        let id = b.pane;
        if !cmd.is_empty() {
            if let Some(p) = self.panes.get_mut(&id) {
                let at = i.min(p.shell.queue.len());
                p.shell.queue.insert(at, cmd);
            }
        }
        self.bar_changed();
    }

    /// A waiting command's item held and the pointer moved: past another
    /// item's middle, the two change places. True while one is held.
    pub(super) fn queue_drag_move(&mut self, y: i32) -> bool {
        let Some((id, i)) = self.queue_drag else { return false };
        let items: Vec<(Rect, usize)> = self.bar_hits.iter().filter(|(_, p, _)| *p == id).filter_map(|(r, _, h)| if let BarHit::Item(k) = h { Some((*r, *k)) } else { None }).collect();
        let to = items.iter().find(|(r, k)| *k != i && y >= r.y && y < r.y + r.h).map(|(_, k)| *k);
        if let Some(j) = to {
            if let Some(p) = self.panes.get_mut(&id) {
                if i < p.shell.queue.len() && j < p.shell.queue.len() {
                    let cmd = p.shell.queue.remove(i);
                    p.shell.queue.insert(j, cmd);
                }
            }
            self.queue_drag = Some((id, j));
            self.bar_changed();
        }
        true
    }

    /// The held item let go: where it is now, it stays. True when one was.
    pub(super) fn queue_drag_end(&mut self) -> bool {
        if self.queue_drag.take().is_none() {
            return false;
        }
        self.bar_changed();
        true
    }
}

impl App {
    /// The place in the open line's text at `dx` from where its lines
    /// start, on the line at `y` (a long command wraps).
    fn bar_index(&mut self, field: &TextField, dx: i32, y: i32) -> usize {
        let (cols, top, lh) = self.bar_wrap;
        let n = field.text.len();
        let starts = wrap_starts(&field.text, cols);
        let k = ((((y - top).max(0)) / lh.max(1)) as usize).min(starts.len() - 1);
        let s = starts[k];
        let e = starts.get(k + 1).copied().unwrap_or(n);
        let piece = TextField { text: field.text[s..e].to_vec(), cursor: 0, anchor: None };
        // At the end of a broken line, its last place (not the next line's first).
        let i = piece.index_at(&mut self.fonts.mono, dx);
        s + if k + 1 < starts.len() { i.min(e - s - 1) } else { i }
    }

    /// The tooltip on the next-command line's buttons.
    pub(super) fn bar_tip(&self) -> Option<(Rect, String)> {
        let (x, y) = self.pointer;
        let (r, _, hit) = self.bar_hits.iter().rev().find(|(r, _, _)| r.contains(x, y))?;
        let words = match hit {
            BarHit::Edit(_) => "Edit  ·  ↑ in the empty line for the last",
            BarHit::RunNow(_) => "Run now  ·  stops what runs  ·  Shift: beside it",
            BarHit::Up(_) => "Move up",
            BarHit::Remove(_) | BarHit::RemoveAfter(_) => "Remove",
            BarHit::Clear => "Clear",
            BarHit::Hide => "Hide  ·  Tab brings it back",
            BarHit::Dismiss => "Dismiss",
            BarHit::Resume => "Go on",
            BarHit::Open | BarHit::Item(_) => return None,
        };
        Some((*r, words.to_string()))
    }
}

/// Where each line of a long command starts, `cols` characters a line at
/// most, broken after a space where there is one (else mid-word).
pub(super) fn wrap_starts(text: &[char], cols: usize) -> Vec<usize> {
    let cols = cols.max(1);
    let mut starts = vec![0];
    let mut s = 0;
    while text.len() - s > cols {
        let window = &text[s..s + cols + 1];
        let cut = window.iter().rposition(|c| *c == ' ').filter(|i| *i > 0).map_or(s + cols, |i| s + i + 1);
        starts.push(cut);
        s = cut;
    }
    starts
}

#[cfg(test)]
mod wrap_tests {
    use super::wrap_starts;
    #[test]
    fn wraps_at_spaces() {
        let t: Vec<char> = "aaa bbb ccc".chars().collect();
        assert_eq!(wrap_starts(&t, 5), vec![0, 4, 8]);
        assert_eq!(wrap_starts(&t, 20), vec![0]);
        let t: Vec<char> = "abcdefgh".chars().collect();
        assert_eq!(wrap_starts(&t, 3), vec![0, 3, 6]);
        assert_eq!(wrap_starts(&[], 3), vec![0]);
    }
}
