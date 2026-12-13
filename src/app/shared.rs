//! Workspaces shared among windows. A machine's session keeps the
//! workspaces of every window on it that shares them (a regular window;
//! not the quake window, whose workspace is its own): their names, colors,
//! the terminals in them, how they are split and where the lines between
//! them are (a terminal has one size, so its pane has one share). Each
//! window shows them all and arranges nothing on its own but which pane has
//! the keys, and which workspace it shows.
//!
//! A window says its workspaces as it always has (its layout, see
//! App::save), each with its id and the change (rev) it is of; the session
//! takes what changed into its list and tells every window the list
//! (Output::Workspaces), with the terminals they do not have yet. Here, a
//! window takes the list in: a workspace new to it made, one changed by
//! another window made again from its terminals, one closed gone, and all
//! in the session's order.

use super::*;
use crate::mux::app_id;
use crate::persist::Spec;

/// How many shapes a window remembers having said of each workspace: one
/// of them told back by the session is its own change, not another's.
const SENT_KEPT: usize = 8;

impl App {
    /// Machine `k`'s session's shared workspaces, with the terminals in them
    /// this window did not have, now its.
    pub(super) fn sync_workspaces(&mut self, k: usize, specs: Vec<String>, held: Vec<crate::mux::Held>) {
        self.shares_with.insert(k);
        let mut given: Vec<u64> = held.iter().map(|h| h.pane).collect();
        for h in held {
            self.held.insert(app_id(k, h.pane), h);
        }
        // Given back on reconnecting, waiting for this list.
        given.extend(self.unclaimed.remove(&k).unwrap_or_default());
        let specs: Vec<WorkspaceSpec> = specs.iter().filter_map(|t| toml::from_str(t).ok()).collect();
        self.apply_shared(k, specs, &given);
    }

    /// What sync_workspaces does, again when terminals it waited for come.
    fn apply_shared(&mut self, k: usize, specs: Vec<WorkspaceSpec>, given: &[u64]) {
        if self.workspaces.is_empty() {
            return;
        }
        // The roamer is one of them, of this machine's session: the first, if
        // two windows made one at once. Taken in as a workspace is, then out of
        // the tabs again.
        let its = specs.iter().find(|s| k == 0 && s.roamer.is_some()).and_then(|s| s.id);
        let specs: Vec<WorkspaceSpec> = specs.into_iter().filter(|s| s.roamer.is_none() || s.id == its).collect();
        let mine = self.roamer.ws.as_ref().filter(|_| k == 0).map(|w| w.id);
        let apart = if k == 0 { self.roam_in(its) } else { None };
        self.roamer.id = its.or(mine);
        let ids: Vec<u64> = specs.iter().filter_map(|s| s.id).collect();
        let showing = self.workspaces.get(self.current).map(|w| w.id);
        crate::debuglog::log(format!("machine {k}: {} shared workspaces", specs.len()));
        // Closed in another window: shared once (it has a rev), on this
        // machine, and not in the list.
        let gone: Vec<usize> = (0..self.workspaces.len()).filter(|&wi| self.workspaces[wi].rev > 0 && self.ws_machine(wi) == k && !ids.contains(&self.workspaces[wi].id)).collect();
        for wi in gone.into_iter().rev() {
            self.drop_workspace(wi);
        }
        let mut missing: Vec<(usize, u64)> = Vec::new();
        for spec in &specs {
            let Some(id) = spec.id else { continue };
            let rev = spec.rev.unwrap_or(0);
            match self.workspaces.iter().position(|w| w.id == id) {
                Some(wi) => {
                    // This window's own change told back: it and the ones said
                    // before it done with. Another's: what was said before is
                    // past.
                    let shape = spec.shared_shape();
                    let ours = self.sent.get_mut(&id).is_some_and(|said| told_back(said, &shape));
                    let mine = self.ws_spec(wi, k).shared_shape();
                    crate::debuglog::log(format!("shared: {} rev {} -> {rev}: {}", spec.name, self.workspaces[wi].rev, if ours { "told back, this window's own" } else if mine == shape { "the same here" } else { "changed in another window, made again" }));
                    if let (false, Some(place)) = (ours, &spec.roamer) {
                        self.take_roam_place(place);
                    }
                    if !ours && mine != shape {
                        self.reshape(wi, k, spec, &mut missing);
                    }
                    self.workspaces[wi].rev = rev;
                }
                None => {
                    let before = self.workspaces.len();
                    if let Some(place) = &spec.roamer {
                        self.take_roam_place(place);
                    }
                    self.make_shared(k, spec, &mut missing);
                    if self.workspaces.len() > before {
                        let wi = self.workspaces.len() - 1;
                        self.workspaces[wi].rev = rev;
                    }
                }
            }
        }
        self.order_like(k, &ids);
        if k == 0 {
            self.roam_out(self.roamer.id.unwrap_or(0), apart);
            self.roamer.id = None;
        }
        let want = self.want_current.take().or(showing);
        if let Some(wi) = want.and_then(|id| self.workspaces.iter().position(|w| w.id == id)) {
            self.current = wi;
        }
        self.current = self.current.min(self.workspaces.len().saturating_sub(1));
        // Terminals given that no workspace here took up (one the window had
        // closed meanwhile): left to the session, as this window does not
        // show them.
        for p in given {
            let id = app_id(k, *p);
            if self.held.remove(&id).is_some() && self.views(id).is_empty() {
                if let Some(m) = self.machines.get(k) {
                    m.client.release(*p);
                }
            }
        }
        // Terminals this window can not show yet: one on another machine (a
        // workspace mixing machines), or one shown here already that wants a
        // view of its own. Only its machine's session can give it (with what
        // it printed): asked for, and the list taken in again when it comes;
        // meanwhile this window says nothing of its workspaces to machine
        // `k`, so as not to say them without it.
        if missing.is_empty() {
            self.sync_waiting.remove(&k);
            self.refused.retain(|(m, _)| *m != k);
        } else {
            missing.sort();
            missing.dedup();
            crate::debuglog::log(format!("machine {k}: terminals asked for, to take its shared workspaces in: {missing:?}"));
            self.sync_waiting.insert(k, (missing.clone(), specs));
            self.ask_for(&missing);
        }
        self.full = true;
        // Changed in another window, saved there as it should be: not saved
        // again here, which knows nothing of the panes shown there for a look.
        self.unsaved = true;
        self.relayout();
    }

    /// Terminals asked of their machines' sessions, each of those reached
    /// (one not yet reached is asked once it is: see ask_waiting).
    fn ask_for(&self, wanted: &[(usize, u64)]) {
        let mut by: std::collections::BTreeMap<usize, Vec<u64>> = Default::default();
        for (m, sid) in wanted {
            by.entry(*m).or_default().push(*sid);
        }
        for (m, sids) in by {
            if let Some(x) = self.machines.get(m).filter(|x| x.client.connected()) {
                x.client.take(sids);
            }
        }
    }

    /// Machine `m` reached: what lists of shared workspaces wait for of it,
    /// asked for now.
    pub(super) fn ask_waiting(&self, m: usize) {
        let wanted: Vec<(usize, u64)> = self.sync_waiting.values().flat_map(|(w, _)| w.iter().copied()).filter(|(x, _)| *x == m).collect();
        if !wanted.is_empty() {
            crate::debuglog::log(format!("machine {m} reached: asked for {wanted:?}"));
            self.ask_for(&wanted);
        }
    }

    /// Terminals taken from machine `m` (ToClient::Taken) that a list of
    /// shared workspaces waits for: in, and the list taken in again once
    /// it has all it asked for. One asked for and not given has ended: it is
    /// left out, and not asked for again. Given back when no list waits for
    /// them.
    pub(super) fn shared_taken(&mut self, m: usize, held: Vec<crate::mux::Held>) -> Option<Vec<crate::mux::Held>> {
        let k = self.sync_waiting.iter().find(|(_, (wanted, _))| wanted.iter().any(|(x, _)| *x == m) && held.iter().all(|h| wanted.contains(&(m, h.pane)))).map(|(k, _)| *k);
        let Some(k) = k else { return Some(held) };
        let (mut wanted, specs) = self.sync_waiting.remove(&k)?;
        let given: Vec<u64> = held.iter().map(|h| h.pane).collect();
        for h in held {
            self.held.insert(app_id(m, h.pane), h);
        }
        for (x, sid) in wanted.iter().filter(|(x, sid)| *x == m && !given.contains(sid)) {
            crate::debuglog::log(format!("shared: terminal {x}:{sid} asked for and not given: ended, left out"));
            self.refused.push((*x, *sid));
        }
        wanted.retain(|(x, _)| *x != m);
        if wanted.is_empty() {
            self.apply_shared(k, specs, &[]);
        } else {
            self.sync_waiting.insert(k, (wanted, specs));
        }
        None
    }

    /// Workspace `wi` as machine `k`'s session has it (see App::save).
    pub(super) fn ws_spec(&self, wi: usize, k: usize) -> WorkspaceSpec {
        let ws = &self.workspaces[wi];
        let describe = |id: PaneId| {
            let m = crate::mux::split_id(id).0;
            let host = self.host_for(m, k);
            let empty = ws.spaces.contains(&id);
            // (A saved layout names terminals by base id: any view of one.)
            let pane = self.panes.get(&id).or_else(|| self.panes.iter().find(|(p, _)| crate::mux::base_id(**p) == crate::mux::base_id(id)).map(|(_, p)| p));
            match pane {
                Some(p) => (p.cmd.clone(), p.pty.cwd(), empty, host),
                None => (String::new(), None, empty, host),
            }
        };
        let saved = ws.saved.as_ref().map(|n| persist::spec(n, &describe));
        let roamer = (self.roamer.id == Some(ws.id)).then(|| self.roam_place());
        WorkspaceSpec { roamer, name: ws.name.clone(), layout: Some(persist::spec(&ws.root, &describe)), accent: ws.accent.clone(), theme: ws.theme.clone(), on_open: ws.on_open.clone(), on_focus: ws.on_focus.clone(), id: Some(ws.id), rev: Some(ws.rev), saved, mark: ws.mark, tint: ws.tint.clone(), focus: Some(crate::mux::split_id(crate::mux::base_id(ws.focus)).1), ..Default::default() }
    }

    /// Remembered as said to the session: told back, it is this window's.
    pub(super) fn said_shape(&mut self, id: u64, shape: String) {
        let kept = self.sent.entry(id).or_default();
        if kept.last() != Some(&shape) {
            kept.push(shape);
            if kept.len() > SENT_KEPT {
                kept.remove(0);
            }
        }
    }

    /// A shared workspace new to this window, made from its terminals.
    fn make_shared(&mut self, k: usize, spec: &WorkspaceSpec, missing: &mut Vec<(usize, u64)>) {
        let Some(layout) = &spec.layout else { return };
        let mut used = self.shown_ids();
        let Some(root) = self.node_for(layout, k, &mut used, missing) else { return };
        let mut ids = Vec::new();
        root.panes(&mut ids);
        crate::debuglog::log(format!("shared: workspace {} made, on machine {k}, {} panes", spec.name, ids.len()));
        let id = spec.id.unwrap_or_else(new_ws_id);
        let name = if spec.name.is_empty() { sidebar::random_name() } else { spec.name.clone() };
        // As saved where it was made (a draft there is one here), else as it is.
        let saved = spec.saved.as_ref().and_then(|s| self.saved_from_spec(s, k)).or_else(|| Some(super::draft::base_node(&root)));
        self.workspaces.push(Workspace { id, rev: spec.rev.unwrap_or(0), home: k, name, focus: spec.focus.and_then(|sid| ids.iter().copied().find(|i| crate::mux::split_id(crate::mux::base_id(*i)).1 == sid)).unwrap_or(ids[0]), root, zoom: None, accent: spec.accent.clone(), theme: spec.theme.clone(), on_open: spec.on_open.clone(), on_focus: spec.on_focus.clone(), broadcast: false, left_out: Vec::new(), minimized: Vec::new(), spaces: Vec::new(), open: true, saved, mark: spec.mark, tint: spec.tint.clone() });
        self.infer_peeks(self.workspaces.len() - 1);
    }

    /// Workspace `wi` made again as another window changed it: its name,
    /// colors, and its panes as the change has them, the terminals this
    /// window shows reused; focus and zoom kept where they still can be.
    /// The terminals it shows no more, let go.
    fn reshape(&mut self, wi: usize, k: usize, spec: &WorkspaceSpec, missing: &mut Vec<(usize, u64)>) {
        {
            let ws = &mut self.workspaces[wi];
            ws.name = if spec.name.is_empty() { ws.name.clone() } else { spec.name.clone() };
            ws.accent = spec.accent.clone();
            ws.theme = spec.theme.clone();
            // Its mark and color as given where it was made (a session from
            // before them has none: this window's kept).
            if spec.mark.is_some() {
                ws.mark = spec.mark;
            }
            if spec.tint.is_some() {
                ws.tint = spec.tint.clone();
            }
        }
        // Saved in another window: saved here too.
        if let Some(saved) = spec.saved.as_ref().and_then(|s| self.saved_from_spec(s, k)) {
            self.workspaces[wi].saved = Some(saved);
            self.side_dirty = true;
        }
        let Some(layout) = &spec.layout else { return };
        let mut was = Vec::new();
        self.workspaces[wi].root.panes(&mut was);
        let mine = self.ws_spec(wi, k).layout.map(|l| persist::shape(&l));
        if mine.as_deref() == Some(persist::shape(layout).as_str()) {
            // Only a line between panes moved: moved here.
            sizes_as(&mut self.workspaces[wi].root, layout);
            return;
        }
        // Those shown in its other workspaces (and pop-outs) are not this
        // one's to reuse; its own are.
        let mut used = self.shown_ids();
        used.retain(|id| !was.contains(id));
        let Some(root) = self.node_for(layout, k, &mut used, missing) else { return };
        let mut now = Vec::new();
        root.panes(&mut now);
        let ws = &mut self.workspaces[wi];
        ws.root = root;
        if !now.contains(&ws.focus) {
            ws.focus = now[0];
        }
        if ws.zoom.is_some_and(|z| !now.contains(&z)) {
            ws.zoom = None;
        }
        ws.spaces.retain(|s| now.contains(s));
        ws.minimized.retain(|m| now.contains(m));
        ws.left_out.retain(|m| now.contains(m));
        self.infer_peeks(wi);
        for id in was.into_iter().filter(|id| !now.contains(id)) {
            self.let_go_shown(id);
        }
    }

    /// A pane here no workspace shows any more: its terminal, still running
    /// and shown nowhere else here, left to the session (its last view
    /// gone, the session is told so; see Pty's drop).
    fn let_go_shown(&mut self, id: PaneId) {
        if self.shown_ids().contains(&id) {
            return;
        }
        self.let_go(id);
    }

    /// Workspace `wi` gone here, closed in another window: its terminals
    /// left to the session (ended there, or shown in its other workspaces
    /// here).
    fn drop_workspace(&mut self, wi: usize) {
        crate::debuglog::log(format!("shared: workspace {} closed elsewhere", self.workspaces[wi].name));
        let ws = self.workspaces.remove(wi);
        let mut ids = Vec::new();
        ws.root.panes(&mut ids);
        for id in ids {
            self.let_go_shown(id);
        }
        if self.current > wi || self.current >= self.workspaces.len() {
            self.current = self.current.saturating_sub(1);
        }
        // None left: a new one, as a window always has one.
        if self.workspaces.is_empty() {
            self.add_workspace(&WorkspaceSpec { cwd: Some("~".into()), ..Default::default() });
            self.current = 0;
        }
    }

    /// Every pane the window's workspaces, pop-outs and roaming terminal
    /// show.
    pub(super) fn shown_ids(&self) -> Vec<PaneId> {
        let mut ids = Vec::new();
        for ws in &self.workspaces {
            ws.root.panes(&mut ids);
        }
        ids.extend(self.popouts.iter().map(|p| p.pane));
        ids.extend(self.roam_all());
        ids
    }

    /// A shared layout's panes, for machine `k`: each terminal shown by a
    /// pane here that `used` does not have already, else a new view of it
    /// from what the session gave; one this window can not show yet (shown
    /// here already, and not given again) added to `missing`, and left out
    /// until it comes; one gone (an ended shell, empty space), left out.
    fn node_for(&mut self, spec: &Spec, k: usize, used: &mut Vec<PaneId>, missing: &mut Vec<(usize, u64)>) -> Option<Node> {
        match spec {
            Spec::Pane { id: Some(sid), host, .. } => {
                // On the session's machine, or another's (a workspace mixing
                // machines), by the name it was written with.
                let m = match host {
                    None => k,
                    Some(h) => self.machine_for(h),
                };
                let base = app_id(m, *sid);
                if let Some(v) = self.views(base).into_iter().find(|v| !used.contains(v)) {
                    used.push(v);
                    return Some(Node::Pane(v));
                }
                if self.held.contains_key(&base) {
                    self.target = m;
                    let v = self.spawn(Start { cmd: String::new(), cwd: pty::home(), pane: Some(*sid), host: None, key: None });
                    used.push(v);
                    return Some(Node::Pane(v));
                }
                // Asked of its machine: another's, or one shown here already
                // that wants a view of its own; not one asked for already
                // and not given (ended).
                if !self.refused.contains(&(m, *sid)) && (m != k || !self.views(base).is_empty()) {
                    missing.push((m, *sid));
                }
                None
            }
            Spec::Across { v: kids, sizes } | Spec::Down { h: kids, sizes } => {
                let dir = if matches!(spec, Spec::Across { .. }) { Dir::Across } else { Dir::Down };
                let mut children = Vec::new();
                let mut shares = Vec::new();
                for (i, kid) in kids.iter().enumerate() {
                    if let Some(n) = self.node_for(kid, k, used, missing) {
                        children.push(n);
                        shares.push(sizes.get(i).copied().filter(|s| *s > 0.0).unwrap_or(1.0 / kids.len().max(1) as f32));
                    }
                }
                match children.len() {
                    0 => None,
                    1 => children.pop(),
                    _ => {
                        let total: f32 = shares.iter().sum();
                        Some(Node::Split { dir, children, sizes: shares.iter().map(|s| s / total).collect() })
                    }
                }
            }
            _ => None,
        }
    }

    /// Machine `k`'s workspaces put in the order of `ids` (the session's),
    /// in the places they have among the window's; the others where they
    /// are.
    fn order_like(&mut self, k: usize, ids: &[u64]) {
        let slots: Vec<usize> = (0..self.workspaces.len()).filter(|&wi| self.ws_machine(wi) == k && ids.contains(&self.workspaces[wi].id)).collect();
        if slots.len() < 2 {
            return;
        }
        let showing = self.workspaces.get(self.current).map(|w| w.id);
        let mut those: Vec<Workspace> = Vec::new();
        for &wi in slots.iter().rev() {
            those.push(self.workspaces.remove(wi));
        }
        those.sort_by_key(|w| ids.iter().position(|i| *i == w.id).unwrap_or(usize::MAX));
        for (&wi, w) in slots.iter().zip(those) {
            self.workspaces.insert(wi, w);
        }
        if let Some(wi) = showing.and_then(|id| self.workspaces.iter().position(|w| w.id == id)) {
            self.current = wi;
        }
    }
}

impl App {
    /// The window's state in full (`jot list -v`): each workspace with its
    /// id, rev and machine, its layout as the session has it, and each pane
    /// with its terminal (machine:session name, its view), sidebar number,
    /// what it shows; the terminals in no pane here; the machines and
    /// whether their sessions share.
    pub(super) fn debug_state(&self) -> String {
        let mut out = String::from("\n-- workspaces\n");
        for (wi, ws) in self.workspaces.iter().enumerate() {
            let k = self.ws_machine(wi);
            out += &format!("{} {}  id {:x} rev {}  machine {k}{}\n", wi + 1, ws.name, ws.id, ws.rev, if wi == self.current { "  (here)" } else { "" });
            self.debug_tree(&ws.root, ws, 3, &mut out);
        }
        out += "-- terminals in no pane here\n";
        for f in self.free_terminals() {
            let n = self.term_numbers.get(&(f.k, f.sid)).map_or(String::from("-"), |n| n.to_string());
            out += &format!("   {}:{}  #{n}  {}{}\n", f.k, f.sid, f.label, if f.elsewhere { "  (another window's)" } else { "" });
        }
        out += "-- machines\n";
        for (k, m) in self.machines.iter().enumerate() {
            out += &format!("   {k} {}  {}{}{}\n", m.host.as_deref().unwrap_or("(this one)"), if m.client.connected() { "reached" } else { "not reached" }, if self.shares_with.contains(&k) { ", shares" } else { "" }, if self.sync_waiting.contains_key(&k) { ", waiting for terminals" } else { "" });
        }
        for r in self.roam_all() {
            out += &format!("-- roaming {r:x}\n");
        }
        for p in &self.popouts {
            out += &format!("-- popped out {:x}\n", p.pane);
        }
        out
    }
}

impl App {
    /// A workspace's layout, one line a split or pane, nested: each split
    /// its direction and shares, each pane its terminal (machine:session
    /// name, view), sidebar number, size, caption and marks.
    fn debug_tree(&self, node: &Node, ws: &Workspace, indent: usize, out: &mut String) {
        let pad = " ".repeat(indent);
        match node {
            Node::Split { dir, children, sizes } => {
                let way = if matches!(dir, Dir::Across) { "side by side" } else { "stacked" };
                let shares = sizes.iter().map(|s| format!("{:.0}%", s * 100.0)).collect::<Vec<_>>().join(" ");
                *out += &format!("{pad}{way} [{shares}]\n");
                for c in children {
                    self.debug_tree(c, ws, indent + 3, out);
                }
            }
            Node::Pane(id) => {
                let (m, sid) = crate::mux::split_id(*id);
                let view = id >> 56;
                let n = self.term_numbers.get(&(m, sid)).map_or(String::from("-"), |n| n.to_string());
                let state = match self.panes.get(id) {
                    Some(p) => format!("{}x{} {}{}", p.cols, p.rows, p.caption, if p.pty.end { " (ended)" } else { "" }),
                    None => "(no pane)".into(),
                };
                let marks = [(ws.focus == *id, "focus"), (ws.zoom == Some(*id), "zoom"), (ws.spaces.contains(id), "space"), (ws.minimized.contains(id), "minimized")].iter().filter(|(on, _)| *on).map(|(_, w)| *w).collect::<Vec<_>>().join(",");
                *out += &format!("{pad}#{n}  terminal {m}:{sid}{}  {state}  {marks}\n", if view > 0 { format!(" (view {view})") } else { String::new() });
            }
        }
    }
}

impl App {
    /// The machine a host name in a shared layout is: this one when it is
    /// this machine's own name (a window here, the layout written by one on
    /// another machine), else that machine, reached if it is not already.
    pub(super) fn machine_for(&mut self, host: &str) -> usize {
        if host == hostname() {
            return 0;
        }
        self.machine(host)
    }

    /// How machine `m` is named to machine `k`'s session: none for its own,
    /// this machine by its name, another as this window reaches it.
    pub(super) fn host_for(&self, m: usize, k: usize) -> Option<String> {
        match m {
            _ if m == k => None,
            0 => Some(hostname()),
            _ => self.machines.get(m).and_then(|x| x.host.clone()),
        }
    }
}

/// A layout's lines between panes put where another of the same shape has
/// them.
fn sizes_as(node: &mut Node, spec: &Spec) {
    let (Node::Split { children, sizes, .. }, Spec::Across { v: kids, sizes: theirs } | Spec::Down { h: kids, sizes: theirs }) = (node, spec) else { return };
    if children.len() != kids.len() {
        return;
    }
    *sizes = persist::shares(theirs, kids.len()).into_iter().map(|s| s as f32 / 1000.0).collect();
    for (c, k) in children.iter_mut().zip(kids) {
        sizes_as(c, k);
    }
}

/// Whether `shape`, told back by the session, is one this window said (in
/// `said`, oldest first): then it and those said before it are done with.
/// Not one it said: another window's change, and what was said before is
/// past (all of it done with).
fn told_back(said: &mut Vec<String>, shape: &str) -> bool {
    match said.iter().position(|s| s == shape) {
        Some(i) => {
            said.drain(..=i);
            true
        }
        None => {
            said.clear();
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::told_back;

    fn said(shapes: &[&str]) -> Vec<String> {
        shapes.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn its_own_change_told_back_is_not_another_s() {
        let mut s = said(&["a(p1,p2)"]);
        assert!(told_back(&mut s, "a(p1,p2)"));
        assert!(s.is_empty());
    }

    /// Two splits in a row: the first told back while the window shows the
    /// second, which it must not undo.
    #[test]
    fn an_earlier_change_told_back_after_a_later_one_is_its_own() {
        let mut s = said(&["a(p1,p2)", "a(p1,p2,p3)"]);
        assert!(told_back(&mut s, "a(p1,p2)"));
        assert_eq!(s, said(&["a(p1,p2,p3)"]));
        assert!(told_back(&mut s, "a(p1,p2,p3)"));
    }

    /// The bug a pane closed in another window made: the window had said
    /// the one-pane shape before (as it took the workspace in), and took
    /// the other's change back to it for its own.
    #[test]
    fn a_shape_said_long_ago_is_not_mistaken_for_its_own() {
        let mut s = said(&["p2", "a(p2,p3)"]);
        assert!(told_back(&mut s, "a(p2,p3)"));
        // Another window closes p3: "p2" again, which this one said once.
        assert!(!told_back(&mut s, "p2"));
    }

    #[test]
    fn another_window_s_change_clears_what_was_said() {
        let mut s = said(&["a(p1,p2)"]);
        assert!(!told_back(&mut s, "d(p1,p2)"));
        assert!(s.is_empty());
    }
}

impl App {
    /// `jot tree`: machine by machine, every workspace on it, one a line,
    /// this window's and every other's (the quake window's said so), its
    /// layout written short, to be copied: a(..) side by side, d(..)
    /// stacked, a terminal by its number, one on another machine as
    /// machine:number. Then, on one line, its terminals no window shows.
    pub(super) fn tree(&self) -> String {
        let mut out = String::new();
        let shown_k: Vec<usize> = (0..self.machines.len()).filter(|&k| k == 0 || self.machines[k].added || (0..self.workspaces.len()).any(|wi| self.ws_machine(wi) == k) || !self.machines[k].listing.is_empty()).collect();
        for k in shown_k {
            // Said only of this machine, and of one that can not be reached.
            let state = if k == 0 {
                "  (this machine)"
            } else if self.machines[k].client.connected() {
                ""
            } else {
                "  (not reached)"
            };
            out += &format!("{}{state}\n", self.machine_name(k));
            let mut items: Vec<String> = Vec::new();
            for wi in (0..self.workspaces.len()).filter(|&wi| self.ws_machine(wi) == k) {
                let ws = &self.workspaces[wi];
                items.push(format!("{}{}  {}", ws.name, if wi == self.current { "  (shown)" } else { "" }, self.terse_node(&ws.root, k)));
            }
            // Other windows' workspaces, as the session lists them (the quake
            // window's, a window's on a session that does not share, one of
            // a window gone); and its terminals in no workspace: in no window.
            let mut free: Vec<String> = Vec::new();
            for l in self.machines[k].listing.iter() {
                if !l.label.is_empty() {
                    if let Some(&sid) = l.panes.first().filter(|sid| !self.panes.keys().any(|id| crate::mux::split_id(*id) == (k, **sid))) {
                        let n = self.term_numbers.get(&(k, sid)).map_or(String::from("?"), |n| n.to_string());
                        free.push(format!("{n} {}", super::terminals::term_name(&l.label, None)));
                    }
                    continue;
                }
                let Ok(spec) = toml::from_str::<WorkspaceSpec>(&l.spec) else { continue };
                let Some(layout) = &spec.layout else { continue };
                let whose = if spec.name == super::quake::QUAKE_WORKSPACE { "  (the quake window)" } else { "" };
                let name = if spec.name.is_empty() { "workspace" } else { spec.name.as_str() };
                items.push(format!("{name}{whose}  {}", self.terse_spec(layout, k)));
            }
            if !free.is_empty() {
                items.push(format!("in no window: {}", free.join(", ")));
            }
            for (i, item) in items.iter().enumerate() {
                out += &format!("{}{item}\n", if i + 1 == items.len() { "└─ " } else { "├─ " });
            }
        }
        out
    }

    /// A terminal as the tree writes it: its number; on another machine than
    /// `k`, that machine's name before it.
    fn terse_terminal(&self, m: Option<usize>, host: Option<&str>, sid: u64, k: usize) -> String {
        let n = m.and_then(|m| self.term_numbers.get(&(m, sid))).map_or(String::from("?"), |n| n.to_string());
        match (m, host) {
            (Some(m), _) if m == k => n,
            (Some(m), _) => format!("{}:{n}", self.machine_name(m)),
            (None, Some(h)) => format!("{h}:{n}"),
            (None, None) => n,
        }
    }

    /// One of this window's layouts, written short (see tree).
    fn terse_node(&self, node: &Node, k: usize) -> String {
        match node {
            Node::Pane(id) => {
                let (m, sid) = crate::mux::split_id(*id);
                self.terse_terminal(Some(m), None, sid, k)
            }
            Node::Split { dir, children, .. } => format!("{}({})", if matches!(dir, Dir::Across) { "a" } else { "d" }, children.iter().map(|c| self.terse_node(c, k)).collect::<Vec<_>>().join(",")),
        }
    }

    /// A layout as a session lists it, written short (see tree).
    fn terse_spec(&self, node: &Spec, k: usize) -> String {
        match node {
            Spec::Pane { id: Some(sid), host, .. } => {
                let m = match host.as_deref() {
                    None => Some(k),
                    Some(h) if h == hostname() => Some(0),
                    Some(h) => self.machines.iter().position(|x| x.host.as_deref() == Some(h)),
                };
                self.terse_terminal(m, host.as_deref(), *sid, k)
            }
            Spec::Across { v: kids, .. } => format!("a({})", kids.iter().map(|c| self.terse_spec(c, k)).collect::<Vec<_>>().join(",")),
            Spec::Down { h: kids, .. } => format!("d({})", kids.iter().map(|c| self.terse_spec(c, k)).collect::<Vec<_>>().join(",")),
            _ => String::from("?"),
        }
    }
}
