//! What jot makes of the shell's marks (OSC 133): each command as a
//! block, with a bar beside it in green, red, or amber while it runs, and
//! its exit status and time when that is worth saying; Ctrl Shift Up and
//! Down from prompt to prompt; a notice when a long command ends where you
//! cannot see it; and the command line lifted into an editor of its own.

use super::*;
use crate::vt::ShellEvent;

/// A command run, by the rows it took, counted from the top of the
/// scrollback.
#[derive(Clone, Debug)]
pub struct Block {
    pub row: u64,
    pub end: u64,
    pub exit: Option<i32>,
    pub took: Duration,
    /// Its command line.
    pub command: String,
    /// When it ended, for "3m" in the header's history and its moment of
    /// "done" there.
    pub at: Instant,
    /// The row its output began on (the shell's mark C): where Find and
    /// the Outline look, past the prompt and the line typed.
    pub out: u64,
}

/// The program a command line runs: its first word that is not a
/// setting (X=1), env, sudo or exec, without its folder.
pub fn program_word(command: &str) -> Option<String> {
    let word = command.split_whitespace().find(|w| !w.contains('=') && !matches!(*w, "env" | "sudo" | "exec" | "time" | "nohup"))?;
    Some(word.rsplit('/').next().unwrap_or(word).to_string())
}

/// A command line without the `cd DIR &&` (or `cd DIR;`) it starts with:
/// the folder is said already; what follows is the news.
pub fn without_cd(command: &str) -> &str {
    let mut words = command.trim();
    while let Some(rest) = words.strip_prefix("cd ").and_then(|r| r.split_once("&&").or_else(|| r.split_once(';'))).map(|(_, rest)| rest.trim()) {
        words = rest;
    }
    words
}

/// A time, short: 0.4s, 41s, 12m, 2h 5m.
pub fn short_time(t: Duration) -> String {
    let s = t.as_secs();
    match s {
        0 => format!("{:.1}s", t.as_secs_f32()),
        1..=59 => format!("{s}s"),
        60..=3599 => format!("{}m", s / 60),
        _ if s % 3600 / 60 == 0 => format!("{}h", s / 3600),
        _ => format!("{}h {}m", s / 3600, s % 3600 / 60),
    }
}

#[derive(Default)]
pub struct Shell {
    /// A command has run in it (begun, as its marks say, its old
    /// output played back too), or it was brought back with a past: not
    /// untouched.
    pub used: bool,
    /// The shell has marked its prompts: there is something to build on.
    pub marked: bool,
    pub at_prompt: bool,
    /// Where typing began after the prompt: the cursor at the first key.
    pub input_at: Option<(u16, u64)>,
    /// What is on the command line, as far as the keys
    /// typed tell; None once a key does what cannot be followed (history,
    /// completion, moving along the line).
    pub line: Option<String>,
    /// The line as it was when Enter was pressed, when it was known.
    pub entered: Option<String>,
    /// The shell expanded a history word on the line (!!, !str): what is
    /// on it is what the screen shows, not what was typed.
    pub expanded: bool,
    /// Commands to run, in turn, as each before them ends; held when one
    /// fails.
    pub queue: Vec<String>,
    pub paused: bool,
    /// A prompt came: the next in the queue goes once the shell's line
    /// editor is reading, so that it is not echoed twice.
    pub queue_due: bool,
    /// The queue as the session was last told it.
    pub synced: crate::mux::Queue,
    /// What the pane ran, oldest first: at its prompt, from its command
    /// line, from its queue.
    pub history: Vec<String>,
    /// A command run now, beside the shell: its line, what it printed so
    /// far, and its exit status once it ended.
    pub ran: Option<(String, String, Option<i32>)>,
    /// When the running job was last sent SIGTERM, to send SIGKILL next.
    pub killed_at: Option<Instant>,
    /// /notify: the command running, or the next, told of when it ends.
    pub notify: bool,
    /// The command's end is meant (/restart, Ctrl C pressed in the pane,
    /// /stop, /kill, a queued one sent now): its failing holds nothing.
    pub restarting: bool,
    /// What its program last said of itself, for Activity: working (1),
    /// done (2), waiting on you (3), failed (4); one line saying what; and
    /// since when. Done, waiting and failed go once you are in the pane.
    pub need: Option<(u8, String, Instant)>,
    /// How far along its program says it is (OSC 7501's progress), 0 to
    /// 100, while it works.
    pub progress: Option<u8>,
    /// How many commands have ended in it, for `jot wait`.
    pub ended: usize,
    /// Commands waiting for another pane's command to end (@2 cmd): then
    /// they join this pane's queue.
    pub after: Vec<(PaneId, String)>,
    pub prompt_row: u64,
    /// Where the prompt ends and the line typed begins (OSC 133;B, else
    /// the cursor at the first key), and the prompt's text on that row
    /// before it: when the row no longer starts so (Ctrl R's search), the
    /// line is not where it was (promptchips.rs).
    pub prompt_end: Option<(u16, u64)>,
    pub prompt_shown: String,
    pub running: Option<(Instant, u64, String)>,
    /// The row the running command's output began on (its mark C).
    pub out_row: u64,
    pub blocks: Vec<Block>,
}

impl App {
    /// The pane's cursor, counted from the top of the scrollback.
    fn cursor_row(p: &Pane) -> (u16, u64) {
        p.term.cursor_now()
    }

    /// The shell's marks since last time, made into blocks and notices.
    pub(super) fn shell_events(&mut self, id: PaneId) {
        // Fast path: 99.9%+ of PTY output chunks emit zero shell events; skip
        // pane_label(), cwd(), badge_of(), Instant::now(), and layout walks.
        if !self.panes.get(&id).is_some_and(|p| p.term.has_events()) {
            return;
        }
        // When this happened: now, or when replayed output was printed.
        let now = self.replay_at.unwrap_or_else(Instant::now);
        let shown = self.focused_window && (self.ws().root.contains(id) || self.roam_drawn().contains(&id) || self.popout_of(id).is_some());
        let place = self.pane_label(id);
        // In its pane, or its old output played back on attaching: nothing
        // asks for you.
        let looking = self.focused_window && self.focused() == Some(id) || self.replaying;
        let self_replaying = self.replaying;
        let Some(p) = self.panes.get_mut(&id) else { return };
        let events = p.term.take_events_at();
        if events.is_empty() {
            return;
        }
        let (_, row) = Self::cursor_row(p);
        let mut notices: Vec<(String, String, u32)> = Vec::new();
        let mut prompted = false;
        // Its command ended, and whether it failed: what waits on it goes.
        let mut ended: Option<bool> = None;
        // What /notify asked to be told, whatever the time it took.
        let mut told: Vec<(String, String, u32)> = Vec::new();
        let need_was = p.shell.need.as_ref().map(|n| (n.0, n.1.clone()));
        for (e, at) in events {
            // Where the cursor was as this mark came (the chunk may go on past it).
            let (at_x, row) = at.unwrap_or((0, row));
            // A command begun (not an end: shells mark one before their first
            // prompt too).
            if matches!(e, ShellEvent::Output(_)) {
                p.shell.used = true;
            }
            match e {
                ShellEvent::Prompt => {
                    p.shell.marked = true;
                    prompted = true;
                    p.shell.at_prompt = true;
                    p.shell.input_at = None;
                    p.shell.line = Some(String::new());
                    p.shell.expanded = false;
                    p.shell.prompt_row = row;
                    p.shell.prompt_end = None;
                }
                ShellEvent::Input => {
                    if p.shell.at_prompt {
                        Self::note_prompt_end(p, (at_x, row));
                    }
                }
                ShellEvent::Output(cmd) if p.shell.at_prompt => {
                    p.shell.at_prompt = false;
                    let start = p.shell.input_at.map_or(p.shell.prompt_row, |(_, r)| r);
                    // The command as the shell sent it, else as it was typed, else
                    // as it reads on the screen.
                    let entered = p.shell.entered.take().filter(|e| !e.trim().is_empty());
                    let line = if !cmd.is_empty() { cmd } else { entered.unwrap_or_else(|| Self::typed(p, row)) };
                    p.shell.running = Some((now, start, line));
                    p.shell.out_row = row;
                    // Its caption shows the restart button while it runs.
                    p.full = true;
                }
                ShellEvent::Output(_) => {}
                // A program asking to be looked at: the bell, or a desktop
                // notice; not while you are in its pane.
                ShellEvent::Bell if !looking => {
                    if !p.shell.need.as_ref().is_some_and(|n| n.0 == 3) {
                        p.shell.need = Some((3, String::new(), now));
                    }
                }
                ShellEvent::Notify(title, body) if !looking => {
                    let what = if body.trim().is_empty() { title } else { body };
                    p.shell.need = Some((3, what.trim().to_string(), now));
                }
                ShellEvent::Bell | ShellEvent::Notify(..) => {}
                // What it says it is doing (OSC 7501).
                ShellEvent::Status(..) if self_replaying => {}
                ShellEvent::Status(state, what, progress) => {
                    p.shell.need = match state {
                        1..=4 => Some((state as u8, what, now)),
                        _ => None,
                    };
                    // How far along, while it works: a bar under its header.
                    let was = p.shell.progress;
                    p.shell.progress = (state == 1 && (0..=100).contains(&progress)).then_some(progress as u8);
                    if p.shell.progress != was {
                        p.full = true;
                    }
                }
                ShellEvent::End(exit) => {
                    let Some((started, start, line)) = p.shell.running.take() else { continue };
                    let took = now.saturating_duration_since(started);
                    if std::mem::take(&mut p.shell.notify) {
                        let how = match exit {
                            Some(0) | None => "done".to_string(),
                            Some(n) => format!("failed, exit {n}"),
                        };
                        let color = if exit.is_some_and(|e| e != 0) { 0xE5484D } else { 0x30A46C };
                        told.push((place.clone(), format!("{} · {how} in {}", line.trim(), human(took)), color));
                        p.full = true;
                    }
                    ended = Some(crate::mux::holds_queue(exit));
                    // A failed command holds what is queued behind it; one
                    // stopped (Ctrl C, a signal) does not: what is queued goes.
                    let restarting = std::mem::take(&mut p.shell.restarting);
                    // The session forgets it at the end too: not told again,
                    // which would send it the queue as it was here, the
                    // command it has typed by now still in it, to type twice.
                    p.shell.synced.restarting = false;
                    if crate::mux::holds_queue(exit) && !p.shell.queue.is_empty() && !restarting {
                        p.shell.paused = true;
                    }
                    // Its rows end where the shell said so: the row before the
                    // cursor, or that row itself when the output did not end its
                    // line.
                    let end = if at_x > 0 { row } else { row.saturating_sub(1) }.max(start);
                    let out = p.shell.out_row.max(start).min(end.max(start));
                    p.shell.blocks.push(Block { row: start, end, exit, took, command: line.trim().to_string(), at: now, out });
                    p.shell.ended += 1;
                    p.shell.progress = None;
                    // Every command the pane ran is in its history, however it
                    // was typed: at the prompt, in its command line, queued.
                    let cmd = line.trim().to_string();
                    if !cmd.is_empty() {
                        p.shell.history.retain(|h| *h != cmd);
                        p.shell.history.push(cmd);
                        if p.shell.history.len() > 500 {
                            p.shell.history.remove(0);
                        }
                    }
                    if p.shell.blocks.len() > 2000 {
                        p.shell.blocks.remove(0);
                    }
                    p.full = true;
                    if took >= Duration::from_secs(10) && !shown && !line.trim().is_empty() && told.is_empty() {
                        let how = match exit {
                            Some(0) | None => "done".to_string(),
                            Some(n) => format!("failed, exit {n}"),
                        };
                        let color = if exit.is_some_and(|e| e != 0) { 0xE5484D } else { 0x30A46C };
                        notices.push((place.clone(), format!("{} · {how} in {}", line.trim(), human(took)), color));
                        p.activity = true;
                    }
                }
            }
        }
        // What it said of itself changed: the title bar's bell and tabs, and
        // the sidebar, drawn again.
        if need_was != p.shell.need.as_ref().map(|n| (n.0, n.1.clone())) {
            self.full = true;
            self.side_dirty = true;
            self.redraw();
        }
        // Replayed on attaching: long done, nothing to tell.
        if self.replaying {
            return;
        }
        for (title, body, color) in told.into_iter().chain(notices) {
            self.toast(&title, &body, Some(color), Some(id));
        }
        if let Some(failed) = ended {
            self.release_after(id, failed);
        }
        // Back at a prompt: the next queued command is due; its folder
        // counted as one you have been in (places.rs).
        if prompted {
            if let Some(p) = self.panes.get_mut(&id) {
                p.shell.queue_due = true;
            }
            self.place_seen(id);
            // Nothing running and nothing waiting: the line to type the
            // next one in goes too (the prompt is the place to type), unless
            // something is in it.
            let idle = self.panes.get(&id).is_some_and(|p| p.shell.queue.is_empty() && p.shell.after.is_empty() && p.shell.ran.is_none());
            if idle && self.bar.as_ref().is_some_and(|b| b.pane == id && b.field.text.is_empty() && b.reinsert.is_none()) {
                self.close_bar();
            }
        }
        // A command ended or a prompt came: a `jot wait` on it answered.
        if (prompted || ended.is_some()) && !self.waits.is_empty() {
            self.check_waits();
        }
    }

    /// The text typed at a prompt: from where the typing began (the shell's
    /// mark, else the first key) to the row before `to`, where its output
    /// began.
    fn typed(p: &mut Pane, to: u64) -> String {
        let began = p.shell.input_at.or(p.shell.prompt_end);
        let (x, from) = began.unwrap_or((0, p.shell.prompt_row));
        let last = to.saturating_sub(1).max(from);
        let mut read = |a: (u16, u64), b: (u16, u64)| {
            p.term.select_rows(a, b);
            let text = p.term.selection_text().unwrap_or_default();
            p.term.clear_selection();
            text
        };
        if began.is_some() {
            return read((x, from), (p.cols.saturating_sub(1), last)).trim().to_string();
        }
        // Where the typing began is not known (the shell marks its prompt,
        // not its end, and nothing was typed here: played back on attaching,
        // or another window's keys): the prompt is read with it, a row at a
        // time (a prompt filling its first line runs on into the next, as one
        // line).
        let cols = p.cols.saturating_sub(1);
        let rows: Vec<String> = (from..=last).map(|r| read((0, r), (cols, r))).collect();
        let shown = p.shell.prompt_shown.clone();
        command_of(&rows, &shown)
    }

    /// Where the prompt ends, and its text on that row before it, kept.
    fn note_prompt_end(p: &mut Pane, at: (u16, u64)) {
        let mut cells = Vec::new();
        p.term.screen_row(at.1, p.cols, &mut cells);
        p.shell.prompt_shown = cells.iter().take(at.0 as usize).map(|c| if c.ch == '\0' { ' ' } else { c.ch }).collect();
        p.shell.prompt_end = Some(at);
    }

    fn pane_label(&self, id: PaneId) -> String {
        let name = self.workspaces.iter().find(|w| w.root.contains(id)).map(|w| w.name.clone()).unwrap_or_default();
        let caption = self.panes.get(&id).map(|p| p.caption.clone()).unwrap_or_default();
        if name.is_empty() { caption } else { format!("{name}: {caption}") }
    }

    /// A key is about to go to pane `id`: the first after a prompt marks
    /// where typing began.
    pub(super) fn note_typing(&mut self, id: PaneId) {
        if let Some(p) = self.panes.get_mut(&id) {
            if p.shell.at_prompt && p.shell.input_at.is_none() {
                let at = Self::cursor_row(p);
                p.shell.input_at = Some(at);
                // No mark said where the prompt ends (tcsh): here, then.
                if p.shell.prompt_end.is_none() {
                    Self::note_prompt_end(p, at);
                }
            }
        }
    }

    /// The bars beside the commands in view, and the label of a command
    /// that failed or took a while; drawn after the rows, each time, solid.
    pub(super) fn draw_blocks(&mut self, id: PaneId) {
        let (cw, ch) = (self.fonts.cell_w, self.fonts.cell_h);
        let scale = self.scale;
        let px = |v: f32| (v * scale).round() as i32;
        let Some(p) = self.panes.get(&id) else { return };
        if !p.shell.marked || !self.config.command_bars {
            return;
        }
        let (_, offset, len) = p.term.scrollbar();
        let (content, view, rect, bg) = (p.content, p.view, p.rect, self.cur_theme.bg);
        let cursor = Self::cursor_row(p).1;
        let mut bars: Vec<(u64, u64, u32, Option<String>)> = p
            .shell
            .blocks
            .iter()
            .filter(|b| b.end >= offset && b.row < offset + len)
            .map(|b| {
                let color = if b.exit.is_some_and(|e| e != 0) { 0xE5484D } else { 0x30A46C };
                let label = match (b.exit, b.took.as_secs_f32()) {
                    (Some(e), t) if e != 0 => Some(format!("exit {e} · {}", human(Duration::from_secs_f32(t)))),
                    (_, t) if t >= 2.0 => Some(human(Duration::from_secs_f32(t))),
                    _ => None,
                };
                (b.row, b.end, color, label)
            })
            .collect();
        if let Some((started, start, _)) = &p.shell.running {
            bars.push((*start, cursor, 0xFFC53D, (started.elapsed() >= Duration::from_secs(2)).then(|| format!("running · {}", human(started.elapsed())))));
        }
        let ui = &mut self.fonts.small;
        for (row, end, color, label) in bars {
            let top = content.y + (row.max(offset) - offset) as i32 * ch;
            let bottom = content.y + ((end.min(offset + len - 1) - offset) as i32 + 1) * ch;
            // Only what of it is in view (its grid moved past the pane's top
            // when the pane is shorter than its terminal).
            let row_top = top;
            let (top, bottom) = (top.max(view.y), bottom.min(view.y + view.h));
            if bottom <= top {
                continue;
            }
            let bar = Rect { x: rect.x + px(4.0), y: top + 1, w: px(3.0).max(2), h: (bottom - top - 2).max(1) };
            self.canvas.round_fill(bar, px(2.0), color, 255);
            self.damage.push(bar);
            // The label on the command's own row, at the right, on a chip.
            if let (Some(text), true) = (label, row >= offset && row_top >= view.y) {
                let w = ui.width(&text) + px(10.0);
                let r = Rect { x: content.x + content.w - w, y: row_top + (ch - ui.height - px(4.0)) / 2, w, h: ui.height + px(4.0) };
                self.canvas.round_fill(r, px(4.0), mix(bg, color, 60), 255);
                self.canvas.text(ui, &text, (r.x + px(5.0)) as f32, r.y + px(2.0), mix(color, 0xFFFFFF, 90), r);
                self.damage.push(r);
            }
        }
        let _ = cw;
    }

    /// Ctrl Shift Up and Down: the prompt before or after.
    pub(super) fn jump_prompt(&mut self, by: isize) {
        if let Some(p) = self.focused().and_then(|f| self.panes.get_mut(&f)) {
            p.term.jump_prompt(by);
            p.full = true;
            self.redraw();
        }
    }

    /// The output of the command under the pointer, selected and copied.
    pub(super) fn copy_output_at(&mut self, at: (i32, i32)) {
        let Some((id, cell)) = self.text_at(at) else { return };
        let Some(p) = self.panes.get_mut(&id) else { return };
        if p.term.select_output_at(cell) {
            p.full = true;
            self.copy(false);
            self.copy(true);
            self.redraw();
        }
    }

    /// The command whose rows are at a point of the window: the last one
    /// to start at or above it and not end before it.
    pub(super) fn command_at(&self, at: (i32, i32)) -> Option<String> {
        let (id, (_, row)) = self.text_at(at)?;
        let p = self.panes.get(&id)?;
        // The command running, from its first row to the cursor, else one
        // that ended.
        let running = p.shell.running.as_ref().filter(|(_, start, _)| *start <= row && row <= p.term.cursor_now().1).map(|(_, _, line)| line.clone());
        running.or_else(|| p.shell.blocks.iter().rev().find(|b| b.row <= row && row <= b.end).map(|b| b.command.clone())).filter(|c| !c.trim().is_empty())
    }

    /// The command line under a point, to the clipboard.
    pub(super) fn copy_command_at(&mut self, at: (i32, i32)) {
        if let Some(cmd) = self.command_at(at) {
            self.clip_set(cmd, false);
        }
    }

    /// The command line at a pane's prompt: as followed key by key, else
    /// as it reads on the screen.
    pub(super) fn prompt_line(&mut self, id: PaneId) -> String {
        let Some(p) = self.panes.get_mut(&id) else { return String::new() };
        if let Some(line) = p.shell.line.clone().filter(|_| !p.shell.expanded) {
            return line;
        }
        match p.shell.input_at {
            Some((x, row)) => {
                let (_, cur) = Self::cursor_row(p);
                p.term.select_rows((x, row), (p.cols.saturating_sub(1), cur));
                let t = p.term.selection_text().unwrap_or_default();
                p.term.clear_selection();
                t.replace('\n', "")
            }
            None => String::new(),
        }
    }


}

/// A time as a person says it: 850 ms, 2.3 s, 4m 05s, 1h 02m.
pub fn human(d: Duration) -> String {
    let s = d.as_secs_f64();
    if s < 1.0 {
        format!("{} ms", d.as_millis())
    } else if s < 60.0 {
        format!("{s:.1} s")
    } else if s < 3600.0 {
        format!("{}m {:02}s", (s / 60.0) as u64, s as u64 % 60)
    } else {
        format!("{}h {:02}m", (s / 3600.0) as u64, (s as u64 % 3600) / 60)
    }
}

impl App {
    /// The command under a point, run again: at the prompt, or queued
    /// behind what the pane is running.
    pub(super) fn rerun_at(&mut self, at: (i32, i32)) {
        let (Some(cmd), Some((id, _))) = (self.command_at(at), self.pane_at(at.0, at.1)) else { return };
        self.run_or_queue(id, cmd);
    }

    /// The command under a point, in the editor to change first; what is
    /// made goes to the prompt, or to the pane's command line to queue
    /// when it is busy.
    pub(super) fn edit_command_at(&mut self, at: (i32, i32)) {
        let (Some(cmd), Some((id, _))) = (self.command_at(at), self.pane_at(at.0, at.1)) else { return };
        let busy = !self.pane_waiting(id);
        self.open_editor_with(id, &cmd, busy);
    }
}

/// A command line read off the screen without its prompt's sign: a word
/// of only #, $, %, >, ❯, », λ or → before it.
fn strip_prompt(line: &str) -> &str {
    let mut words = line.splitn(2, char::is_whitespace);
    match (words.next(), words.next()) {
        (Some(first), Some(rest)) if !first.is_empty() && first.chars().all(|c| "#$%>❯»λ→".contains(c)) => rest.trim_start(),
        (Some(first), None) if !first.is_empty() && first.chars().all(|c| "#$%>❯»λ→".contains(c)) => "",
        _ => line,
    }
}

/// The command in the rows of a prompt and what was typed at it: from the
/// last row that starts as the prompt's last line does (as it read the
/// last time it was known, else a sign: "% ", "# ", "$ ", "❯ "), with the
/// rows after it (the command running on past the edge); else the last
/// row with anything on it.
fn command_of(rows: &[String], shown: &str) -> String {
    let shown = shown.trim();
    let after_prompt = |row: &str| -> Option<String> {
        let row = row.trim();
        if let Some(rest) = row.strip_prefix(shown).filter(|_| !shown.is_empty()) {
            return Some(rest.trim_start().to_string());
        }
        let rest = strip_prompt(row);
        (rest.len() != row.len()).then(|| rest.to_string())
    };
    for (k, row) in rows.iter().enumerate().rev() {
        if let Some(first) = after_prompt(row) {
            let more: String = rows[k + 1..].iter().map(|r| r.trim_end()).collect();
            return format!("{first}{more}").trim().to_string();
        }
    }
    let line = rows.iter().rev().map(|r| r.trim()).find(|r| !r.is_empty()).unwrap_or("");
    strip_prompt(line).to_string()
}

#[cfg(test)]
mod prompt_tests {
    use super::{command_of, program_word, short_time, strip_prompt, without_cd};

    #[test]
    fn a_prompt_s_sign_is_not_the_command() {
        assert_eq!(strip_prompt("# claude"), "claude");
        assert_eq!(strip_prompt("$ cargo test --release"), "cargo test --release");
        assert_eq!(strip_prompt("❯ ls -l"), "ls -l");
        assert_eq!(strip_prompt("#"), "");
        assert_eq!(strip_prompt("git commit -m '#1'"), "git commit -m '#1'");
        assert_eq!(strip_prompt("cargo build"), "cargo build");
    }

    /// A prompt of two rows (its first filling the line, so the terminal
    /// takes both for one line), then the command: the command alone.
    #[test]
    fn the_command_is_read_after_the_prompt_row() {
        let rows = |r: &[&str]| r.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(command_of(&rows(&["11:07:11 woodwind ~/scripts/jot main ~4?3      ", "% ls -d /tmp /usr"]), ""), "ls -d /tmp /usr");
        assert_eq!(command_of(&rows(&["-(11:07 skyfall 10.0.0.2 /home/j)-", "# make"]), "#"), "make");
        // As the prompt last read, whatever its sign.
        assert_eq!(command_of(&rows(&["-(11:07 skyfall /home/j)-", "j@skyfall:~> make all"]), "j@skyfall:~>"), "make all");
        // Running on past the edge.
        assert_eq!(command_of(&rows(&["-(11:07)-", "% echo aaaa", "bbbb"]), ""), "echo aaaabbbb");
        // No sign: the last row.
        assert_eq!(command_of(&rows(&["prompt", "cargo build", ""]), ""), "cargo build");
    }

    /// What a pane's header says it is doing: the program, the command
    /// without the cd before it, and the time it took.
    #[test]
    fn a_header_says_the_program_the_command_and_its_time() {
        assert_eq!(program_word("python3 -q").as_deref(), Some("python3"));
        assert_eq!(program_word("RUST_LOG=debug /usr/bin/cargo run").as_deref(), Some("cargo"));
        assert_eq!(program_word("sudo env X=1 nohup claude --resume").as_deref(), Some("claude"));
        assert_eq!(program_word("FOO=1"), None);
        assert_eq!(without_cd("cd /home/me/scripts && ls /nonexistent"), "ls /nonexistent");
        assert_eq!(without_cd("cd a; cd b && make -j8"), "make -j8");
        assert_eq!(without_cd("cd ~/scripts"), "cd ~/scripts");
        assert_eq!(without_cd("  git pull  "), "git pull");
        let t = std::time::Duration::from_millis;
        assert_eq!(short_time(t(400)), "0.4s");
        assert_eq!(short_time(t(41_200)), "41s");
        assert_eq!(short_time(t(12 * 60_000 + 5_000)), "12m");
        assert_eq!(short_time(t(2 * 3_600_000)), "2h");
        assert_eq!(short_time(t(2 * 3_600_000 + 5 * 60_000)), "2h 5m");
    }
}
