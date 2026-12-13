//! Activity ("P4" and "P5a" on the "jot: refresh, with Rex" canvas): what
//! the programs in the panes say of themselves, gathered in one place. A
//! program asks to be looked at by the bell or a desktop notice (OSC 9, OSC
//! 777: Claude Code's notices when it waits on you), and says what it is
//! doing by Rex's program status (OSC 7501): working, done, waiting on you,
//! failed. The title bar's bell says how many wait on you and opens the
//! list; a workspace's tab is ringed while one of its panes waits. Being in
//! the pane puts away what it said, but for working.

use super::roamer::ROAMER;
use super::*;
use crate::palette::{Action, Item};

/// A pane's program and what it said.
pub(super) struct Doing {
    pub id: PaneId,
    pub wi: usize,
    /// 1 working, 2 done, 3 waiting on you, 4 failed.
    pub state: u8,
    pub what: String,
    pub since: Instant,
    pub program: String,
}

impl App {
    /// Every pane's say, a pane once though it shows in two workspaces.
    pub(super) fn activity(&self) -> Vec<Doing> {
        let mut out: Vec<Doing> = Vec::new();
        for (wi, ws) in self.workspaces.iter().enumerate().chain(self.roamer.ws.as_ref().map(|ws| (ROAMER, ws))) {
            let mut ids = Vec::new();
            ws.root.panes(&mut ids);
            for id in ids {
                if out.iter().any(|d| crate::mux::base_id(d.id) == crate::mux::base_id(id)) {
                    continue;
                }
                let Some(p) = self.panes.get(&id) else { continue };
                let Some((state, what, since)) = &p.shell.need else { continue };
                let program = terminals::pane_running(p)
                    .and_then(|r| r.split_whitespace().next().map(|w| w.rsplit('/').next().unwrap_or(w).to_string()))
                    .unwrap_or_else(|| self.terminal_label(id));
                out.push(Doing { id, wi, state: *state, what: what.clone(), since: *since, program });
            }
        }
        out
    }

    /// How many wait on you.
    pub(super) fn waiting_count(&self) -> usize {
        self.activity().iter().filter(|d| d.state == 3).count()
    }

    /// Workspace `wi` has a pane waiting on you.
    pub(super) fn ws_waiting(&self, wi: usize) -> bool {
        self.activity().iter().any(|d| d.wi == wi && d.state == 3)
    }

    /// The pane you are in, the window in front: what it said that wanted
    /// you put away (done, waiting, failed). True when something went.
    pub(super) fn activity_seen(&mut self) -> bool {
        if !self.focused_window {
            return false;
        }
        let Some(f) = self.focused() else { return false };
        let Some(p) = self.panes.get_mut(&f) else { return false };
        if p.shell.need.as_ref().is_some_and(|n| n.0 >= 2) {
            p.shell.need = None;
            return true;
        }
        false
    }

    /// The list, down from the bell at `anchor`: those waiting on you,
    /// failed, done, then working; each its workspace, its program and what
    /// it said, and how long ago. A row goes to its pane.
    pub(super) fn activity_menu(&mut self, anchor: Rect) {
        let mut all = self.activity();
        // Nothing: the same popover under the bell, its empty state, not a
        // toast at the far corner.
        if all.is_empty() {
            let at = ((anchor.x + anchor.w - self.px(300.0)).max(0), anchor.y + anchor.h + self.px(4.0));
            self.palette = None;
            self.menu_at = at;
            let head = super::overlay::MenuHead { title: "Nothing needs you".into(), sub: String::new(), swatch: None };
            self.menu = Some(super::overlay::Menu { items: Vec::new(), at, hover: None, children: Vec::new(), open: None, icons: Vec::new(), cogs: Vec::new(), top: None, head: Some(head) });
            self.hang_under(anchor);
            self.full = true;
            return self.redraw();
        }
        let rank = |s: u8| match s {
            3 => 0,
            4 => 1,
            2 => 2,
            _ => 3,
        };
        all.sort_by_key(|d| (rank(d.state), std::cmp::Reverse(d.since)));
        let mut items: Vec<Option<Item>> = Vec::new();
        let mut marks: Vec<Option<(char, u32)>> = Vec::new();
        let dim = self.cur_theme.chrome().dim;
        let mut last = None;
        for d in &all {
            if last.is_some_and(|l| l != rank(d.state)) {
                items.push(None);
                marks.push(None);
            }
            last = Some(rank(d.state));
            use crate::canvas::icons;
            marks.push(Some((
                match d.state {
                    3 => icons::BELL,
                    4 => icons::DANGER,
                    2 => icons::CHECK,
                    _ => icons::PLAY,
                },
                dim,
            )));
            let ws = self.workspaces.get(d.wi).map(|w| w.name.clone()).unwrap_or_default();
            let what = if d.what.is_empty() {
                match d.state {
                    3 => "wants you",
                    4 => "failed",
                    2 => "done",
                    _ => "working",
                }
                .to_string()
            } else {
                d.what.clone()
            };
            let label = format!("{ws} · {} · {what}", d.program);
            items.push(Some(Item { label, hint: super::commands::human(d.since.elapsed()), action: Action::GoPane(d.id) }));
        }
        self.open_items_menu(items);
        if let Some(m) = &mut self.menu {
            m.icons = marks;
        }
        self.hang_under(anchor);
        self.redraw();
    }

    /// The menu up, hung under the bell: its right edge on the bell's, as
    /// wide as it measures.
    fn hang_under(&mut self, anchor: Rect) {
        let w = self.menu_boxes().map_or(0, |(b, _)| b.rect.w);
        let at = ((anchor.x + anchor.w - w).max(0), anchor.y + anchor.h + self.px(4.0));
        self.menu_at = at;
        if let Some(m) = &mut self.menu {
            m.at = at;
        }
    }

    /// A row of Activity chosen: its pane, in its workspace.
    pub(super) fn go_pane(&mut self, id: PaneId) {
        if self.roam_holds(id) {
            return self.go_roam(id);
        }
        if let Some(wi) = self.workspaces.iter().position(|w| w.root.contains(id)) {
            self.go_to(wi);
            self.set_focus(id);
            self.full = true;
            self.redraw();
        }
    }
}
