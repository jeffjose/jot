//! Terminals apart from panes, as screen has windows apart from regions:
//! a terminal is a shell in a machine's session, running until it is
//! exited or killed; a pane is a place in a window that shows one. Closing
//! a pane leaves its terminal running. Any pane can be given any terminal:
//! from the sidebar (a click shows it in the pane you are in, Ctrl click
//! splits beside it, a drag puts it where it is dropped), from the picker
//! (Alt '), or by stepping the pane through the terminals no pane shows
//! (Alt , and Alt .).

use super::*;

/// Where a terminal taken from the session goes when it comes.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Place {
    /// Beside the pane you are in.
    Beside,
    /// Into this pane, in place of what it showed, which is kept under it
    /// (closing this one shows it again).
    Into(PaneId),
    /// As Into, for a look (a sidebar click, Alt , and Alt ., Alt '): the
    /// pane is temporary, the workspace saved with what it showed before
    /// until it is kept (typed into, its Keep, Save). See draft.rs.
    Peek(PaneId),
    /// Into this pane, the one under it come back (the one shown closed).
    Back(PaneId),
    /// Beside this pane, before it or after, across or down.
    Split(PaneId, Dir, bool),
    /// A workspace of its own, laid out as it was where it was held.
    Workspace,
    /// Back into the workspace of this id, put back as it was saved (see
    /// draft.rs).
    Revert(u64),
}

/// A terminal no pane in this window shows: its machine, its name in that
/// machine's session, what to call it, whether it runs something now, and
/// whether another window shows it.
#[derive(Clone, Debug)]
pub(super) struct Free {
    pub k: usize,
    pub sid: u64,
    pub label: String,
    pub running: bool,
    pub elsewhere: bool,
}

/// A pane in a saved layout, found by its id: what it ran, or its folder's
/// name.
fn label_in(spec: &persist::Spec, id: u64) -> Option<String> {
    match spec {
        persist::Spec::Pane { cmd, cwd, id: Some(p), .. } if *p == id => Some(term_name(cwd.as_deref().unwrap_or(""), Some(cmd))),
        persist::Spec::Across { v, .. } => v.iter().find_map(|s| label_in(s, id)),
        persist::Spec::Down { h, .. } => h.iter().find_map(|s| label_in(s, id)),
        _ => None,
    }
}

impl App {
    /// The terminals no pane here shows, machine by machine, as their
    /// sessions last said: each on its own, whether it was left alone or in
    /// a workspace no window shows. Each once: a session lists workspaces
    /// whole, and a terminal shown in two (in one window or in two) is in
    /// both; shown elsewhere if either is, and named by what it runs now
    /// sooner than by a saved layout.
    pub(super) fn free_terminals(&self) -> Vec<Free> {
        let mut out: Vec<Free> = Vec::new();
        let mut add = |f: Free, live: bool| match out.iter_mut().find(|o| (o.k, o.sid) == (f.k, f.sid)) {
            Some(o) => {
                o.elsewhere |= f.elsewhere;
                if live {
                    (o.label, o.running) = (f.label, f.running);
                }
            }
            None => out.push(f),
        };
        // A workspace another window shows is listed whole: those of its
        // terminals a pane here shows too are not free.
        let here: std::collections::HashSet<(usize, u64)> = self.panes.keys().map(|id| crate::mux::split_id(*id)).collect();
        for (k, m) in self.machines.iter().enumerate() {
            for l in &m.listing {
                if !l.label.is_empty() {
                    if let Some(&sid) = l.panes.first().filter(|s| !here.contains(&(k, **s))) {
                        add(Free { k, sid, label: term_name(&l.label, None), running: l.running, elsewhere: l.elsewhere }, true);
                    }
                    continue;
                }
                let spec = toml::from_str::<WorkspaceSpec>(&l.spec).ok();
                for &sid in l.panes.iter().filter(|s| !here.contains(&(k, **s))) {
                    // Named by what it runs now, as its session says (claude,
                    // not the folder its layout was saved in); else by that.
                    match m.procs.get(&sid) {
                        Some((fg, busy, cwd)) => {
                            // A program running in it that set a title: by that,
                            // as its caption says it where it is shown.
                            let titled = m.titles.get(&sid).map(|t| super::plain_title(t).to_string()).filter(|t| *busy && !t.trim().is_empty());
                            let label = titled.unwrap_or_else(|| term_name(cwd, busy.then_some(fg.as_str())));
                            add(Free { k, sid, label, running: *busy, elsewhere: l.elsewhere }, true);
                        }
                        None => {
                            let label = spec.as_ref().and_then(|s| s.layout.as_ref()).and_then(|lay| label_in(lay, sid)).unwrap_or_else(|| "shell".into());
                            add(Free { k, sid, label, running: false, elsewhere: l.elsewhere }, false);
                        }
                    }
                }
            }
        }
        out
    }

    /// A terminal of machine `k`'s session brought into this window, `place`
    /// saying where; it comes when the session gives it.
    pub(super) fn take_terminal(&mut self, k: usize, sid: u64, place: Place) {
        crate::debuglog::log(format!("take {k}:{sid} {place:?}"));
        if !self.machines.get(k).is_some_and(|m| m.client.connected()) {
            return;
        }
        let layout = persist::Spec::Pane { cmd: String::new(), cwd: None, empty: false, id: Some(sid), host: None, key: None };
        // Its row as it is now, to stay so until a pane shows it.
        if !self.term_seen.contains_key(&(k, sid)) {
            if let Some(t) = self.side_terminals().into_iter().find(|t| (t.k, t.sid) == (k, sid)) {
                self.term_seen.insert((k, sid), (t.label, t.cmd, t.status));
            }
        }
        self.taking.push((k, WorkspaceSpec { layout: Some(layout), ..Default::default() }, place));
        self.machines[k].client.take(vec![sid]);
        // Off the list at once, so that stepping again goes on to the next;
        // the session's own list follows.
        for l in &mut self.machines[k].listing {
            l.panes.retain(|p| *p != sid);
        }
        self.machines[k].listing.retain(|l| !l.panes.is_empty());
        self.listed_at = Instant::now() - Duration::from_secs(60);
    }

    /// A pane no longer shown here, its terminal left running: what a pane
    /// holds of it let go (a search in it, commands waiting on it).
    pub(super) fn let_go(&mut self, id: PaneId) {
        crate::debuglog::log(format!("pane {id:x}: let go"));
        self.forget_minimized(id);
        self.release_after(id, false);
        if self.find.as_ref().is_some_and(|f| f.pane == id) {
            self.find = None;
        }
        self.panes.remove(&id);
    }

    /// The pane you are in given the next terminal (`by` 1) or the one
    /// before (-1) of those no pane shows, as screen's Ctrl a n and p; the
    /// one it showed runs on, and is next in turn.
    pub(super) fn step_terminal(&mut self, by: i32) {
        let Some(at) = self.focused() else { return };
        if self.roam_holds(at) {
            return;
        }
        // Down the sidebar's list, every terminal in it, round the end: from
        // the one this pane shows (or is about to, a step still on its way)
        // to the next (Alt .) or the one before (Alt ,), whatever shows it: it
        // comes into this pane, as a second view when another pane shows it
        // (here or in another workspace, which keep it), so the pane always
        // shows n+1, or n-1. Each terminal once, in the order of its number.
        let at = self.replaced_by(at);
        let here = self.stepping.filter(|(p, _)| *p == at).map(|(_, t)| t).unwrap_or_else(|| crate::mux::split_id(at));
        // Only the workspace's machine's (whatever machine the pane's terminal
        // is on): another's are stepped through from a workspace on it.
        let machine = self.ws_machine(self.current);
        let mut ring: Vec<(usize, u64)> = Vec::new();
        for t in self.side_terminals().into_iter().filter(|t| t.k == machine) {
            if !ring.contains(&(t.k, t.sid)) {
                ring.push((t.k, t.sid));
            }
        }
        if !ring.contains(&here) {
            ring.push(here);
        }
        let numbers = &self.term_numbers;
        ring.sort_by_key(|t| (t.0, numbers.get(t).copied().unwrap_or(usize::MAX), t.1));
        if ring.len() < 2 {
            return self.toast("No other terminals", "This is the only one on this machine", None, None);
        }
        let i = ring.iter().position(|t| *t == here).unwrap_or(0) as i32;
        let n = ring.len() as i32;
        let (k, sid) = ring[(i + by).rem_euclid(n) as usize];
        crate::debuglog::log(format!("step {by:+}: pane {at:x} shows {}:{}, ring {ring:?}, to {k}:{sid}", here.0, here.1));
        self.stepping = Some((at, (k, sid)));
        self.take_terminal(k, sid, Place::Peek(at));
    }

    /// The pane that stands where `id` stood, a step having put another
    /// terminal there.
    pub(super) fn replaced_by(&self, mut id: PaneId) -> PaneId {
        // A pane's id is its terminal's, so ids come round again: a pane
        // that is there is the answer, and the trail is followed only so far.
        for _ in 0..32 {
            if self.workspaces.iter().any(|w| w.root.contains(id)) {
                return id;
            }
            match self.replaced.iter().rev().find(|(old, _)| *old == id) {
                Some((_, new)) => id = *new,
                None => return id,
            }
        }
        id
    }

    /// A terminal a pane here stopped showing, listed as running on at once,
    /// before its session's own list says so.
    pub(super) fn list_free(&mut self, id: PaneId) {
        let (k, sid) = crate::mux::split_id(id);
        let Some(p) = self.panes.get(&id) else { return };
        let running = pane_running(p);
        let label = running.clone().unwrap_or_else(|| p.pty.cwd().map(|c| persist::shorten(&c)).unwrap_or_else(|| "~".into()));
        if let Some(m) = self.machines.get_mut(k) {
            if !m.listing.iter().any(|l| l.panes.contains(&sid)) {
                m.listing.push(crate::mux::Listed { spec: String::new(), panes: vec![sid], elsewhere: false, label, running: running.is_some() });
                self.let_go_at.push((k, sid, Instant::now()));
            }
        }
    }

    /// The picker (Alt '): the terminals no pane here shows, to show one in
    /// the pane you are in.
    pub(super) fn terminal_picker(&mut self) {
        use crate::palette::{Action, Item};
        let free = self.free_terminals();
        if free.is_empty() {
            return self.toast("No other terminals", "Every terminal is shown in a pane", None, None);
        }
        let items = free
            .into_iter()
            .map(|f| {
                let host = (f.k > 0).then(|| self.machines.get(f.k).and_then(|m| m.host.clone())).flatten();
                let hint = match (host, f.elsewhere, f.running) {
                    (Some(h), _, _) => h,
                    (None, _, true) => "running".into(),
                    _ => String::new(),
                };
                Some(Item { label: f.label, hint, action: Action::ShowTerminal(f.k, f.sid) })
            })
            .collect();
        self.open_items_menu(items);
    }

    /// Kill terminal: the one in the pane you are in ended, its pane with
    /// it; asked first when it runs a command.
    pub(super) fn kill_terminal(&mut self, sure: bool, event_loop: &ActiveEventLoop) {
        let Some(id) = self.focused() else { return };
        let running = self.panes.get(&id).and_then(|p| p.shell.running.as_ref().filter(|_| !p.shell.at_prompt).map(|r| r.2.trim().to_string()));
        if let (Some(cmd), false) = (running, sure) {
            use crate::palette::{Action, Item};
            let what = if cmd.is_empty() { "a command".to_string() } else { cmd };
            return self.open_items_menu(vec![Some(Item { label: format!("Kill it, and {what}"), hint: "it is running".into(), action: Action::KillTerminalNow })]);
        }
        if let Some(p) = self.panes.get_mut(&id) {
            p.pty.end = true;
        }
        self.close_pane(event_loop);
    }

    /// A terminal no pane here shows, ended.
    pub(super) fn kill_free(&mut self, k: usize, sid: u64) {
        if let Some(m) = self.machines.get(k) {
            m.client.close(sid);
        }
        self.listed_at = Instant::now() - Duration::from_secs(60);
    }
}

impl App {
    /// A new terminal on machine `k`, in a pane beside the one you are in:
    /// in that pane's folder here, in its home on another machine.
    pub(super) fn new_terminal_on(&mut self, k: usize) {
        if self.workspaces.is_empty() {
            return;
        }
        let at = self.ws().focus;
        let cwd = if k > 0 { PathBuf::from("~") } else { self.panes.get(&at).and_then(|p| p.pty.cwd()).unwrap_or_else(pty::home) };
        self.target = k;
        let id = self.spawn(Start { cmd: String::new(), cwd, pane: None, host: None, key: None });
        self.split_from.insert(id, at);
        let ws = self.ws_mut();
        ws.zoom = None;
        ws.root.split_beside(at, id, Dir::Across, false);
        ws.focus = id;
        self.changed();
    }
}

/// A terminal's name, the same whether a pane shows it or not: the program
/// it runs (its first word, without its folder), else the last part of the
/// folder it is in ("~" at home).
pub(super) fn term_name(place: &str, running: Option<&str>) -> String {
    if let Some(cmd) = running.map(str::trim).filter(|c| !c.is_empty()) {
        // Its program: "cd ~ && python3 -q" is python3, "X=1 cargo" cargo.
        if let Some(word) = super::commands::program_word(super::commands::without_cd(cmd)) {
            return word;
        }
        let first = cmd.split_whitespace().next().unwrap_or(cmd);
        return first.rsplit('/').next().filter(|s| !s.is_empty()).unwrap_or(first).to_string();
    }
    let p = place.trim().trim_end_matches('/');
    if p.is_empty() || p == "~" {
        return "~".into();
    }
    // Not a folder (what it ran, as a session says it): its program.
    if !p.starts_with('/') && !p.starts_with('~') {
        return term_name("", Some(p));
    }
    p.rsplit('/').next().filter(|s| !s.is_empty()).unwrap_or("/").to_string()
}

impl App {
    /// The name of a terminal a pane here shows, as term_name gives it.
    pub(super) fn pane_term_name(&self, p: &Pane) -> String {
        // The title the program running in it set (its caption): Claude
        // Code's session name, not "claude".
        if let Some(t) = p.program_title.as_ref().filter(|t| !t.trim().is_empty()) {
            return t.clone();
        }
        let running = pane_running(p);
        let place = p.pty.cwd().map(|c| persist::shorten(&c)).unwrap_or_else(|| p.caption.clone());
        term_name(&place, running.as_deref())
    }
}

impl App {
    /// The name given to a terminal, if one was: read from the file every
    /// window shares, so a name given in one holds in all of them.
    pub(super) fn given_name(&self, k: usize, sid: u64) -> Option<String> {
        // Another machine's, as its session told: the name given there.
        if let Some(n) = super::projects::told(k, sid).and_then(|t| t.name) {
            return Some(n);
        }
        let host = self.machines.get(k).and_then(|m| m.host.clone()).unwrap_or_default();
        self.term_names.iter().find(|(h, s, _)| *h == host && *s == sid).map(|(_, _, n)| n.clone())
    }

    /// A terminal given a name; an empty one takes its name back.
    pub(super) fn name_terminal(&mut self, k: usize, sid: u64, name: &str) {
        // Another machine's, named on it (its session keeps it, and tells
        // every window), where its session knows how.
        if k != 0 && super::projects::tells(k) {
            if let Some(m) = self.machines.get(k) {
                m.client.name(sid, name.trim());
            }
            // One given here before, let go: the one there holds.
            let host = self.machines.get(k).and_then(|m| m.host.clone()).unwrap_or_default();
            self.term_names = persist::load_term_names();
            self.term_names.retain(|(h, s, _)| !(*h == host && *s == sid));
            persist::save_term_names(&self.term_names);
            self.full = true;
            return self.redraw();
        }
        let host = self.machines.get(k).and_then(|m| m.host.clone()).unwrap_or_default();
        self.term_names = persist::load_term_names();
        self.term_names.retain(|(h, s, _)| !(*h == host && *s == sid));
        let name = name.trim();
        if !name.is_empty() {
            self.term_names.push((host, sid, name.to_string()));
        }
        persist::save_term_names(&self.term_names);
        self.full = true;
        self.redraw();
    }

    /// The box to rename a terminal, its name now all selected.
    pub(super) fn rename_terminal_prompt(&mut self, k: usize, sid: u64) {
        let now = self.given_name(k, sid).or_else(|| self.side_terminals().into_iter().find(|t| t.k == k && t.sid == sid).map(|t| t.label)).unwrap_or_default();
        let mut field = crate::field::TextField::new(&now);
        field.anchor = Some(0);
        self.palette = Some(crate::palette::Palette::with(crate::palette::Mode::RenameTerminal(k, sid), field));
        self.full = true;
        self.redraw();
    }
}

impl App {
    /// What a pane's terminal is called: the name given it, else
    /// term_name's.
    pub(super) fn terminal_label(&self, id: PaneId) -> String {
        let (k, sid) = crate::mux::split_id(id);
        self.given_name(k, sid).or_else(|| self.panes.get(&id).map(|p| self.pane_term_name(p))).unwrap_or_default()
    }
}

impl App {
    /// A machine taken out of the sidebar: no longer listed once it holds
    /// nothing of this window's; its terminals run on there.
    pub(super) fn remove_machine(&mut self, k: usize) {
        if k == 0 {
            return;
        }
        if let Some(m) = self.machines.get_mut(k) {
            m.added = false;
        }
        if let Some(host) = self.machines.get(k).and_then(|m| m.host.clone()) {
            self.forget_machine(&host);
        }
        self.full = true;
        self.redraw();
    }
}

/// Stack-allocated pane view list (zero heap allocation in the 99.9% single-view case).
pub(super) enum Views {
    One(PaneId),
    Many(Vec<PaneId>),
}

impl Views {
    #[inline]
    pub(super) fn as_slice(&self) -> &[PaneId] {
        match self {
            Views::One(id) => std::slice::from_ref(id),
            Views::Many(v) => v.as_slice(),
        }
    }

    #[inline]
    pub(super) fn len(&self) -> usize {
        self.as_slice().len()
    }

    #[inline]
    pub(super) fn first(&self) -> Option<&PaneId> {
        self.as_slice().first()
    }
}

impl std::ops::Deref for Views {
    type Target = [PaneId];
    #[inline]
    fn deref(&self) -> &[PaneId] {
        self.as_slice()
    }
}

pub(super) enum ViewsIter {
    One(Option<PaneId>),
    Many(std::vec::IntoIter<PaneId>),
}

impl Iterator for ViewsIter {
    type Item = PaneId;
    #[inline]
    fn next(&mut self) -> Option<PaneId> {
        match self {
            ViewsIter::One(x) => x.take(),
            ViewsIter::Many(it) => it.next(),
        }
    }
}

impl IntoIterator for Views {
    type Item = PaneId;
    type IntoIter = ViewsIter;
    #[inline]
    fn into_iter(self) -> ViewsIter {
        match self {
            Views::One(id) => ViewsIter::One(Some(id)),
            Views::Many(v) => ViewsIter::Many(v.into_iter()),
        }
    }
}

impl<'a> IntoIterator for &'a Views {
    type Item = &'a PaneId;
    type IntoIter = std::slice::Iter<'a, PaneId>;
    #[inline]
    fn into_iter(self) -> std::slice::Iter<'a, PaneId> {
        self.as_slice().iter()
    }
}

impl App {
    /// The panes here showing the terminal `id` is (or is a view of): the
    /// one that answers the program first.
    pub(super) fn views(&self, id: PaneId) -> Views {
        if let Some(p) = self.panes.get(&id) {
            let v = p.pty.views.borrow();
            if v.len() == 1 && v[0] == id {
                return Views::One(id);
            }
        }
        let base = crate::mux::base_id(id);
        let mut v: Vec<PaneId> = self.panes.keys().copied().filter(|p| crate::mux::base_id(*p) == base).collect();
        v.sort();
        if let Some(first) = self.panes.get(&id).or_else(|| v.first().and_then(|p| self.panes.get(p))).and_then(|p| p.pty.views.borrow().first().copied()) {
            if let Some(i) = v.iter().position(|p| *p == first) {
                v.swap(0, i);
            }
        }
        Views::Many(v)
    }
}

impl App {
    /// Each terminal's row as shown noted, and numbers for terminals new
    /// since last time (the lowest free, in the
    /// order their sessions made them); those of terminals gone, free again.
    pub(super) fn number_terminals(&mut self) {
        let rows = self.side_terminals();
        // Rows panes here show, as they show them: kept for when none does.
        for t in rows.iter().filter(|t| t.pane.is_some()) {
            self.term_seen.insert((t.k, t.sid), (t.label.clone(), t.cmd.clone(), t.status));
        }
        let mut live: Vec<(usize, u64)> = rows.into_iter().map(|t| (t.k, t.sid)).collect();
        // On its way into a pane, in no list for now: still its own.
        for (k, spec, _) in &self.taking {
            live.extend(spec.layout.as_ref().map(persist::ids_in_order).unwrap_or_default().into_iter().map(|sid| (*k, sid)));
        }
        let live_set: std::collections::HashSet<(usize, u64)> = live.iter().copied().collect();
        let before = self.term_numbers.len();
        self.term_numbers.retain(|t, _| live_set.contains(t));
        self.term_seen.retain(|t, _| live_set.contains(t));
        let mut changed = self.term_numbers.len() != before;
        // Each machine's numbered on their own: as its session numbers them,
        // the same in every window; a session that does not, here, the
        // lowest free on that machine.
        for (k, sid) in live {
            let given = self.session_numbers.get(&k).and_then(|n| n.get(&sid)).copied();
            let n = match (given, self.term_numbers.get(&(k, sid)).copied()) {
                (Some(n), _) => n,
                (None, Some(n)) => n,
                (None, None) => (1..).find(|n| !self.term_numbers.iter().any(|((m, _), v)| *m == k && v == n)).unwrap_or(1),
            };
            if self.term_numbers.insert((k, sid), n) != Some(n) {
                changed = true;
            }
        }
        if changed {
            self.full = true;
        }
    }

    /// The number of the terminal pane `id` shows.
    pub(super) fn term_number(&self, id: PaneId) -> Option<usize> {
        self.term_numbers.get(&crate::mux::split_id(id)).copied()
    }
}

/// What a pane's terminal runs now: the command as its shell marked it;
/// with no mark (a shell that makes none, or one lost while a program
/// redraws), the program in front, as the session's process table has it,
/// the same the session names one no pane shows by. None at a prompt.
pub(super) fn pane_running(p: &Pane) -> Option<String> {
    // A command named once it has run a moment: one done at once (ll, cd)
    // never is, its name in and out of the sidebar and captions.
    if let Some(r) = p.shell.running.as_ref().filter(|_| !p.shell.at_prompt) {
        return (r.0.elapsed() >= NAMED_AFTER).then(|| r.2.trim().to_string()).filter(|s| !s.is_empty());
    }
    if p.shell.at_prompt {
        return None;
    }
    p.pty.busy().then(|| p.pty.foreground()).flatten()
}

/// How long a command runs before a pane is named by it.
const NAMED_AFTER: Duration = Duration::from_secs(1);

impl App {
    /// Terminal `sid` of machine `k` shown in a new jot window as well, as a
    /// link opened in a new one: the window starts taking it up (--show),
    /// on that machine's session (jot ssh, for another machine's).
    pub(super) fn open_in_new_window(&mut self, k: usize, sid: u64) {
        let Some(m) = self.machines.get(k) else { return };
        let exe = std::env::current_exe().unwrap_or_else(|_| std::path::PathBuf::from("jot"));
        let sid = sid.to_string();
        let mut args: Vec<&std::ffi::OsStr> = Vec::new();
        let host = m.client.host.clone();
        if let Some(h) = &host {
            args.push("ssh".as_ref());
            args.push(h.as_ref());
        }
        args.push("--show".as_ref());
        args.push(sid.as_ref());
        super::open_detached(&exe, &args);
    }
}

impl App {
    /// A new terminal in the pane you are in, as screen's Ctrl a c: the one
    /// it showed runs on, under it (Alt , and Alt . step back to it), and
    /// its own folder is the new one's here (its home on another machine).
    pub(super) fn new_terminal_here(&mut self) {
        let Some(at) = self.focused() else { return };
        if self.roam_holds(at) {
            return;
        }
        // On the workspace's machine, whatever machine the pane's terminal is
        // on (one brought in from another): in the pane's folder when it is
        // that machine's, here; else its home.
        let k = self.ws_machine(self.current);
        let cwd = match (k, crate::mux::split_id(at).0 == k) {
            (0, true) => self.panes.get(&at).and_then(|p| p.pty.cwd()).unwrap_or_else(pty::home),
            (0, false) => pty::home(),
            _ => PathBuf::from("~"),
        };
        self.target = k;
        let new = self.spawn(Start { cmd: String::new(), cwd, pane: None, host: None, key: None });
        let wi = self.current;
        self.stand_in(wi, at, new, true);
        self.changed();
    }
}

impl App {
    /// Another window (Ctrl Shift N), a jot of its own: it shows the
    /// session's workspaces, as every window does. Not from the quake
    /// window, which has its own.
    pub(super) fn new_window(&mut self) {
        if crate::quake_mode() {
            return self.open_jot_window();
        }
        let exe = std::env::current_exe().map(|e| std::path::PathBuf::from(e.to_string_lossy().trim_end_matches(" (deleted)"))).unwrap_or_else(|_| std::path::PathBuf::from("jot"));
        super::open_detached(&exe, &[]);
    }
}

#[cfg(test)]
mod name_tests {
    use super::term_name;

    /// A terminal running a command is named by its program, not by the cd
    /// or the setting before it; at a prompt, by its folder.
    #[test]
    fn a_terminal_is_named_by_its_program() {
        assert_eq!(term_name("~/scripts", Some("cd ~ && python3 -q")), "python3");
        assert_eq!(term_name("~/scripts", Some("RUST_LOG=1 /usr/bin/cargo run")), "cargo");
        assert_eq!(term_name("~/scripts", Some("claude --resume")), "claude");
        assert_eq!(term_name("~/scripts/jot", None), "jot");
        assert_eq!(term_name("~", None), "~");
    }
}

impl App {
    /// Workspace `wi`'s untouched terminals: opened and never used. Each a
    /// shell at its prompt that has run no command, has nothing typed at
    /// it, nothing running in it or under it, was not brought back with a
    /// past, has no name given, and is not the pane you are in. One is left
    /// when all of them are. A shell that does not mark its prompts never is.
    pub(super) fn untouched(&self, wi: usize) -> Vec<PaneId> {
        let Some(ws) = self.workspaces.get(wi) else { return Vec::new() };
        let mut ids = Vec::new();
        ws.root.panes(&mut ids);
        let focused = self.focused();
        let found: Vec<PaneId> = ids
            .iter()
            .copied()
            .filter(|id| Some(*id) != focused || wi != self.current)
            .filter(|id| {
                let Some(p) = self.panes.get(id) else { return false };
                let s = &p.shell;
                let typed = s.line.as_deref().map_or(s.input_at.is_some(), |l| !l.trim().is_empty());
                let (k, sid) = crate::mux::split_id(crate::mux::base_id(*id));
                s.marked && !s.used && s.at_prompt && !typed && pane_running(p).is_none() && !children(p) && self.given_name(k, sid).is_none()
            })
            .collect();
        // Not every one: the workspace keeps a pane.
        if found.len() == ids.len() {
            return found.into_iter().skip(1).collect();
        }
        found
    }

    /// Those ended, their panes closed.
    pub(super) fn close_untouched(&mut self, wi: usize, event_loop: &ActiveEventLoop) {
        for id in self.untouched(wi) {
            crate::debuglog::log(format!("pane {id:x}: untouched, closed"));
            if let Some(p) = self.panes.get_mut(&id) {
                p.pty.end = true;
            }
            self.close(id, event_loop);
        }
        self.full = true;
        self.redraw();
    }
}

/// Whether a pane's shell has a process under it (a job in the background):
/// asked of this machine's own, from /proc; another's is taken as having
/// none past what runs in front.
fn children(p: &Pane) -> bool {
    if p.pty.machine != 0 || p.pty.pid <= 0 {
        return false;
    }
    std::fs::read_to_string(format!("/proc/{0}/task/{0}/children", p.pty.pid)).is_ok_and(|s| !s.trim().is_empty())
}
