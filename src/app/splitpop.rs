//! The split button's popover (PC11 on the "jot: not built yet" canvas).
//! A pane header has one split button: a click splits the pane along its
//! longer side. Rested on a moment, a small row of buttons opens under it:
//! split right, split down, this pane alone, minimize, pop out, each named
//! in its tooltip; the way the button splits lit. It goes as the pointer
//! leaves it and the button, with a click elsewhere, or a key.

use super::*;
use crate::canvas::{icons, mix};

/// How long the pointer rests on the button before the row opens.
const AFTER: Duration = Duration::from_millis(400);

#[derive(Clone, Copy, PartialEq, Debug)]
enum Do {
    Right,
    Down,
    Alone,
    Minimize,
    PopOut,
}

const ALL: [Do; 5] = [Do::Right, Do::Down, Do::Alone, Do::Minimize, Do::PopOut];

pub(super) struct SplitPop {
    pane: PaneId,
    anchor: Rect,
    rect: Rect,
    hits: Vec<(Rect, Do)>,
    lit: Option<Do>,
}

impl App {
    /// The way pane `id`'s split button splits: along its longer side.
    pub(super) fn split_way(&self, id: PaneId) -> Dir {
        match self.panes.get(&id).map(|p| p.rect) {
            Some(r) if r.h > r.w => Dir::Down,
            _ => Dir::Across,
        }
    }

    pub(super) fn close_split_pop(&mut self) {
        self.split_pop_due = None;
        if self.split_pop.take().is_some() {
            self.full = true;
            self.redraw();
        }
    }

    /// The pointer moved: the row due after a rest on a split button, its
    /// buttons lit, or gone off it and the button. True when it is on the
    /// row (the move is its).
    pub(super) fn split_pop_track(&mut self, x: i32, y: i32) -> bool {
        let slack = self.px(6.0);
        let grow = |r: Rect| Rect { x: r.x - slack, y: r.y - slack, w: r.w + 2 * slack, h: r.h + 2 * slack };
        if let Some(pop) = self.split_pop.as_mut() {
            let (a, r) = (pop.anchor, pop.rect);
            let bridge = Rect { x: a.x.min(r.x), y: a.y, w: (a.x + a.w).max(r.x + r.w) - a.x.min(r.x), h: r.y - a.y };
            if grow(r).contains(x, y) {
                let lit = pop.hits.iter().find(|(h, _)| h.contains(x, y)).map(|(_, d)| *d);
                if lit != pop.lit {
                    pop.lit = lit;
                    self.full = true;
                    self.redraw();
                }
                if let Some(w) = &self.window {
                    w.set_cursor(CursorIcon::Default);
                }
                return true;
            }
            if grow(a).contains(x, y) || bridge.contains(x, y) {
                return false;
            }
            self.close_split_pop();
            return false;
        }
        let on = self.multi_tags.iter().find(|(r, _, k)| *k == watch::Tag::Split && r.contains(x, y)).map(|(r, id, _)| (*id, *r));
        match on {
            Some((id, r)) => {
                if self.split_pop_due.is_none_or(|(d, _, _)| d != id) {
                    self.split_pop_due = Some((id, r, Instant::now() + AFTER));
                }
            }
            None => self.split_pop_due = None,
        }
        false
    }

    /// When the row is due: opened then. The time to wake for it.
    pub(super) fn split_pop_tick(&mut self) -> Option<Instant> {
        let (id, anchor, due) = self.split_pop_due?;
        if due > Instant::now() {
            return Some(due);
        }
        self.split_pop_due = None;
        if anchor.contains(self.pointer.0, self.pointer.1) && self.menu.is_none() {
            self.split_pop = Some(SplitPop { pane: id, anchor, rect: Rect::default(), hits: Vec::new(), lit: None });
            self.full = true;
            self.redraw();
        }
        None
    }

    pub(super) fn draw_split_pop(&mut self) {
        let Some(pop) = self.split_pop.as_ref() else { return };
        let (id, anchor, lit) = (pop.pane, pop.anchor, pop.lit);
        let c = self.cur_theme.chrome();
        let b = self.px(30.0);
        let pad = self.px(4.0);
        let w = b * ALL.len() as i32 + pad * 2 + self.px(2.0) * (ALL.len() as i32 - 1);
        let h = b + pad * 2;
        // Under the button, its right edge on the button's (inside the window).
        let x = (anchor.x + anchor.w - w).clamp(self.px(4.0), (self.canvas.width - w - self.px(4.0)).max(0));
        let y = anchor.y + anchor.h + self.px(4.0);
        let r = Rect { x, y, w, h };
        let s = self.px(18.0);
        let area = Rect { x: r.x - s, y: r.y - s, w: r.w + 2 * s, h: r.h + 2 * s };
        self.float_save(area);
        self.canvas.panel(r, self.px(8.0), c.panel, c.edge);
        let way = self.split_way(id);
        let zoomed = self.ws().zoom.is_some();
        let mut hits = Vec::new();
        let mut bx = r.x + pad;
        let icon = self.px(16.0);
        for d in ALL {
            let br = Rect { x: bx, y: r.y + pad, w: b, h: b };
            let now = matches!((d, way), (Do::Right, Dir::Across) | (Do::Down, Dir::Down));
            if lit == Some(d) {
                self.canvas.round_fill(br, self.px(6.0), mix(c.panel, c.text, 46), 255);
            } else if now {
                self.canvas.round_fill(br, self.px(6.0), mix(c.panel, c.text, 22), 255);
            }
            let ink = if lit == Some(d) || now { c.text } else { c.dim };
            let q = Rect { x: br.x + (b - icon) / 2, y: br.y + (b - icon) / 2, w: icon, h: icon };
            match d {
                Do::Right | Do::Down => {
                    let line = self.px(1.25).max(1);
                    self.canvas.ring(q, self.px(2.5), line, ink);
                    if d == Do::Right {
                        self.canvas.fill(Rect { x: q.x + (icon - line) / 2, y: q.y, w: line, h: icon }, ink);
                    } else {
                        self.canvas.fill(Rect { x: q.x, y: q.y + (icon - line) / 2, w: icon, h: line }, ink);
                    }
                }
                Do::Alone => self.canvas.icon_in(if zoomed { icons::UNFOCUS } else { icons::FOCUS }, br, icon, ink),
                Do::Minimize => self.canvas.icon_in(icons::MINUS, br, icon, ink),
                Do::PopOut => self.canvas.icon_in(icons::OPEN, br, icon, ink),
            }
            hits.push((br, d));
            bx += b + self.px(2.0);
        }
        if let Some(pop) = self.split_pop.as_mut() {
            pop.rect = r;
            pop.hits = hits;
        }
        self.damage.push(area);
        self.appear_float("splitpop", area, 0, -6);
    }

    /// A press while it is up: its button done (true); elsewhere it goes,
    /// and the press goes on (false).
    pub(super) fn split_pop_click(&mut self, event_loop: &ActiveEventLoop) -> bool {
        let (x, y) = self.pointer;
        let Some(pop) = self.split_pop.as_ref() else { return false };
        if !pop.rect.contains(x, y) {
            self.close_split_pop();
            return false;
        }
        let id = pop.pane;
        let Some(d) = pop.hits.iter().find(|(r, _)| r.contains(x, y)).map(|(_, d)| *d) else { return true };
        self.close_split_pop();
        self.set_focus(id);
        match d {
            Do::Right => self.split(Dir::Across),
            Do::Down => self.split(Dir::Down),
            Do::Alone => {
                let ws = self.ws_mut();
                ws.zoom = if ws.zoom.is_some() { None } else { Some(id) };
                self.changed();
            }
            Do::Minimize => self.minimize(id),
            Do::PopOut => self.run(crate::palette::Action::PopOut, event_loop),
        }
        true
    }

    /// What the row's button under the pointer does, for its tooltip.
    pub(super) fn split_pop_tip(&self) -> Option<(Rect, String)> {
        let pop = self.split_pop.as_ref()?;
        let (x, y) = self.pointer;
        let (r, d) = pop.hits.iter().find(|(r, _)| r.contains(x, y))?;
        let zoomed = self.ws().zoom.is_some();
        let words = match d {
            Do::Right => "Split right  ·  Alt V",
            Do::Down => "Split down  ·  Alt S",
            Do::Alone if zoomed => "Show all panes  ·  Alt Shift F",
            Do::Alone => "This pane alone  ·  Alt Shift F",
            Do::Minimize => "Minimize to a row",
            Do::PopOut => "Pop out  ·  Alt Shift O",
        };
        Some((*r, words.to_string()))
    }
}
