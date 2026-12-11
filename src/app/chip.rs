//! The command chip at the right of a pane's header (R1 on the "jot: pane
//! header" canvas): the command running, its clock and a ⌄; for a moment
//! after it ends ✓ or ✗ and how long; then the ⌄ alone. A click lists the
//! pane's commands, newest first, each with Copy, Output, Go to, Rerun; a
//! right click what can be done to the one running (Stop, Restart, Pause,
//! Kill, Notify, Queue next, Tee to file, Copy, Copy output), or, at the
//! prompt, to the last. Labels kept short, as asked.

use super::overlay::{Menu, MenuHead};
use super::*;
use crate::palette::{Action, Item};

/// How many of a pane's commands its ⌄ lists.
const LISTED: usize = 20;

impl App {
    /// The chip clicked: the pane's commands, newest first, under it.
    pub(super) fn chip_history(&mut self, id: PaneId, under: Rect) {
        let Some(p) = self.panes.get(&id) else { return };
        let item = |label: &str, action| Some(Item { label: label.into(), hint: String::new(), action });
        let mut items: Vec<Option<Item>> = Vec::new();
        let mut children: Vec<Vec<Option<Item>>> = Vec::new();
        let short = |c: &str| commands::without_cd(c).trim().to_string();
        let pane = id as u64;
        // What runs now first, then what ended: with the shell's marks,
        // each with how it ended, how long, when; else the lines run.
        if let Some((since, _, cmd)) = p.shell.running.as_ref().filter(|_| !p.shell.at_prompt) {
            let cmd = short(cmd);
            items.push(Some(Item { label: cmd.clone(), hint: format!("● {}", jobrow::clock(since.elapsed())), action: Action::Submenu(children.len()) }));
            children.push(vec![item("Copy", Action::CopyText(cmd.clone())), item("Output", Action::JobOutput(pane))]);
        }
        if p.shell.blocks.is_empty() {
            for cmd in p.shell.history.iter().rev().take(LISTED) {
                let cmd = short(cmd);
                items.push(Some(Item { label: cmd.clone(), hint: String::new(), action: Action::Submenu(children.len()) }));
                children.push(vec![item("Copy", Action::CopyText(cmd.clone())), item("Rerun", Action::RerunIn(pane, cmd))]);
            }
        } else {
            for (i, b) in p.shell.blocks.iter().enumerate().rev().take(LISTED) {
                let cmd = short(&b.command);
                if cmd.is_empty() {
                    continue;
                }
                let mark = match b.exit {
                    Some(e) if e != 0 => "✗",
                    _ => "✓",
                };
                let took = if b.took.as_millis() < 100 { String::new() } else { format!(" {}", commands::short_time(b.took)) };
                let hint = format!("{mark}{took} · {}", ago(b.at.elapsed()));
                items.push(Some(Item { label: cmd.clone(), hint, action: Action::Submenu(children.len()) }));
                let output = (b.end > b.row).then(|| item("Output", Action::BlockOutput(pane, i))).flatten();
                children.push(vec![item("Copy", Action::CopyText(cmd.clone())), output, item("Go to", Action::BlockGo(pane, i)), item("Rerun", Action::RerunIn(pane, cmd))]);
            }
        }
        // Nothing to list (a shell without marks): what can be done to what
        // runs instead.
        if items.is_empty() {
            return self.chip_menu(id, under);
        }
        let head = MenuHead { title: "History".into(), sub: String::new(), swatch: None };
        self.show_chip_menu_at(items, children, Some(head), under);
    }

    /// The chip right clicked: what can be done to the command running,
    /// or, at the prompt, to the last.
    pub(super) fn chip_menu(&mut self, id: PaneId, under: Rect) {
        let Some(p) = self.panes.get(&id) else { return };
        let item = |label: &str, hint: &str, action| Some(Item { label: label.into(), hint: hint.into(), action });
        let pane = id as u64;
        let running = p.shell.running.as_ref().filter(|_| !p.shell.at_prompt).map(|(since, _, cmd)| (*since, commands::without_cd(cmd).trim().to_string()));
        let busy = p.pty.busy();
        let (items, head) = match running.filter(|_| busy).or_else(|| busy.then(|| (p.fg_since.1, p.pty.foreground().unwrap_or_default()))) {
            Some((since, cmd)) => {
                // What it holds and since when, as its tooltip says it.
                let stats = self.job_stats.get(&id).map(|(_, s)| s.clone()).filter(|s| !s.is_empty());
                let started = jobrow::wall(since.elapsed());
                let sub = stats.unwrap_or_else(|| format!("since {started}"));
                let marked = self.running_job(id).is_some();
                let hidden = self.job_row_hidden(id);
                let notify = p.shell.notify;
                let items = vec![
                    item("Stop", "Ctrl C", Action::JobStop(pane)),
                    if marked { item("Restart", "Ctrl R", Action::RestartPane(pane)) } else { None },
                    item("Pause", "Ctrl Z", Action::JobPause(pane)),
                    item("Kill", "", Action::JobKill(pane)),
                    None,
                    if notify { item("Notify off", "", Action::NotifyOff(pane)) } else { item("Notify", "", Action::NotifyPane(pane)) },
                    if marked { item("Queue next…", "Alt ;", Action::JobQueue(pane)) } else { None },
                    if hidden { item("Show row", "", Action::JobShowRow(pane)) } else { None },
                    item("Tee to file", "", Action::JobTee(pane)),
                    None,
                    item("Copy", "", Action::CopyText(cmd.clone())),
                    if marked { item("Copy output", "", Action::JobOutput(pane)) } else { None },
                ];
                (items, MenuHead { title: cmd, sub, swatch: None })
            }
            None => {
                let Some((i, b)) = p.shell.blocks.iter().enumerate().last() else { return };
                let cmd = commands::without_cd(&b.command).trim().to_string();
                let how = match b.exit {
                    Some(e) if e != 0 => format!("✗ exit {e}"),
                    _ => "✓".to_string(),
                };
                let items = vec![
                    item("Rerun", "", Action::RerunIn(pane, cmd.clone())),
                    item("Copy", "", Action::CopyText(cmd.clone())),
                    (b.end > b.row).then(|| item("Output", "", Action::BlockOutput(pane, i))).flatten(),
                    item("Go to", "", Action::BlockGo(pane, i)),
                ];
                (items, MenuHead { title: cmd, sub: format!("{how} · {} · {}", commands::short_time(b.took), ago(b.at.elapsed())), swatch: None })
            }
        };
        self.show_chip_menu_at(items, Vec::new(), Some(head), under);
    }

    /// A menu opened under the chip, its right edge at the chip's.
    fn show_chip_menu_at(&mut self, mut items: Vec<Option<Item>>, children: Vec<Vec<Option<Item>>>, head: Option<MenuHead>, under: Rect) {
        items.dedup_by(|a, b| a.is_none() && b.is_none());
        while matches!(items.last(), Some(None)) {
            items.pop();
        }
        self.close_card();
        self.palette = None;
        let at = (under.x, under.y + under.h + self.px(4.0));
        self.menu_at = at;
        self.menu = Some(Menu { items, at, hover: None, children, open: None, icons: Vec::new(), cogs: Vec::new(), head });
        self.full = true;
        self.redraw();
    }

    /// Ctrl Z to the pane: its job stopped where it is, the shell back
    /// (`fg` resumes it).
    pub(super) fn pause_job(&mut self, id: PaneId) {
        if let Some(p) = self.panes.get(&id) {
            p.pty.write(&[0x1a]);
        }
    }

    /// What the command running has printed so far, copied.
    pub(super) fn copy_job_output(&mut self, id: PaneId) {
        let Some(p) = self.panes.get_mut(&id) else { return };
        let Some((_, start, cmd)) = p.shell.running.clone() else { return };
        let (_, cur) = p.term.cursor_now();
        if cur <= start {
            return;
        }
        p.term.select_rows((0, start + 1), (p.cols.saturating_sub(1), cur));
        let text = p.term.selection_text().unwrap_or_default();
        p.term.clear_selection();
        p.full = true;
        if !text.trim().is_empty() {
            self.clip_set(text, false);
            self.toast("Copied", &format!("the output of {} so far", commands::without_cd(&cmd).trim()), None, None);
        }
    }

    /// The output of the pane's `i`-th command, copied.
    pub(super) fn copy_block_output(&mut self, id: PaneId, i: usize) {
        let Some(p) = self.panes.get_mut(&id) else { return };
        let Some(b) = p.shell.blocks.get(i).cloned().filter(|b| b.end > b.row) else { return };
        p.term.select_rows((0, b.row + 1), (p.cols.saturating_sub(1), b.end));
        let text = p.term.selection_text().unwrap_or_default();
        p.term.clear_selection();
        p.full = true;
        if !text.trim().is_empty() {
            self.clip_set(text, false);
            self.toast("Copied", &format!("the output of {}", commands::without_cd(&b.command).trim()), None, None);
        }
    }

    /// The pane scrolled to its `i`-th command, the command's line at the
    /// top (a key typed, or the ↓, goes back to the bottom).
    pub(super) fn go_to_block(&mut self, id: PaneId, i: usize) {
        self.go_pane(id);
        let Some(p) = self.panes.get_mut(&id) else { return };
        let Some(row) = p.shell.blocks.get(i).map(|b| b.row) else { return };
        p.term.scroll_to(row);
        p.full = true;
        self.redraw();
    }
}

/// How long ago, as a list says it: now, 42s, 3m, 2h, 4d.
fn ago(t: Duration) -> String {
    let s = t.as_secs();
    match s {
        0..=4 => "now".into(),
        5..=59 => format!("{s}s"),
        60..=3599 => format!("{}m", s / 60),
        3600..=86_399 => format!("{}h", s / 3600),
        _ => format!("{}d", s / 86_400),
    }
}

#[cfg(test)]
mod tests {
    use super::ago;
    use std::time::Duration;

    #[test]
    fn ago_reads_as_a_list_says_it() {
        assert_eq!(ago(Duration::from_secs(2)), "now");
        assert_eq!(ago(Duration::from_secs(42)), "42s");
        assert_eq!(ago(Duration::from_secs(190)), "3m");
        assert_eq!(ago(Duration::from_secs(7300)), "2h");
        assert_eq!(ago(Duration::from_secs(200_000)), "2d");
    }
}
