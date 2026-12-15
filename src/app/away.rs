//! Which machine a pane's text is on ("jot: remote panes", board 2). A
//! terminal of a jot machine's is on that machine; one here is here, but
//! for the rows an ssh typed in it printed: those are the other machine's,
//! while it runs and after (its output stays in the scrollback). So a
//! path is looked up where it is (far.rs), never on this computer's disk
//! when it is not this computer's.

use super::*;
use crate::far::Far;

/// Where a row of a pane is not here: from row `from`, to row `to` once
/// its ssh has ended, on `far`.
pub(crate) struct Login {
    pub from: u64,
    pub to: Option<u64>,
    pub pgrp: i32,
    pub far: Arc<Far>,
}

/// A machine that is none of jot's own (an ssh to elsewhere): nothing is
/// sent to it, and no pane is opened on it.
pub(super) const ELSEWHERE: usize = usize::MAX;

/// Where a pane's row is.
#[derive(Clone)]
pub(super) struct Place {
    /// 0 this computer; one of jot's machines; or ELSEWHERE.
    pub machine: usize,
    /// How to look there; none here.
    pub far: Option<Arc<Far>>,
    /// The folder paths are taken from: there, when it is known.
    pub cwd: Option<PathBuf>,
    /// The machine's name, as shown; empty here.
    pub on: String,
}

impl Place {
    pub fn here(&self) -> bool {
        self.far.is_none()
    }
}

/// Programs that log in to another machine, as the foreground's name.
/// ssh itself, from a pane here, is read and followed; the rest jot cannot
/// see into.
fn login_kind(fg: &str, local: bool) -> Option<bool> {
    match fg {
        "ssh" if local => Some(true),
        "ssh" | "mosh-client" | "mosh" | "autossh" | "et" | "etterminal" | "sshpass" | "telnet" | "waypipe" => Some(false),
        _ => None,
    }
}

impl App {
    /// The pane's foreground changed (the session said): an ssh begun or
    /// ended in it, its rows marked. Rows cleared since (`clear` there)
    /// are taken off.
    pub(super) fn follow_logins(p: &mut Pane) {
        let (_, row) = p.term.cursor_now();
        if !p.term.alt_screen() {
            p.logins.retain(|l| l.to.is_none_or(|t| t <= row));
            if let Some(l) = p.logins.last_mut().filter(|l| l.to.is_none()) {
                if l.from > row {
                    l.from = 0;
                }
            }
        }
        let fg = p.pty.proc.fg.clone();
        let pg = p.pty.proc.pgrp;
        let kind = login_kind(&fg, !p.pty.remote());
        let open = p.logins.last().filter(|l| l.to.is_none()).map(|l| l.pgrp);
        if open.is_some() && (kind.is_none() || open != Some(pg)) {
            if let Some(l) = p.logins.last_mut() {
                l.to = Some(row.saturating_sub(1).max(l.from));
            }
            p.full = true;
        }
        let Some(sure) = kind else { return };
        if open == Some(pg) {
            return;
        }
        // From where its output began; on attaching to a pane already in
        // an ssh, all of what is there.
        let from = if p.shell.running.is_some() && !p.shell.at_prompt {
            p.shell.out_row.min(row)
        } else if p.logins.is_empty() && p.started.elapsed() < Duration::from_secs(3) {
            0
        } else {
            row
        };
        let far = if sure { Far::login(pg) } else { Far::unsure(&fg) };
        p.logins.push(Login { from, to: None, pgrp: pg, far });
        if p.logins.len() > 64 {
            p.logins.remove(0);
        }
        p.full = true;
    }

    /// Where row `row` of pane `id` is (None: where its cursor is now).
    pub(super) fn place_at(&self, id: PaneId, row: Option<u64>) -> Place {
        let Some(p) = self.panes.get(&id) else { return Place { machine: 0, far: None, cwd: None, on: String::new() } };
        let open = p.logins.last().filter(|l| l.to.is_none());
        // Rows past the cursor were cleared since (`clear` there renumbers
        // what is left): an ssh still running holds all of it from the top,
        // and one that ended then is no row's now.
        let (_, cursor) = p.term.cursor_now();
        let login = match row {
            // (A full-screen program's rows are not the scrollback's.)
            Some(r) if !p.term.alt_screen() => p.logins.iter().rev().find(|l| match l.to {
                None => r >= l.from.min(cursor) || l.from > cursor,
                Some(t) => t <= cursor && r >= l.from && r <= t,
            }),
            _ => open,
        };
        if let Some(l) = login {
            let cwd = if l.to.is_none() { self.login_cwd(p, &l.far) } else { None };
            return Place { machine: self.machine_of_far(&l.far), far: Some(l.far.clone()), cwd, on: l.far.name() };
        }
        let k = crate::mux::split_id(id).0;
        match self.machines.get(k).and_then(|m| m.host.clone()).filter(|_| p.pty.remote()) {
            None => Place { machine: 0, far: None, cwd: p.pty.cwd(), on: String::new() },
            // (A window on another machine's session, `jot ssh`: its
            // machine 0 is not this computer.)
            Some(h) => Place { machine: if k == 0 { ELSEWHERE } else { k }, far: Some(Far::machine(&h)), cwd: p.pty.cwd(), on: self.machine_name(k) },
        }
    }

    /// Whether pane `id` is somewhere else now (its cursor's row).
    pub(super) fn away(&self, id: PaneId) -> bool {
        !self.place_at(id, None).here()
    }

    /// One of jot's machines, if a login is to one by the same name and no
    /// other option.
    fn machine_of_far(&self, far: &Far) -> usize {
        far.plain_host().and_then(|h| self.machines.iter().position(|m| m.host.as_deref() == Some(h))).unwrap_or(ELSEWHERE)
    }

    /// A login's folder there: as its shell reports it (OSC 7), as its
    /// title says it, else as its login shell is found in.
    fn login_cwd(&self, p: &Pane, far: &Arc<Far>) -> Option<PathBuf> {
        crate::far::reported_folder(&p.term.pwd()).or_else(|| crate::far::titled_folder(plain_title(&p.term.title()))).or_else(|| far.cwd())
    }

    /// The machine shown in a pane's header: an ssh running in it, when it
    /// is a pane here.
    pub(super) fn login_badge(&self, id: PaneId) -> Option<String> {
        let p = self.panes.get(&id)?;
        if p.pty.remote() {
            return None;
        }
        p.logins.last().filter(|l| l.to.is_none()).map(|l| l.far.name())
    }
}
