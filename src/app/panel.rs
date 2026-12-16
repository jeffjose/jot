//! jot's own panels (the "Side panels" boards): Notes, Clipboard and To-do
//! at the window's right, over every workspace, from their buttons in the
//! title bar. One at a time; the same button, or Esc twice, puts it away.
//! The panes and the roamer make room, as for the sidebar at the left. What
//! is in it is what a pane's Tools has (tools/), under a name of its own,
//! PANEL, in place of a pane's. Which one is up, and how wide, is the same
//! in every window and browser tab.

use super::tools::{Kept, Tab};
use super::*;
use serde::{Deserialize, Serialize};

/// jot's panel where a pane's Tools are asked for: no pane's name (the
/// machine's place in it is past any).
pub const PANEL: PaneId = 0x00FF_FFFF_FFFF_FFFF;

/// Those there are, as their buttons are.
pub const PANELS: [Tab; 3] = [Tab::Notes, Tab::Clipboard, Tab::Todo];

/// As wide as it starts, and the least it is, in logical pixels.
const WIDTH: i32 = 300;
const LEAST: i32 = 220;

/// Which is up, and how wide: kept for every window.
#[derive(Clone, Default, PartialEq, Debug, Serialize, Deserialize)]
pub struct Place {
    /// Its place among PANELS and one more; 0: none.
    #[serde(default)]
    pub up: u8,
    /// Logical pixels; 0: as it comes.
    #[serde(default)]
    pub width: i32,
}

pub(super) fn load() -> Kept<Place> {
    Kept::load("panel.toml")
}

/// How wide it is, `asked` for, in a window with `room` beside the sidebar:
/// never more than half of that.
fn width(asked: i32, least: i32, room: i32) -> i32 {
    asked.max(least).min(room / 2).max(0)
}

impl App {
    /// The one up.
    pub(super) fn panel_tab(&self) -> Option<Tab> {
        if crate::quake_mode() {
            return None;
        }
        PANELS.get((self.panel.v.up as usize).wrapping_sub(1)).copied()
    }

    /// How much of the window's width it takes, the gap at its right
    /// included.
    pub(super) fn panel_w(&self) -> i32 {
        if self.panel_tab().is_none() {
            return 0;
        }
        let asked = self.px(if self.panel.v.width > 0 { self.panel.v.width } else { WIDTH } as f32);
        width(asked, self.px(LEAST as f32), self.canvas.width - self.side_layout_w()) + self.card_gap()
    }

    /// Where it is.
    pub(super) fn panel_rect(&self) -> Option<Rect> {
        self.panel_tab()?;
        let (a, g) = (self.area(), self.card_gap());
        Some(Rect { x: a.x + a.w, y: a.y + g, w: self.panel_w() - g, h: (a.h - 2 * g).max(0) })
    }

    /// A button of the title bar's: that one up, in another's place, the
    /// keys its field's; up already, away.
    pub(super) fn panel_toggle(&mut self, tab: Tab) {
        let Some(i) = PANELS.iter().position(|t| *t == tab) else { return };
        let up = if self.panel_tab() == Some(tab) { 0 } else { i as u8 + 1 };
        self.todo_edit_end(PANEL);
        self.panel.edit(|p| p.up = up);
        self.panel_took();
        self.tools_focus = (up != 0).then_some(PANEL);
        if up != 0 && tab == Tab::Clipboard {
            self.clip_use(PANEL);
            self.clips_used = PANEL;
        }
    }

    /// Put away, the keys the pane's.
    pub(super) fn panel_away(&mut self) {
        if let Some(t) = self.panel_tab() {
            self.panel_toggle(t);
        }
    }

    /// Shown as it is kept now.
    fn panel_took(&mut self) {
        let tab = self.panel_tab();
        let v = self.tools.entry(PANEL).or_default();
        v.open = tab.is_some();
        if let Some(t) = tab {
            v.tab = t;
        } else if self.tools_focus == Some(PANEL) {
            self.tools_focus = None;
        }
        v.lit = None;
        self.full = true;
        self.relayout();
    }

    /// Changed in another window: so here.
    pub(super) fn panel_fresh(&mut self) {
        // (Not under the pointer dragging its edge.)
        if self.tools_drag != Some(PANEL) && self.panel.fresh() {
            self.panel_took();
        }
    }

    /// As the last window left it.
    pub(super) fn panel_open(&mut self) {
        self.panel_took();
    }

    /// Its edge dragged to `x`.
    pub(super) fn panel_drag(&mut self, x: i32) {
        let Some(r) = self.panel_rect() else { return };
        let w = ((r.x + r.w - x) as f32 / self.scale).round() as i32;
        let w = w.max(LEAST);
        if w != self.panel.v.width {
            self.panel.v.width = w;
            self.tools_dirty = true;
            self.full = true;
            self.relayout();
        }
    }

    /// And let go: kept.
    pub(super) fn panel_drag_end(&mut self) {
        let w = self.panel.v.width;
        self.panel.edit(|p| p.width = w);
    }

    /// What the roamer's button says of it while it is put away: something
    /// in it waits on you (amber), failed, or is done.
    pub(super) fn roamer_dot(&self) -> Option<u32> {
        if self.roam_beside() || self.roam_over() {
            return None;
        }
        let Some(ws) = self.roamer.ws.as_ref() else { return None };
        fn walk(app: &App, n: &Node, mask: &mut u8) {
            match n {
                Node::Pane(id) => {
                    if let Some((state, _, _)) = app.panes.get(id).and_then(|p| p.shell.need.as_ref()) {
                        if *state <= 4 {
                            *mask |= 1u8 << *state;
                        }
                    }
                }
                Node::Split { children, .. } => {
                    for c in children {
                        walk(app, c, mask);
                    }
                }
            }
        }
        let mut mask = 0u8;
        walk(self, &ws.root, &mut mask);
        if mask & (1 << 3) != 0 {
            Some(ACTIVITY)
        } else if mask & (1 << 4) != 0 {
            Some(0xE5484D)
        } else if mask & (1 << 2) != 0 {
            Some(0x3DBB7E)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_more_than_half() {
        assert_eq!(width(300, 220, 1600), 300);
        assert_eq!(width(100, 220, 1600), 220);
        assert_eq!(width(900, 220, 1000), 500);
        // A window narrower than twice the least: half of it all the same.
        assert_eq!(width(300, 220, 300), 150);
        assert_eq!(width(300, 220, 0), 0);
    }

    #[test]
    fn its_name_is_no_pane_s() {
        assert_eq!(crate::mux::base_id(PANEL), PANEL);
        assert!(crate::mux::split_id(PANEL).0 > 60_000);
    }
}
