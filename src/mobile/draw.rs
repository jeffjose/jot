//! The mobile client drawn: the terminal under its app bar, the key row,
//! and over them the drawer of terminals and the bottom sheet.

use super::*;
use crate::canvas::{icons, mix};
use crate::vt::{self, Cell, RowEvent, ScrollCache};

impl Mobile {
    pub(super) fn draw(&mut self) {
        self.hits.clear();
        self.flow();
        let (w, h) = (self.canvas.width, self.canvas.height);
        let bg = self.theme.bg;
        self.canvas.fill(Rect { x: 0, y: 0, w, h }, bg);
        self.draw_terminal();
        self.draw_app_bar();
        self.draw_keys();
        self.draw_drawer();
        self.draw_sheet();
    }

    fn d(&self, v: f32) -> i32 {
        dp(self.scale, v)
    }

    /// A flick's scroll going on, slowing.
    fn flow(&mut self) {
        let Some(id) = self.current else { return };
        let Some(t) = self.terms.get_mut(&id) else { return };
        if t.fling.abs() <= 0.05 {
            t.fling = 0.0;
            return;
        }
        let n = t.fling.trunc() as isize;
        if n != 0 {
            t.vt.scroll(n);
            t.fling -= n as f32;
        }
        t.fling *= 0.90;
    }

    fn draw_app_bar(&mut self) {
        let c = self.theme.chrome();
        let w = self.canvas.width;
        let top = self.top_inset();
        let h = self.d(56.0);
        let bar = Rect { x: 0, y: top, w, h };
        self.canvas.fill(Rect { x: 0, y: 0, w, h: top + h }, self.theme.bg);
        let b = self.d(48.0);
        let menu = Rect { x: self.d(4.0), y: top + (h - b) / 2, w: b, h: b };
        self.canvas.icon_in(icons::MENU, menu, self.d(24.0), c.text);
        self.hits.push((menu, Hit::Menu));
        let more = Rect { x: w - self.d(4.0) - b, y: top + (h - b) / 2, w: b, h: b };
        self.canvas.icon_in(icons::MORE, more, self.d(22.0), c.text);
        self.hits.push((more, Hit::More));
        let x0 = menu.x + menu.w + self.d(4.0);
        let room = more.x - x0 - self.d(8.0);
        let (title, sub) = match (&self.link, self.current) {
            (Link::Reaching, _) => ("jot".to_string(), format!("Connecting to {}…", self.machine())),
            (Link::Down(why), _) => ("jot".to_string(), why.clone()),
            (Link::Up, Some(id)) => (self.name_of(id), format!("{} · {}", self.folder_of(id), self.machine())),
            (Link::Up, None) => ("jot".to_string(), self.machine()),
        };
        let th = self.ty.title.height;
        let sh = self.ty.sub.height;
        let y0 = top + (h - th - sh) / 2;
        self.canvas.text_fit(&mut self.ty.title, &title, x0, y0, room, c.text, bar);
        let tone = if matches!(self.link, Link::Down(_)) { 0xE5484D } else { c.dim };
        self.canvas.text_fit(&mut self.ty.sub, &sub, x0, y0 + th, room, tone, bar);
    }

    fn draw_terminal(&mut self) {
        let a = self.term_area();
        let c = self.theme.chrome();
        let Some(id) = self.current.filter(|id| self.terms.contains_key(id)) else {
            let says = match &self.link {
                Link::Reaching => "Connecting…",
                Link::Down(_) => "Not connected",
                Link::Up if self.terms.is_empty() => "No terminals yet",
                Link::Up => "Open the menu to pick a terminal",
            };
            let tw = self.ty.body.width(says);
            self.canvas.text(&mut self.ty.body, says, (a.x + (a.w - tw) / 2) as f32, a.y + a.h / 3, c.dim, a);
            return;
        };
        let theme = self.theme;
        let Mobile { terms, canvas, tfont, .. } = self;
        let Some(t) = terms.get_mut(&id) else { return };
        let dirty = t.vt.update();
        let (cw, ch) = (tfont.cell_w, tfont.cell_h);
        let cursor = t.vt.cursor();
        let at_bottom = t.vt.at_bottom();
        let mut cache = ScrollCache::default();
        let mut row: Vec<Cell> = Vec::new();
        t.vt.rows_smart(true, false, dirty, &[], &mut cache, &mut row, |ev, _| {
            let RowEvent::Row { y, cells, .. } = ev else { return };
            let top = a.y + y as i32 * ch;
            if top + ch > a.y + a.h + ch {
                return;
            }
            for (x, cell) in cells.iter().enumerate() {
                let left = a.x + x as i32 * cw;
                if left + cw > a.x + a.w + cw {
                    break;
                }
                let (mut fg, mut bg) = (cell.fg.unwrap_or(theme.fg), cell.bg.unwrap_or(theme.bg));
                if cell.flags & vt::INVERSE != 0 {
                    std::mem::swap(&mut fg, &mut bg);
                }
                let r = Rect { x: left, y: top, w: cw, h: ch };
                if bg != theme.bg {
                    canvas.fill(r, bg);
                }
                let on_cursor = at_bottom && cursor.visible && cursor.x as usize == x && cursor.y == y;
                if on_cursor {
                    canvas.fill(r, cursor.color.unwrap_or(theme.cursor));
                    fg = bg;
                }
                if cell.ch != '\0' && cell.ch != ' ' && cell.flags & vt::INVISIBLE == 0 {
                    let style = (cell.flags & vt::BOLD != 0) as u8 | (((cell.flags & vt::ITALIC != 0) as u8) << 1);
                    let g = tfont.glyph(cell.ch, style);
                    canvas.glyph(g, left, top, fg, a);
                }
            }
        });
        let _ = c;
    }

    fn draw_keys(&mut self) {
        let c = self.theme.chrome();
        let (w, h) = (self.canvas.width, self.canvas.height);
        let kh = self.d(52.0);
        let y = h - self.bottom_inset() - kh;
        self.canvas.fill(Rect { x: 0, y, w, h: kh + self.bottom_inset() }, self.theme.bg);
        let pad = self.d(6.0);
        let keys = input::KEYS;
        let each = (w - pad) / keys.len() as i32;
        for (i, k) in keys.iter().enumerate() {
            let r = Rect { x: pad + i as i32 * each, y: y + pad, w: each - pad, h: kh - 2 * pad };
            let lit = (*k == input::Key::Ctrl && self.ctrl) || (*k == input::Key::Keyboard && self.keyboard);
            self.canvas.round_fill(r, self.d(10.0), if lit { c.text } else { mix(self.theme.bg, c.text, 34) }, 255);
            let ink = if lit { self.theme.bg } else { c.text };
            match k.icon() {
                Some(icon) => self.canvas.icon_in(icon, r, self.d(18.0), ink),
                None => {
                    let word = k.word();
                    let tw = self.ty.sub.width(word);
                    let ty = r.y + (r.h - self.ty.sub.height) / 2;
                    self.canvas.text(&mut self.ty.sub, word, (r.x + (r.w - tw) / 2) as f32, ty, ink, r);
                }
            }
            self.hits.push((r, Hit::Key(*k)));
        }
    }

    /// The drawer's width: most of the screen, as Android's are.
    pub(super) fn drawer_w(&self) -> i32 {
        (self.canvas.width as f32 * 0.86).min(self.d(380.0) as f32) as i32
    }

    fn draw_drawer(&mut self) {
        let p = self.drawer.shown();
        if p <= 0.001 {
            return;
        }
        let c = self.theme.chrome();
        let (w, h) = (self.canvas.width, self.canvas.height);
        let dw = self.drawer_w();
        let eased = p;
        // The scrim over the terminal, darker as it comes.
        let whole = Rect { x: 0, y: 0, w, h };
        self.canvas.round_fill(whole, 0, 0x000000, (eased * 140.0) as u32);
        self.hits.push((whole, Hit::Scrim));
        let x = -dw + (eased * dw as f32).round() as i32;
        let panel = Rect { x, y: 0, w: dw, h };
        let ground = mix(self.theme.bg, c.text, 14);
        self.canvas.round_fill(panel, 0, ground, 255);
        self.hits.push((panel, Hit::Scrim));
        // Its head: jot, and the machine with how it is.
        let top = self.top_inset() + self.d(20.0);
        let px = x + self.d(20.0);
        self.canvas.text(&mut self.ty.title, "jot", px as f32, top, c.text, panel);
        let my = top + self.ty.title.height + self.d(2.0);
        let (dot, said) = match &self.link {
            Link::Up => (0x3DDC84, "Connected".to_string()),
            Link::Reaching => (0xF0B43C, "Connecting".to_string()),
            Link::Down(_) => (0xE5484D, "Not connected".to_string()),
        };
        let dr = self.d(8.0);
        self.canvas.round_fill(Rect { x: px, y: my + (self.ty.sub.height - dr) / 2, w: dr, h: dr }, dr / 2, dot, 255);
        let line = format!("{} · {said}", self.machine());
        let (lx, lroom) = (px + dr + self.d(8.0), dw - self.d(56.0));
        self.canvas.text_fit(&mut self.ty.sub, &line, lx, my, lroom, c.dim, panel);
        let list_top = my + self.ty.sub.height + self.d(18.0);
        self.canvas.fill(Rect { x, y: list_top - 1, w: dw, h: 1 }, mix(ground, c.text, 30));
        // The terminals, by workspace; those in none after.
        let list = Rect { x, y: list_top, w: dw, h: h - list_top };
        let mut groups: Vec<(String, u32, Vec<u64>)> = self.workspaces.iter().map(|ws| (ws.name.clone(), ws.tint, ws.panes.iter().copied().filter(|p| self.terms.contains_key(p)).collect())).collect();
        let listed: Vec<u64> = groups.iter().flat_map(|g| g.2.iter().copied()).collect();
        let mut loose: Vec<u64> = self.terms.keys().copied().filter(|p| !listed.contains(p)).collect();
        loose.sort();
        if !loose.is_empty() {
            groups.push(("Other terminals".into(), 0x8A8F98, loose));
        }
        groups.retain(|g| !g.2.is_empty());
        let row_h = self.d(60.0);
        let head_h = self.d(40.0);
        let total: i32 = groups.iter().map(|g| head_h + g.2.len() as i32 * row_h).sum::<i32>() + self.d(24.0);
        let most = (total - list.h).max(0) as f32;
        self.list_y = self.list_y.clamp(0.0, most);
        let mut y = list.y + self.d(4.0) - self.list_y as i32;
        for (name, tint, panes) in groups {
            if y + head_h > list.y && y < list.y + list.h {
                let ty = y + head_h - self.ty.label.height - self.d(8.0);
                let tr = self.d(8.0);
                self.canvas.round_fill(Rect { x: px, y: ty + (self.ty.label.height - tr) / 2, w: tr, h: tr }, tr / 2, tint, 255);
                let (nx, nroom) = (px + tr + self.d(10.0), dw - self.d(60.0));
                self.canvas.text_fit(&mut self.ty.label, &name.to_uppercase(), nx, ty, nroom, c.dim, list);
            }
            y += head_h;
            for id in panes {
                if y + row_h > list.y && y < list.y + list.h {
                    let r = Rect { x: x + self.d(10.0), y, w: dw - self.d(20.0), h: row_h - self.d(4.0) };
                    let here = Some(id) == self.current;
                    if here {
                        self.canvas.round_fill(r, self.d(14.0), mix(ground, c.text, 34), 255);
                    }
                    let busy = self.terms.get(&id).is_some_and(|t| t.busy);
                    let name = self.name_of(id);
                    let icon = if name.contains("claude") || name.contains("opus") { icons::PROG_CLAUDE } else { icons::TERMINAL };
                    let ib = Rect { x: r.x + self.d(8.0), y: r.y + (r.h - self.d(36.0)) / 2, w: self.d(36.0), h: self.d(36.0) };
                    self.canvas.round_fill(ib, self.d(10.0), mix(ground, c.text, if here { 50 } else { 26 }), 255);
                    self.canvas.icon_in(icon, ib, self.d(18.0), c.text);
                    let tx = ib.x + ib.w + self.d(14.0);
                    let room = r.x + r.w - tx - self.d(28.0);
                    let (bh, sh) = (self.ty.body.height, self.ty.sub.height);
                    let ty = r.y + (r.h - bh - sh) / 2;
                    let folder = self.folder_of(id);
                    self.canvas.text_fit(&mut self.ty.body, &name, tx, ty, room, c.text, list);
                    self.canvas.text_fit(&mut self.ty.sub, &folder, tx, ty + bh, room, c.dim, list);
                    if busy {
                        let br = self.d(8.0);
                        self.canvas.round_fill(Rect { x: r.x + r.w - self.d(18.0), y: r.y + (r.h - br) / 2, w: br, h: br }, br / 2, 0x3DDC84, 255);
                    }
                    self.hits.push((r, Hit::Row(id)));
                }
                y += row_h;
            }
        }
    }

    fn draw_sheet(&mut self) {
        let p = self.sheet.shown();
        if p <= 0.001 {
            return;
        }
        let c = self.theme.chrome();
        let (w, h) = (self.canvas.width, self.canvas.height);
        let whole = Rect { x: 0, y: 0, w, h };
        self.canvas.round_fill(whole, 0, 0x000000, (p * 140.0) as u32);
        self.hits.push((whole, Hit::Scrim));
        let row_h = self.d(56.0);
        let acts = input::ACTS;
        let sh = self.d(28.0) + self.ty.title.height + self.d(12.0) + acts.len() as i32 * row_h + self.d(16.0) + self.bottom_inset();
        let y = h - (p * sh as f32).round() as i32;
        let ground = mix(self.theme.bg, c.text, 14);
        let panel = Rect { x: 0, y, w, h: sh + self.d(24.0) };
        self.canvas.round_fill(panel, self.d(24.0), ground, 255);
        self.hits.push((panel, Hit::Scrim));
        let grab = Rect { x: (w - self.d(36.0)) / 2, y: y + self.d(10.0), w: self.d(36.0), h: self.d(4.0) };
        self.canvas.round_fill(grab, self.d(2.0), mix(ground, c.text, 70), 255);
        let title = self.current.map(|id| self.name_of(id)).unwrap_or_else(|| "jot".into());
        let tx = self.d(24.0);
        let ty0 = y + self.d(28.0);
        self.canvas.text_fit(&mut self.ty.title, &title, tx, ty0, w - 2 * tx, c.text, panel);
        let mut ry = y + self.d(28.0) + self.ty.title.height + self.d(12.0);
        for a in acts {
            let r = Rect { x: self.d(8.0), y: ry, w: w - self.d(16.0), h: row_h };
            let ib = Rect { x: r.x + self.d(12.0), y: r.y + (r.h - self.d(24.0)) / 2, w: self.d(24.0), h: self.d(24.0) };
            self.canvas.icon_in(a.icon(), ib, self.d(20.0), c.text);
            let ty = r.y + (r.h - self.ty.body.height) / 2;
            let wx = (ib.x + ib.w + self.d(18.0)) as f32;
            self.canvas.text(&mut self.ty.body, a.word(), wx, ty, c.text, r);
            self.hits.push((r, Hit::Sheet(a)));
            ry += row_h;
        }
    }
}
