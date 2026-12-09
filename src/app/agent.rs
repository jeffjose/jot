//! The `jot` command made for agents ("5 · A CLI for agents" on the "jot:
//! ideas from Rex" canvas): a pane named by a label (its terminal's name,
//! the same in the sidebar and header) that a command is typed into, waited
//! on for its exit status, and read back, screen and scrollback.
//!
//!   jot run --label tests --down -- cargo test   a shell beside, named
//!                                                tests, cargo test typed;
//!                                                again: typed into it
//!   jot wait tests; echo $?                      when it ends, its status
//!   jot capture tests --lines 200                what it shows
//!   jot send tests "y" --submit                  typed, then Enter
//!   jot list --json                              every pane, as JSON
//!
//! A command's end is the shell's mark (OSC 133), as jot's command blocks
//! are: a shell that does not mark its prompts cannot be waited on.

use super::*;

impl App {
    /// The pane a label names: a terminal given that name, the workspace
    /// you are in looked at first.
    pub(super) fn pane_labeled(&self, label: &str) -> Option<(usize, PaneId)> {
        let order = std::iter::once(self.current).chain((0..self.workspaces.len()).filter(|i| *i != self.current));
        for wi in order {
            let mut ids = Vec::new();
            self.workspaces[wi].root.panes(&mut ids);
            for id in ids {
                let (k, sid) = crate::mux::split_id(id);
                if self.given_name(k, sid).as_deref() == Some(label) {
                    return Some((wi, id));
                }
            }
        }
        None
    }

    /// `jot run --label L [--down] -- CMD`: a shell beside the pane you are
    /// in, its terminal named L, CMD typed at it; the pane you are in stays
    /// the one you are in (an agent's own pane keeps the keys). A pane named
    /// L already: CMD typed into it, unless it is still running one.
    pub(super) fn run_labeled(&mut self, label: &str, down: bool, cmd: &str) -> String {
        if let Some((_, id)) = self.pane_labeled(label) {
            let Some(p) = self.panes.get_mut(&id) else { return format!("jot: {label} has no pane here\n") };
            if p.shell.running.is_some() && !p.shell.at_prompt {
                return format!("jot: {label} is still running a command (jot wait {label})\n");
            }
            if !cmd.is_empty() {
                p.pty.write(format!("\x15{cmd}\r").as_bytes());
                p.shell.entered = Some(cmd.to_string());
                let ended = p.shell.ended;
                self.typed_runs.retain(|(t, _)| *t != id);
                self.typed_runs.push((id, ended));
            }
            return format!("{label}\n");
        }
        let was = self.focused();
        let cwd = was.and_then(|f| self.panes.get(&f)).and_then(|p| p.pty.cwd()).unwrap_or_else(pty::home);
        self.split_with(if down { Dir::Down } else { Dir::Across }, Start { cmd: String::new(), cwd, pane: None, host: None, key: None });
        let Some(id) = self.focused().filter(|f| Some(*f) != was) else { return "jot: no pane was made\n".into() };
        let (k, sid) = crate::mux::split_id(id);
        self.name_terminal(k, sid, label);
        if !cmd.is_empty() {
            if let Some(p) = self.panes.get_mut(&id) {
                // Typed before its first prompt, as keys are: the shell
                // reads it when it is ready.
                p.pty.write(format!("{cmd}\r").as_bytes());
                p.shell.entered = Some(cmd.to_string());
            }
            self.typed_runs.push((id, 0));
        }
        if let Some(w) = was {
            self.set_focus(w);
        }
        self.relayout();
        format!("{label}\n")
    }

    /// `jot wait L`: answered when L's command ends (or now, when none is
    /// running), "exit:N" its status. Holds `reply` till then; None when
    /// it does.
    pub(super) fn wait_on(&mut self, name: &str, reply: &std::sync::mpsc::Sender<String>) -> Option<String> {
        let Some((_, id)) = self.pane_labeled(name).or_else(|| self.pane_named(name)) else { return Some(format!("jot: no pane named {name}\n")) };
        let Some(p) = self.panes.get(&id) else { return Some(format!("jot: {name} has no pane here\n")) };
        let typed = self.typed_runs.iter().find(|(t, n)| *t == id && p.shell.ended <= *n).map(|(_, n)| *n);
        let running = p.shell.running.is_some() && !p.shell.at_prompt;
        if typed.is_none() && !p.shell.marked {
            return Some(format!("jot: {name}'s shell does not mark its commands (OSC 133), so jot cannot tell when one ends\n"));
        }
        match typed.or(running.then_some(p.shell.ended)) {
            Some(base) => {
                self.waits.push((id, base, reply.clone()));
                None
            }
            None => Some(format!("exit:{}\n", p.shell.blocks.last().and_then(|b| b.exit).unwrap_or(0))),
        }
    }

    /// The `jot wait`s whose command has ended, answered; those whose pane
    /// is gone, told so.
    pub(super) fn check_waits(&mut self) {
        let waits = std::mem::take(&mut self.waits);
        for (id, base, reply) in waits {
            match self.panes.get(&id) {
                None => {
                    let _ = reply.send("jot: the pane closed\n".into());
                }
                Some(p) if p.shell.ended > base => {
                    let exit = p.shell.blocks.last().and_then(|b| b.exit).unwrap_or(0);
                    let _ = reply.send(format!("exit:{exit}\n"));
                }
                Some(_) => self.waits.push((id, base, reply)),
            }
        }
        let panes = &self.panes;
        self.typed_runs.retain(|(id, n)| panes.get(id).is_some_and(|p| p.shell.ended <= *n));
    }

    /// `jot capture L [--lines N]`: what L's terminal holds, scrollback and
    /// screen, as plain text; with --lines, its last N lines.
    pub(super) fn capture(&mut self, id: PaneId, lines: Option<u64>) -> String {
        let Some(p) = self.panes.get_mut(&id) else { return "jot: no pane\n".into() };
        let (total, _, _) = p.term.scrollbar();
        let last = total.saturating_sub(1);
        p.term.select_rows((0, 0), (p.cols.saturating_sub(1), last));
        let text = p.term.selection_text().unwrap_or_default();
        p.term.clear_selection();
        let mut rows: Vec<&str> = text.lines().map(str::trim_end).collect();
        while rows.last().is_some_and(|l| l.is_empty()) {
            rows.pop();
        }
        if let Some(n) = lines {
            let n = n as usize;
            if rows.len() > n {
                rows.drain(..rows.len() - n);
            }
        }
        let mut out = rows.join("\n");
        out.push('\n');
        out
    }

    /// `jot list --json`: every pane of every workspace, as one JSON array.
    pub(super) fn list_json(&self) -> String {
        let mut items = Vec::new();
        for (wi, ws) in self.workspaces.iter().enumerate() {
            let mut ids = Vec::new();
            ws.root.panes(&mut ids);
            for (n, id) in ids.iter().enumerate() {
                let Some(p) = self.panes.get(id) else { continue };
                let (k, sid) = crate::mux::split_id(*id);
                let label = self.given_name(k, sid);
                let cwd = p.pty.cwd().map(|c| c.display().to_string()).unwrap_or_default();
                let running = terminals::pane_running(p);
                let last = p.shell.blocks.last().map(|b| format!("{{\"command\":{},\"exit\":{},\"seconds\":{:.1}}}", json_str(&b.command), b.exit.map_or("null".into(), |e| e.to_string()), b.took.as_secs_f32()));
                let ports: Vec<String> = p.ports.iter().map(u16::to_string).collect();
                items.push(format!(
                    "{{\"pane\":\"{}.{}\",\"workspace\":{},\"label\":{},\"machine\":{},\"cwd\":{},\"title\":{},\"running\":{},\"last\":{},\"ports\":[{}],\"focused\":{}}}",
                    wi + 1,
                    n + 1,
                    json_str(&ws.name),
                    label.map_or("null".into(), |l| json_str(&l)),
                    json_str(&self.machine_name(k)),
                    json_str(&cwd),
                    json_str(&p.caption),
                    running.map_or("null".into(), |r| json_str(&r)),
                    last.unwrap_or_else(|| "null".into()),
                    ports.join(","),
                    wi == self.current && *id == ws.focus,
                ));
            }
        }
        format!("[{}]\n", items.join(","))
    }
}

/// A string as JSON writes it.
pub(super) fn json_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::json_str;

    #[test]
    fn json_strings_are_escaped() {
        assert_eq!(json_str("a \"b\" c"), "\"a \\\"b\\\" c\"");
        assert_eq!(json_str("x\\y\nz\t"), "\"x\\\\y\\nz\\t\"");
        assert_eq!(json_str("\u{1b}[0m"), "\"\\u001b[0m\"");
    }
}
