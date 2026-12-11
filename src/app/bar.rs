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
}

/// What can be clicked on a bar.
#[derive(Clone, Copy, Debug)]
pub enum BarHit {
    /// Opens the bar, from the strip a closed one leaves.
    Open,
    /// On the job's row (jobrow.rs): Ctrl C to it (with Shift, killed);
    /// the command line opened; the row hidden; the command run again;
    /// told when it ends.
    Stop,
    Next,
    Hide,
    Restart,
    Notify,
    Remove(usize),
    /// A command waiting on another pane, taken out.
    RemoveAfter(usize),
    RunNow(usize),
    /// Lets a queue held by a failed command go on.
    Resume,
    /// Clears what a command run now printed.
    Dismiss,
}

const QUEUE_SHOWN: usize = 5;
const OUTPUT_SHOWN: usize = 10;

impl App {
    fn bar_row_h(&self) -> i32 {
        self.fonts.ui.height + self.px(8.0)
    }

    /// The job's row (jobrow.rs), a little taller than the bar's own.
    fn job_row_h(&self) -> i32 {
        self.bar_row_h() + self.px(10.0)
    }

    /// The rows the bar takes at the bottom of a pane: its own rows (the
    /// strip a waiting queue leaves, or the open bar's), the lines of
    /// output it shows, which are set closer, as a terminal's, and whether
    /// the job's row is on top. Over a program that takes the keyboard,
    /// nothing but the open bar, which floats.
    fn bar_rows(&self, id: PaneId) -> (usize, usize, bool) {
        let Some(p) = self.panes.get(&id) else { return (0, 0, false) };
        let s = &p.shell;
        let floats = self.bar_floats(id);
        if self.bar.as_ref().is_some_and(|b| b.pane == id) {
            let (head, out) = s.ran.as_ref().map_or((0, 0), |(_, text, _)| (1, text.lines().count().clamp(1, OUTPUT_SHOWN)));
            let job = matches!(self.running_job(id), Some((super::jobrow::Job::Prints, ..)));
            (1 + s.queue.len().min(QUEUE_SHOWN) + s.after.len().min(QUEUE_SHOWN) + head, out, job)
        } else if floats || self.job_row_hidden(id) {
            // Hidden (⌄): its queue goes with the row; the header says how
            // many wait.
            (0, 0, false)
        } else {
            (s.queue.len().min(QUEUE_SHOWN) + s.after.len().min(QUEUE_SHOWN), 0, self.job_row_shown(id))
        }
    }

    /// The height of a line of output in the bar.
    fn bar_line_h(&self) -> i32 {
        self.fonts.mono.height + self.px(4.0)
    }

    /// The height the bar is drawn, laid out or floating.
    fn bar_drawn_h(&self, id: PaneId) -> i32 {
        match self.bar_rows(id) {
            (0, 0, false) => 0,
            (rows, out, job) => rows as i32 * self.bar_row_h() + out as i32 * self.bar_line_h() + self.px(if out > 0 { 12.0 } else { 6.0 }) + if job { self.job_row_h() } else { 0 },
        }
    }

    /// The height the bar takes from a pane: none when it floats.
    pub(super) fn bar_height(&self, id: PaneId) -> i32 {
        if self.bar_floats(id) {
            return 0;
        }
        self.bar_drawn_h(id)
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
            self.bar = Some(Bar { pane: id, field: TextField::default(), back: None, selected: 0, pick: None, focused: true });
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
            KeyCode::Escape => return self.close_bar(),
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
            KeyCode::ArrowUp | KeyCode::ArrowDown => {
                // Back through what was run from here, and forth again.
                let history = self.panes.get(&b.pane).map(|p| p.shell.history.clone()).unwrap_or_default();
                if let Some(b) = &mut self.bar {
                    let back = match (code, b.back) {
                        (KeyCode::ArrowUp, None) if !history.is_empty() => Some(history.len() - 1),
                        (KeyCode::ArrowUp, Some(i)) => Some(i.saturating_sub(1)),
                        (KeyCode::ArrowDown, Some(i)) if i + 1 < history.len() => Some(i + 1),
                        (KeyCode::ArrowDown, Some(_)) => None,
                        (_, at) => at,
                    };
                    b.back = back;
                    b.field = TextField::new(back.and_then(|i| history.get(i)).map_or("", String::as_str));
                }
            }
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
                    }
                }
                if let Some(t) = copied.into_inner() {
                    self.clip_set(t, false);
                }
            }
        }
        self.bar_changed();
    }

    /// The bar drawn again, the pane laid out again if its height changed.
    fn bar_changed(&mut self) {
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
        let Some((_, id, hit)) = self.bar_hits.iter().find(|(r, _, _)| r.contains(x, y)).cloned() else { return false };
        match hit {
            BarHit::Open => {
                self.set_focus(id);
                if self.bar.as_ref().is_none_or(|b| b.pane != id) {
                    self.bar = None;
                    self.toggle_bar();
                }
            }
            BarHit::Stop if self.mods.shift_key() => self.kill_job(id),
            BarHit::Stop => self.stop_job(id),
            BarHit::Next => {
                self.set_focus(id);
                if self.bar.as_ref().is_none_or(|b| b.pane != id) {
                    self.bar = None;
                    self.toggle_bar();
                }
            }
            BarHit::Hide => self.hide_job_row(id, true),
            BarHit::Restart => self.restart(id),
            BarHit::Notify => {
                let on = self.panes.get(&id).is_some_and(|p| p.shell.notify);
                self.set_notify(id, !on);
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
        self.canvas.panel(area, self.px(8.0), c.panel, self.cur_accent);
        self.draw_bar_in(id, area, true);
    }

    fn draw_bar_in(&mut self, id: PaneId, area: Rect, floating: bool) {
        let Some(p) = self.panes.get(&id) else { return };
        let (queue, paused, ran, after) = (p.shell.queue.clone(), p.shell.paused, p.shell.ran.clone(), p.shell.after.clone());
        let history = p.shell.history.clone();
        // Each pane waited on, named as @ names it.
        let after: Vec<(String, String)> = after.into_iter().map(|(t, cmd)| (self.pane_number(t), cmd)).collect();
        let busy = !self.pane_waiting(id);
        let c = self.cur_theme.chrome();
        let accent = self.cur_accent;
        let scale = self.scale;
        let px = |v: f32| (v * scale).round() as i32;
        let (uh, sh) = (self.fonts.ui.height, self.fonts.small.height);
        let row_h = self.bar_row_h();
        let (mh, line_h) = (self.fonts.mono.height, self.bar_line_h());
        let open = self.bar.as_ref().is_some_and(|b| b.pane == id);
        self.bar_hits.retain(|(_, p, _)| *p != id);
        if !floating {
            self.canvas.fill(area, c.side);
            self.canvas.fill(Rect { h: 1, ..area }, c.edge);
        }
        let pad = px(12.0);
        let mut y = area.y + px(4.0);
        let ib = row_h - px(8.0);
        // The job's row on top (jobrow.rs): in the dock, with its Restart
        // and Notify; alone, with + Next.
        let (_, _, job) = self.bar_rows(id);
        if job {
            let jh = self.job_row_h();
            self.draw_job_row(id, Rect { x: area.x, y: area.y, w: area.w, h: jh }, open);
            y = area.y + jh;
            if open || !queue.is_empty() || !after.is_empty() {
                self.canvas.fill(Rect { x: area.x, y: y - 1, w: area.w, h: 1 }, mix(c.edge, c.side, 120));
            }
        }
        // A small square button at the right of a row, with its glyph.
        let button = |app: &mut App, x: i32, y: i32, hit: BarHit, play: bool| {
            let r = Rect { x, y: y + (row_h - ib) / 2, w: ib, h: ib };
            let lit = r.contains(app.pointer.0, app.pointer.1);
            if lit {
                // A soft circle of the button's own color: accent to run, red to
                // take out.
                app.canvas.round_fill(r, ib / 2, if play { accent } else { 0xE5484D }, 48);
            }
            let (icon, on) = if play { (crate::canvas::icons::PLAY, accent) } else { (crate::canvas::icons::CLOSE, 0xE5484D) };
            app.canvas.icon_in(icon, r, ib * 6 / 10, if lit { on } else { c.dim });
            app.bar_hits.push((r, id, hit));
        };
        if !open {
            // The strip: each command waiting, a row each with its ×; a
            // click on one opens the bar.
            let mut rows: Vec<(String, String, BarHit, bool)> = Vec::new();
            for (i, (n, cmd)) in after.iter().enumerate() {
                rows.push((format!("@{n}"), cmd.clone(), BarHit::RemoveAfter(i), false));
            }
            for (i, cmd) in queue.iter().enumerate() {
                let label = format!("{}", i + 1);
                rows.push((label.into(), cmd.clone(), BarHit::Remove(i), i == 0 && paused));
            }
            for (label, cmd, remove, red) in rows.into_iter().take(QUEUE_SHOWN * 2) {
                let (bg, fg) = if label.starts_with('@') { (c.hover, accent) } else { self.badge_colors(label == "1", red) };
                let end = self.queue_badge(area.x + pad, y + row_h / 2, &label, bg, fg);
                let room = area.x + area.w - pad - ib - px(8.0) - (end + px(10.0));
                self.canvas.text_fit(&mut self.fonts.ui, &cmd, end + px(10.0), y + (row_h - uh) / 2, room, c.text, area);
                self.bar_hits.push((Rect { x: area.x, y, w: area.w - pad - ib - px(4.0), h: row_h }, id, BarHit::Open));
                button(self, area.x + area.w - pad - ib, y, remove, false);
                y += row_h;
            }
            self.damage.push(area);
            return;
        }
        // What a command run now printed, its last lines.
        if let Some((cmd, text, status)) = &ran {
            let state = match status {
                None => "running…".to_string(),
                Some(0) => "done".to_string(),
                Some(n) => format!("exit {n}"),
            };
            let head = format!("ran  {cmd}");
            let end = self.canvas.text_fit(&mut self.fonts.small, &head, area.x + pad, y + (row_h - sh) / 2, area.w / 2, c.dim, area);
            self.canvas.text(&mut self.fonts.small, &state, (end + px(10.0)) as f32, y + (row_h - sh) / 2, if status.is_some_and(|s| s != 0) { 0xE5484D } else { c.faint }, area);
            button(self, area.x + area.w - pad - ib, y, BarHit::Dismiss, false);
            y += row_h;
            let lines: Vec<&str> = text.lines().collect();
            let shown = &lines[lines.len().saturating_sub(OUTPUT_SHOWN)..];
            for line in shown.iter().copied().chain(std::iter::once("").take(usize::from(shown.is_empty()))) {
                self.canvas.text_fit(&mut self.fonts.mono, line, area.x + pad, y + (line_h - mh) / 2, area.w - pad * 2, c.text, area);
                y += line_h;
            }
            y += px(6.0);
        }
        // What waits on another pane, each with remove.
        for (i, (n, cmd)) in after.iter().enumerate().take(QUEUE_SHOWN) {
            let (bg, fg) = (c.hover, accent);
            let end = self.queue_badge(area.x + pad, y + row_h / 2, &format!("@{n}"), bg, fg);
            let room = area.x + area.w - pad - ib - px(8.0) - (end + px(10.0));
            self.canvas.text_fit(&mut self.fonts.ui, cmd, end + px(10.0), y + (row_h - uh) / 2, room, c.text, area);
            button(self, area.x + area.w - pad - ib, y, BarHit::RemoveAfter(i), false);
            y += row_h;
        }
        // The queue, each with run now and remove.
        // ▶ at the left (run it now), as a pin has it; then its place in
        // the queue and the command; × at the right.
        for (i, cmd) in queue.iter().enumerate().take(QUEUE_SHOWN) {
            button(self, area.x + pad - px(4.0), y, BarHit::RunNow(i), true);
            let (bg, fg) = self.badge_colors(i == 0, i == 0 && paused);
            let start = area.x + pad - px(4.0) + ib + px(6.0);
            let end = self.queue_badge(start, y + row_h / 2, &format!("{}", i + 1), bg, fg);
            let room = area.x + area.w - pad - ib - px(8.0) - (end + px(10.0));
            self.canvas.text_fit(&mut self.fonts.mono, cmd, end + px(10.0), y + (row_h - mh) / 2, room, c.text, area);
            button(self, area.x + area.w - pad - ib, y, BarHit::Remove(i), false);
            if i == 0 && paused {
                self.bar_hits.push((Rect { x: start, y, w: end - start + px(4.0), h: row_h }, id, BarHit::Resume));
            }
            y += row_h;
        }
        // The line typed into.
        let Some(b) = &self.bar else { return };
        let (field, selected, focused) = (b.field.clone(), b.selected, b.focused);
        self.bar_area = Some(area);
        let ty = y + (row_h - uh) / 2;
        let gx = self.canvas.text(&mut self.fonts.ui, "›", (area.x + pad) as f32, ty, accent, area) + px(8.0);
        // The rest of the newest command starting so, faint after the
        // cursor: → takes it.
        let typed = field.string();
        let at_end = field.cursor == field.text.len() && field.selection().is_none();
        let ghost = super::jobrow::ghost(&history, &typed).filter(|_| at_end && focused).map(str::to_string);
        use super::jobrow::Job;
        let (hint, place) = match self.running_job(id) {
            Some((Job::Keys { full_screen: true }, _, cmd)) => {
                let prog = commands::program_word(&cmd).unwrap_or(cmd);
                (format!("Runs when {prog} exits · Esc back"), format!("Queue a command for when {prog} exits · / for commands"))
            }
            Some((Job::Keys { full_screen: false }, ..)) => ("Enter runs beside · Shift Enter queues".to_string(), "Run a command beside it · / for commands".to_string()),
            _ if busy => ("Enter queues · Ctrl Enter now".to_string(), "Queue a command to run when this one ends · / for commands".to_string()),
            _ => ("Enter runs".to_string(), "Run a command · / for commands".to_string()),
        };
        let hint = if !focused {
            "Click or Alt ; to type here".to_string()
        } else if ghost.is_some() {
            format!("→ accept · {hint}")
        } else {
            hint
        };
        // In a narrow pane the line comes first: no hint where it would
        // take half of it.
        let hint = if self.fonts.small.width(&hint) * 2 > area.w - pad * 2 { String::new() } else { hint };
        let hw = self.fonts.small.width(&hint);
        let field_clip = Rect { x: gx, y, w: area.x + area.w - pad - hw - px(12.0) - gx, h: row_h };
        if field.text.is_empty() {
            self.canvas.text_fit(&mut self.fonts.ui, &place, gx, ty, field_clip.w, c.faint, field_clip);
        }
        let end = field.draw(&mut self.canvas, &mut self.fonts.ui, gx, ty, if focused { c.text } else { c.dim }, mix(accent, c.side, 140), focused, field_clip);
        if let Some(g) = &ghost {
            self.canvas.text_fit(&mut self.fonts.ui, g, end + px(1.0), ty, (field_clip.x + field_clip.w - end).max(0), c.faint, field_clip);
        }
        self.canvas.text(&mut self.fonts.small, &hint, (area.x + area.w - pad - hw) as f32, y + (row_h - sh) / 2, c.faint, area);
        self.damage.push(area);
        // Where the slash commands rise from: drawn over everything, after
        // the panes, so that what the pane prints does not cover them.
        self.bar_list_at = Some((gx - px(12.0), area.y - px(4.0)));
        self.bar_field = Some((field_clip, gx));
        let _ = selected;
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

    /// Every pane's queue told, those changed.
    pub(super) fn sync_queues(&mut self) {
        let ids: Vec<PaneId> = self.panes.keys().copied().collect();
        for id in ids {
            self.sync_queue(id);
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
        let at = self.bar_hits.iter().position(|(r, _, _)| r.contains(x, y));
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
        Some(field.index_at(&mut self.fonts.ui, x - tx))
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
        let at = field.index_at(&mut self.fonts.ui, dx);
        let _ = y;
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
    /// A queued command's place, as a small round badge: its number in the
    /// queue, or @N for one waiting on pane N. Returns where it ends.
    fn queue_badge(&mut self, x: i32, mid: i32, text: &str, bg: u32, fg: u32) -> i32 {
        let h = self.fonts.small.height + self.px(4.0);
        let w = (self.fonts.small.width(text) + self.px(10.0)).max(h);
        let r = Rect { x, y: mid - h / 2, w, h };
        self.canvas.round_fill(r, h / 2, bg, 255);
        let tw = self.fonts.small.width(text);
        let sh = self.fonts.small.height;
        self.canvas.text(&mut self.fonts.small, text, (r.x + (w - tw) / 2) as f32, r.y + (h - sh) / 2, fg, r);
        r.x + r.w
    }

    /// The colors of a queue badge: the next to run in the accent, a held
    /// one red, the rest quiet.
    fn badge_colors(&self, first: bool, held: bool) -> (u32, u32) {
        let c = self.cur_theme.chrome();
        match (first, held) {
            (true, true) => (0xE5484D, 0xFFFFFF),
            (true, false) => (self.cur_accent, crate::canvas::on(self.cur_accent)),
            _ => (c.hover, c.dim),
        }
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
