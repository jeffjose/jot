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
    /// An ssh run on the machine before it (host1 → host2), found by
    /// asking that machine what is in front of its shell (follow_hops).
    pub hop: bool,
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
        let open = p.logins.iter().rev().find(|l| l.to.is_none() && !l.hop).map(|l| l.pgrp);
        if open.is_some() && (kind.is_none() || open != Some(pg)) {
            // It ended: it, and every hop made from it.
            for l in p.logins.iter_mut().filter(|l| l.to.is_none()) {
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
        p.logins.push(Login { from, to: None, pgrp: pg, far, hop: false });
        if p.logins.len() > 64 {
            p.logins.remove(0);
        }
        p.full = true;
    }

    /// Where row `row` of pane `id` is (None: where its cursor is now).
    pub(super) fn place_at(&self, id: PaneId, row: Option<u64>) -> Place {
        let Some(p) = self.panes.get(&id) else { return Place { machine: 0, far: None, cwd: None, on: String::new() } };
        if !p.logins.is_empty() {
            let open = p.logins.last().filter(|l| l.to.is_none());
            // Rows past the cursor were cleared since (`clear` there renumbers
            // what is left): an ssh still running holds all of it from the top,
            // and one that ended then is no row's now.
            let login = match row {
                // (A full-screen program's rows are not the scrollback's.)
                Some(r) if !p.term.alt_screen() => {
                    let (_, cursor) = p.term.cursor_now();
                    p.logins.iter().rev().find(|l| match l.to {
                        None => r >= l.from.min(cursor) || l.from > cursor,
                        Some(t) => t <= cursor && r >= l.from && r <= t,
                    })
                }
                _ => open,
            };
            if let Some(l) = login {
                // (What the prompt reports, OSC 7 or the title, is the innermost
                // machine's: for that one only.)
                let innermost = open.is_some_and(|o| Arc::ptr_eq(&o.far, &l.far));
                let cwd = match (l.to, innermost) {
                    (None, true) => self.login_cwd(p, &l.far),
                    (None, false) => l.far.cwd(),
                    _ => None,
                };
                return Place { machine: self.machine_of_far(&l.far), far: Some(l.far.clone()), cwd, on: l.far.name() };
            }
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

    /// The machine shown in a pane's header: the last an ssh in it went on
    /// to (hops followed), and the host its color is by. None for one jot
    /// cannot see into: the pane's own machine says it.
    pub(super) fn login_badge(&self, id: PaneId) -> Option<(String, String)> {
        let p = self.panes.get(&id)?;
        let l = p.logins.iter().rev().find(|l| l.to.is_none() && !l.far.unsure_place())?;
        let name = l.far.name();
        let key = l.far.plain_host().map(String::from).unwrap_or_else(|| name.clone());
        Some((name, key))
    }

    /// Hops followed (host1 → host2 → …): for each pane in an ssh, or on a
    /// jot machine, the machine it is on asked what is in front of its
    /// shell; an ssh there is a machine further on, its rows from now that
    /// one's, its badge the pane's. One ended, its rows close. Asked at most
    /// every FRONT_EVERY a shell; answers come back on far.rs's threads and
    /// wake the window, which looks again.
    pub(super) fn follow_hops(&mut self) {
        if self.hops_at.elapsed() < Duration::from_millis(500) {
            return;
        }
        self.hops_at = Instant::now();
        if !self.panes.values().any(|p| p.pty.remote() || p.logins.iter().any(|l| l.to.is_none())) {
            return;
        }
        let ids: Vec<PaneId> = self.panes.keys().copied().collect();
        for id in ids {
            let Some(p) = self.panes.get(&id) else { continue };
            // Where its chain starts: its own ssh (a pane here), or its jot
            // machine and its shell there.
            let base: Option<(Arc<Far>, Option<u32>)> = match p.logins.iter().rev().find(|l| l.to.is_none() && !l.hop && !l.far.unsure_place()) {
                Some(l) => {
                    let _ = l.far.cwd();
                    Some((l.far.clone(), l.far.shell_pid()))
                }
                None if p.pty.remote() => {
                    let k = crate::mux::split_id(id).0;
                    self.machines.get(k).and_then(|m| m.host.clone()).map(|h| (Far::machine(&h), u32::try_from(p.pty.pid).ok().filter(|pid| *pid > 0)))
                }
                None => None,
            };
            let Some((mut far, mut pid)) = base else { continue };
            // The chain as it is now, outermost first, each the same Far it
            // was found as (its rows, its shell found).
            let mut chain: Vec<Arc<Far>> = Vec::new();
            for _ in 0..6 {
                let Some(shell) = pid else { break };
                let Some((age, words)) = far.front(shell) else { break };
                let key = format!("{:p}|{shell}|{}", Arc::as_ptr(&far), words.join(" "));
                let next = match self.hop_fars.get(&key) {
                    Some(f) => f.clone(),
                    None => match far.hop(age, &words) {
                        Some(f) => {
                            self.hop_fars.insert(key, f.clone());
                            f
                        }
                        None => break,
                    },
                };
                let _ = next.cwd();
                pid = next.shell_pid();
                chain.push(next.clone());
                far = next;
            }
            let Some(p) = self.panes.get_mut(&id) else { continue };
            let open: Vec<Arc<Far>> = p.logins.iter().filter(|l| l.hop && l.to.is_none()).map(|l| l.far.clone()).collect();
            let same = open.iter().zip(&chain).take_while(|(a, b)| Arc::ptr_eq(a, b)).count();
            if same == open.len() && same == chain.len() {
                continue;
            }
            let (_, row) = p.term.cursor_now();
            // Those no longer there ended here; those new begin here.
            for l in p.logins.iter_mut().filter(|l| l.hop && l.to.is_none()).skip(same) {
                l.to = Some(row.saturating_sub(1).max(l.from));
            }
            for f in chain.into_iter().skip(same) {
                p.logins.push(Login { from: row, to: None, pgrp: 0, far: f, hop: true });
            }
            if p.logins.len() > 64 {
                p.logins.remove(0);
            }
            p.full = true;
            self.full = true;
        }
        if self.hop_fars.len() > 256 {
            self.hop_fars.clear();
        }
    }
}
