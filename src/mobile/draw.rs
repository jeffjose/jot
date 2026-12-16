//! The mobile client drawn: the terminal under its app bar, the key row,
//! and over them the drawer of terminals (left), this terminal's panel
//! (right), a bottom sheet, the settings page, and a word said a moment.

use super::*;
use crate::canvas::{icons, mix};
use crate::vt::{self, Cell, RowEvent, ScrollCache};

const GREEN: u32 = 0x3DDC84;
const AMBER: u32 = 0xF0B43C;
const RED: u32 = 0xE5484D;

impl Mobile {
    pub(super) fn draw(&mut self) {
        self.hits.clear();
        self.flow();
        let (w, h) = (self.canvas.width, self.canvas.height);
        let bg = self.theme.bg;
        self.canvas.fill(Rect { x: 0, y: 0, w, h }, bg);
        self.draw_terminal();
        self.draw_app_bar();
        if self.prefs.key_row {
            self.draw_keys();
        }
        self.draw_drawer();
        self.draw_right();
        self.draw_sheet();
        self.draw_settings();
        self.draw_finder();
        self.draw_told();
    }


    /// The ground of a panel over the terminal: a step lighter.
    fn ground(&self) -> u32 {
        mix(self.theme.bg, self.theme.chrome().text, 14)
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

    /// The dark behind a panel, as far as it is out.
    fn scrim(&mut self, p: f32) {
        let whole = Rect { x: 0, y: 0, w: self.canvas.width, h: self.canvas.height };
        self.canvas.round_fill(whole, 0, 0x000000, (p * 140.0) as u32);
        self.hits.push((whole, Hit::Scrim));
    }

    fn draw_app_bar(&mut self) {
        let c = self.theme.chrome();
        let w = self.canvas.width;
        let top = self.top_inset();
        let h = dp(self.scale, 56.0);
        let bar = Rect { x: 0, y: top, w, h };
        self.canvas.fill(Rect { x: 0, y: 0, w, h: top + h }, self.theme.bg);
        let b = dp(self.scale, 48.0);
        let menu = Rect { x: dp(self.scale, 4.0), y: top + (h - b) / 2, w: b, h: b };
        self.canvas.icon_in(icons::MENU, menu, dp(self.scale, 24.0), c.text);
        self.hits.push((menu, Hit::Menu));
        let more = Rect { x: w - dp(self.scale, 4.0) - b, y: top + (h - b) / 2, w: b, h: b };
        self.canvas.icon_in(icons::MORE, more, dp(self.scale, 22.0), c.text);
        self.hits.push((more, Hit::More));
        let info = Rect { x: more.x - b, ..more };
        if self.current.is_some() {
            self.canvas.icon_in(icons::INFO, info, dp(self.scale, 22.0), c.text);
            self.hits.push((info, Hit::Info));
        }
        let x0 = menu.x + menu.w + dp(self.scale, 4.0);
        let room = info.x - x0 - dp(self.scale, 8.0);
        let (title, sub) = match (&self.link, self.current) {
            (Link::Reaching, _) => ("jot".to_string(), format!("Connecting to {}…", self.machine())),
            (Link::Down(why), _) => ("jot".to_string(), why.clone()),
            (Link::Up, Some(id)) => (self.name_of(id), format!("{} · {}", self.folder_of(id), self.machine())),
            (Link::Up, None) => ("jot".to_string(), self.machine()),
        };
        let th = self.ty.title.height;
        let sh = self.ty.sub.height;
        let y0 = top + (h - th - sh) / 2;
        let chev = dp(self.scale, 20.0);
        let used = self.canvas.text_fit(&mut self.ty.title, &title, x0, y0, room - chev, c.text, bar);
        let tone = if matches!(self.link, Link::Down(_)) { RED } else { c.dim };
        self.canvas.text_fit(&mut self.ty.sub, &sub, x0, y0 + th, room, tone, bar);
        // The title is the switcher's button: a ⌄ says so.
        if self.client.is_some() {
            let cb = Rect { x: used + dp(self.scale, 2.0), y: y0, w: chev, h: th };
            self.canvas.icon_in(icons::CHEVRON_DOWN, cb, dp(self.scale, 16.0), c.dim);
            let whole = Rect { x: x0 - dp(self.scale, 4.0), y: top, w: room + dp(self.scale, 8.0), h };
            self.hits.push((whole, Hit::Title));
        }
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
        let (cols, rows) = self.terms.get(&id).map_or((80, 24), |t| (t.cols, t.rows));
        let wide = self.view_font(cols, a.w);
        let Mobile { terms, canvas, tfont, view, .. } = self;
        let font: &mut Fonts = match view.as_mut() {
            Some((_, f)) if wide => f,
            _ => tfont,
        };
        let Some(t) = terms.get_mut(&id) else { return };
        let dirty = t.vt.update();
        let (cw, ch) = (font.cell_w.max(1), font.cell_h.max(1));
        // Taller than the room: its last rows, where the cursor is.
        let first = ((rows as i32 * ch - a.h).max(0) + ch - 1) / ch;
        let first = first as u16;
        let cursor = t.vt.cursor();
        let at_bottom = t.vt.at_bottom();
        let mut cache = ScrollCache::default();
        let mut row: Vec<Cell> = Vec::new();
        t.vt.rows_smart(true, false, dirty, &[], &mut cache, &mut row, |ev, _| {
            let RowEvent::Row { y, cells, .. } = ev else { return };
            if y < first {
                return;
            }
            let top = a.y + (y - first) as i32 * ch;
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
                    let g = font.glyph(cell.ch, style);
                    canvas.glyph(g, left, top, fg, a);
                }
            }
        });
        self.grid = (cw, ch, first);
        // Scrolled back: a way to the end.
        if !at_bottom {
            let label = "Jump to the end";
            let tw = self.ty.sub.width(label);
            let (pw, ph) = (tw + dp(self.scale, 40.0), dp(self.scale, 36.0));
            let pill = Rect { x: a.x + (a.w - pw) / 2, y: a.y + a.h - ph - dp(self.scale, 10.0), w: pw, h: ph };
            self.canvas.round_fill(pill, ph / 2, mix(self.theme.bg, c.text, 40), 255);
            let ib = Rect { x: pill.x + dp(self.scale, 10.0), y: pill.y, w: dp(self.scale, 18.0), h: ph };
            self.canvas.icon_in(icons::ARROW_DOWN, ib, dp(self.scale, 15.0), c.text);
            let ty = pill.y + (ph - self.ty.sub.height) / 2;
            self.canvas.text(&mut self.ty.sub, label, (ib.x + ib.w + dp(self.scale, 4.0)) as f32, ty, c.text, pill);
            self.hits.push((pill, Hit::Act(input::Act::ToEnd)));
        }
    }

    fn draw_keys(&mut self) {
        let c = self.theme.chrome();
        let (w, h) = (self.canvas.width, self.canvas.height);
        let kh = dp(self.scale, 52.0);
        let y = h - self.bottom_inset() - kh;
        self.canvas.fill(Rect { x: 0, y, w, h: kh + self.bottom_inset() }, self.theme.bg);
        let pad = dp(self.scale, 6.0);
        let keys = input::KEYS;
        let each = (w - pad) / keys.len() as i32;
        for (i, k) in keys.iter().enumerate() {
            let r = Rect { x: pad + i as i32 * each, y: y + pad, w: each - pad, h: kh - 2 * pad };
            let lit = (*k == input::Key::Ctrl && self.ctrl) || (*k == input::Key::Keyboard && self.keyboard);
            self.canvas.round_fill(r, dp(self.scale, 10.0), if lit { c.text } else { mix(self.theme.bg, c.text, 34) }, 255);
            let ink = if lit { self.theme.bg } else { c.text };
            match k.icon() {
                Some(icon) => self.canvas.icon_in(icon, r, dp(self.scale, 18.0), ink),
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

    /// The side panels' width: most of the screen, as Android's are.
    pub(super) fn drawer_w(&self) -> i32 {
        (self.canvas.width as f32 * 0.86).min(dp(self.scale, 380.0) as f32) as i32
    }

    /// A row of a panel: an icon in its tile, a line and a dim one under it,
    /// lit when it is the one in use; `dot` at its end.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn panel_row(&mut self, r: Rect, clip: Rect, icon: char, line: &str, under: &str, lit: bool, dot: Option<u32>) {
        let c = self.theme.chrome();
        let ground = self.ground();
        if lit {
            self.canvas.round_fill(r, dp(self.scale, 14.0), mix(ground, c.text, 34), 255);
        }
        let s = dp(self.scale, 36.0);
        let ib = Rect { x: r.x + dp(self.scale, 8.0), y: r.y + (r.h - s) / 2, w: s, h: s };
        self.canvas.round_fill(ib, dp(self.scale, 10.0), mix(ground, c.text, if lit { 50 } else { 26 }), 255);
        self.canvas.icon_in(icon, ib, dp(self.scale, 18.0), c.text);
        let tx = ib.x + ib.w + dp(self.scale, 14.0);
        let room = r.x + r.w - tx - dp(self.scale, 28.0);
        let (bh, sh) = (self.ty.body.height, if under.is_empty() { 0 } else { self.ty.sub.height });
        let ty = r.y + (r.h - bh - sh) / 2;
        let clip = Rect { x: r.x, y: r.y.max(clip.y), w: r.w, h: (r.y + r.h).min(clip.y + clip.h) - r.y.max(clip.y) };
        self.canvas.text_fit(&mut self.ty.body, line, tx, ty, room, c.text, clip);
        if !under.is_empty() {
            self.canvas.text_fit(&mut self.ty.sub, under, tx, ty + bh, room, c.dim, clip);
        }
        if let Some(color) = dot {
            let br = dp(self.scale, 8.0);
            self.canvas.round_fill(Rect { x: r.x + r.w - dp(self.scale, 18.0), y: r.y + (r.h - br) / 2, w: br, h: br }, br / 2, color, 255);
        }
    }

    fn draw_drawer(&mut self) {
        let p = self.drawer.shown();
        if p <= 0.001 {
            return;
        }
        let c = self.theme.chrome();
        let h = self.canvas.height;
        let dw = self.drawer_w();
        self.scrim(p);
        let x = -dw + (p * dw as f32).round() as i32;
        let panel = Rect { x, y: 0, w: dw, h };
        let ground = self.ground();
        self.canvas.round_fill(panel, 0, ground, 255);
        self.hits.push((panel, Hit::Panel));
        // Its head: jot, and the machine with how it is.
        let top = self.top_inset() + dp(self.scale, 20.0);
        let px = x + dp(self.scale, 20.0);
        self.canvas.text(&mut self.ty.title, "jot", px as f32, top, c.text, panel);
        let my = top + self.ty.title.height + dp(self.scale, 2.0);
        let (dot, said) = match &self.link {
            Link::Up => (GREEN, "Connected".to_string()),
            Link::Reaching => (AMBER, "Connecting".to_string()),
            Link::Down(_) => (RED, "Not connected".to_string()),
        };
        let dr = dp(self.scale, 8.0);
        self.canvas.round_fill(Rect { x: px, y: my + (self.ty.sub.height - dr) / 2, w: dr, h: dr }, dr / 2, dot, 255);
        let line = format!("{} · {said}", self.machine());
        let (lx, lroom) = (px + dr + dp(self.scale, 8.0), dw - dp(self.scale, 56.0));
        self.canvas.text_fit(&mut self.ty.sub, &line, lx, my, lroom, c.dim, panel);
        let list_top = my + self.ty.sub.height + dp(self.scale, 18.0);
        let foot_h = dp(self.scale, 128.0) + self.bottom_inset();
        self.canvas.fill(Rect { x, y: list_top - 1, w: dw, h: 1 }, mix(ground, c.text, 30));
        // The terminals, by workspace; those in none after.
        let list = Rect { x, y: list_top, w: dw, h: h - list_top - foot_h };
        let mut groups: Vec<(String, u32, Vec<u64>)> = self.workspaces.iter().map(|ws| (ws.name.clone(), ws.tint, ws.panes.iter().copied().filter(|p| self.terms.contains_key(p)).collect())).collect();
        let listed: Vec<u64> = groups.iter().flat_map(|g| g.2.iter().copied()).collect();
        let mut loose: Vec<u64> = self.terms.keys().copied().filter(|p| !listed.contains(p)).collect();
        loose.sort();
        if !loose.is_empty() {
            groups.push(("Other terminals".into(), 0x8A8F98, loose));
        }
        groups.retain(|g| !g.2.is_empty());
        // Agents waiting for you, first of all.
        let waiting: Vec<u64> = self.terms.iter().filter(|(_, t)| t.waits.is_some()).map(|(id, _)| *id).collect();
        if !waiting.is_empty() {
            groups.insert(0, ("Waiting for you".into(), AMBER, waiting));
        }
        let row_h = dp(self.scale, 60.0);
        let head_h = dp(self.scale, 40.0);
        let total: i32 = groups.iter().map(|g| head_h + g.2.len() as i32 * row_h).sum::<i32>() + dp(self.scale, 16.0);
        let most = (total - list.h).max(0) as f32;
        self.list_y = self.list_y.clamp(0.0, most);
        let mut y = list.y + dp(self.scale, 4.0) - self.list_y as i32;
        for (name, tint, panes) in groups {
            if y + head_h > list.y && y < list.y + list.h {
                let ty = y + head_h - self.ty.label.height - dp(self.scale, 8.0);
                let tr = dp(self.scale, 8.0);
                if ty >= list.y {
                    self.canvas.round_fill(Rect { x: px, y: ty + (self.ty.label.height - tr) / 2, w: tr, h: tr }, tr / 2, tint, 255);
                }
                let (nx, nroom) = (px + tr + dp(self.scale, 10.0), dw - dp(self.scale, 60.0));
                self.canvas.text_fit(&mut self.ty.label, &name.to_uppercase(), nx, ty, nroom, c.dim, list);
            }
            y += head_h;
            for id in panes {
                if y + row_h > list.y && y < list.y + list.h {
                    let r = Rect { x: x + dp(self.scale, 10.0), y, w: dw - dp(self.scale, 20.0), h: row_h - dp(self.scale, 4.0) };
                    let name = self.name_of(id);
                    let (busy, waits) = self.terms.get(&id).map_or((false, None), |t| (t.busy, t.waits.clone()));
                    let icon = if name.contains("claude") || name.contains("opus") { icons::PROG_CLAUDE } else { icons::TERMINAL };
                    let under = waits.unwrap_or_else(|| self.folder_of(id));
                    let dot = if self.terms.get(&id).is_some_and(|t| t.waits.is_some()) { Some(AMBER) } else { busy.then_some(GREEN) };
                    let lit = Some(id) == self.current;
                    if r.y >= list.y - row_h {
                        self.panel_row(r, list, icon, &name, &under, lit, dot);
                    }
                    let tap = Rect { y: r.y.max(list.y), h: (r.y + r.h).min(list.y + list.h) - r.y.max(list.y), ..r };
                    if tap.h > 0 {
                        self.hits.push((tap, Hit::Row(id)));
                    }
                }
                y += row_h;
            }
        }
        // Its foot: a new terminal, and the settings.
        let fy = h - foot_h;
        self.canvas.fill(Rect { x, y: fy, w: dw, h: foot_h }, ground);
        self.canvas.fill(Rect { x, y: fy, w: dw, h: 1 }, mix(ground, c.text, 30));
        let bw = dw - dp(self.scale, 32.0);
        let new = Rect { x: x + dp(self.scale, 16.0), y: fy + dp(self.scale, 14.0), w: bw, h: dp(self.scale, 48.0) };
        self.canvas.round_fill(new, dp(self.scale, 24.0), c.text, 255);
        let label = "New terminal";
        let tw = self.ty.body.width(label) + dp(self.scale, 26.0);
        let ix = new.x + (new.w - tw) / 2;
        self.canvas.icon_in(icons::PLUS, Rect { x: ix, y: new.y, w: dp(self.scale, 18.0), h: new.h }, dp(self.scale, 18.0), self.ground());
        let ty = new.y + (new.h - self.ty.body.height) / 2;
        let ink = self.ground();
        self.canvas.text(&mut self.ty.body, label, (ix + dp(self.scale, 26.0)) as f32, ty, ink, new);
        self.hits.push((new, Hit::Act(input::Act::NewTerminal)));
        let set = Rect { x: x + dp(self.scale, 10.0), y: new.y + new.h + dp(self.scale, 6.0), w: dw - dp(self.scale, 20.0), h: dp(self.scale, 52.0) };
        let si = Rect { x: set.x + dp(self.scale, 10.0), y: set.y, w: dp(self.scale, 32.0), h: set.h };
        self.canvas.icon_in(icons::SETTINGS, si, dp(self.scale, 20.0), c.text);
        let sty = set.y + (set.h - self.ty.body.height) / 2;
        self.canvas.text(&mut self.ty.body, "Settings", (si.x + si.w + dp(self.scale, 12.0)) as f32, sty, c.text, set);
        self.hits.push((set, Hit::Act(input::Act::Settings)));
    }

    /// This terminal, at the right: what it is, what to do with it, and
    /// the commands run in it, to go back to.
    fn draw_right(&mut self) {
        let p = self.right.shown();
        if p <= 0.001 {
            return;
        }
        let Some(id) = self.current else { return };
        let c = self.theme.chrome();
        let (w, h) = (self.canvas.width, self.canvas.height);
        let pw = self.drawer_w();
        self.scrim(p);
        let x = w - (p * pw as f32).round() as i32;
        let panel = Rect { x, y: 0, w: pw, h };
        let ground = self.ground();
        self.canvas.round_fill(panel, 0, ground, 255);
        self.hits.push((panel, Hit::Panel));
        let px = x + dp(self.scale, 20.0);
        let mut y = self.top_inset() + dp(self.scale, 20.0);
        let name = self.name_of(id);
        self.canvas.text_fit(&mut self.ty.title, &name, px, y, pw - dp(self.scale, 40.0), c.text, panel);
        y += self.ty.title.height + dp(self.scale, 2.0);
        let (cols, rows) = self.terms.get(&id).map_or((0, 0), |t| (t.cols, t.rows));
        let facts = [self.folder_of(id), format!("{} · {cols} × {rows}", self.machine())];
        for f in facts {
            self.canvas.text_fit(&mut self.ty.sub, &f, px, y, pw - dp(self.scale, 40.0), c.dim, panel);
            y += self.ty.sub.height + dp(self.scale, 2.0);
        }
        // Its actions, as buttons side by side.
        y += dp(self.scale, 14.0);
        let acts = [input::Act::CopyScreen, input::Act::Paste, input::Act::CtrlC];
        let gap = dp(self.scale, 8.0);
        let bw = (pw - dp(self.scale, 40.0) - gap * (acts.len() as i32 - 1)) / acts.len() as i32;
        let bh = dp(self.scale, 64.0);
        for (i, a) in acts.iter().enumerate() {
            let r = Rect { x: px + i as i32 * (bw + gap), y, w: bw, h: bh };
            self.canvas.round_fill(r, dp(self.scale, 14.0), mix(ground, c.text, 26), 255);
            let ib = Rect { x: r.x, y: r.y + dp(self.scale, 8.0), w: r.w, h: dp(self.scale, 24.0) };
            self.canvas.icon_in(a.icon(), ib, dp(self.scale, 18.0), c.text);
            let word = a.short();
            let tw = self.ty.label.width(word);
            self.canvas.text(&mut self.ty.label, word, (r.x + (r.w - tw) / 2) as f32, r.y + dp(self.scale, 36.0), c.text, r);
            self.hits.push((r, Hit::Act(*a)));
        }
        y += bh + dp(self.scale, 22.0);
        self.canvas.text(&mut self.ty.label, "COMMANDS", px as f32, y, c.dim, panel);
        y += self.ty.label.height + dp(self.scale, 8.0);
        let list = Rect { x, y, w: pw, h: h - y - self.bottom_inset() };
        let commands: Vec<(String, Option<Option<i32>>)> = self.terms.get(&id).map(|t| t.commands.iter().rev().take(60).map(|c| (c.line.clone(), c.ended)).collect()).unwrap_or_default();
        if commands.is_empty() {
            let says = "None marked by its shell yet";
            self.canvas.text_fit(&mut self.ty.sub, says, px, y + dp(self.scale, 8.0), pw - dp(self.scale, 40.0), c.dim, list);
        }
        let n = self.terms.get(&id).map_or(0, |t| t.commands.len());
        let row_h = dp(self.scale, 52.0);
        for (i, (line, ended)) in commands.iter().enumerate() {
            let r = Rect { x: x + dp(self.scale, 10.0), y: y + i as i32 * row_h, w: pw - dp(self.scale, 20.0), h: row_h - dp(self.scale, 4.0) };
            if r.y + r.h > list.y + list.h {
                break;
            }
            let (icon, tone) = match ended {
                Some(Some(0)) | Some(None) => (icons::CHECK, c.dim),
                Some(Some(_)) => (icons::DANGER, RED),
                None => (icons::PLAY, GREEN),
            };
            let ib = Rect { x: r.x + dp(self.scale, 6.0), y: r.y, w: dp(self.scale, 28.0), h: r.h };
            self.canvas.icon_in(icon, ib, dp(self.scale, 16.0), tone);
            let ty = r.y + (r.h - self.tfont.mono.height) / 2;
            let tx = ib.x + ib.w + dp(self.scale, 8.0);
            self.canvas.text_fit(&mut self.tfont.mono, line, tx, ty, r.x + r.w - tx - dp(self.scale, 8.0), c.text, r);
            self.hits.push((r, Hit::Command(n - 1 - i)));
        }
    }

    fn draw_sheet(&mut self) {
        let p = self.sheet.shown();
        if p <= 0.001 {
            return;
        }
        let c = self.theme.chrome();
        let (w, h) = (self.canvas.width, self.canvas.height);
        self.scrim(p);
        let row_h = dp(self.scale, 56.0);
        let (title, quote, acts) = match &self.sheet_of {
            SheetOf::Actions => (self.current.map(|id| self.name_of(id)).unwrap_or_else(|| "jot".into()), None, input::ACTIONS.to_vec()),
            SheetOf::Pick(p) => {
                let kind = match p.kind {
                    PickKind::Link => "Link",
                    PickKind::Path => "Path",
                    PickKind::Word => "Word",
                    PickKind::Line => "Line",
                };
                let mut acts = vec![input::Act::Copy, input::Act::Insert];
                if p.kind == PickKind::Link {
                    acts.insert(0, input::Act::Open);
                }
                (kind.to_string(), Some(p.text.clone()), acts)
            }
        };
        let quote_h = if quote.is_some() { dp(self.scale, 64.0) } else { 0 };
        let sh = dp(self.scale, 28.0) + self.ty.title.height + dp(self.scale, 12.0) + quote_h + acts.len() as i32 * row_h + dp(self.scale, 16.0) + self.bottom_inset();
        let y = h - (p * sh as f32).round() as i32;
        let ground = self.ground();
        let panel = Rect { x: 0, y, w, h: sh + dp(self.scale, 24.0) };
        self.canvas.round_fill(panel, dp(self.scale, 24.0), ground, 255);
        self.hits.push((panel, Hit::Panel));
        let grab = Rect { x: (w - dp(self.scale, 36.0)) / 2, y: y + dp(self.scale, 10.0), w: dp(self.scale, 36.0), h: dp(self.scale, 4.0) };
        self.canvas.round_fill(grab, dp(self.scale, 2.0), mix(ground, c.text, 70), 255);
        let tx = dp(self.scale, 24.0);
        let ty0 = y + dp(self.scale, 28.0);
        self.canvas.text_fit(&mut self.ty.title, &title, tx, ty0, w - 2 * tx, c.text, panel);
        let mut ry = y + dp(self.scale, 28.0) + self.ty.title.height + dp(self.scale, 12.0);
        if let Some(q) = quote {
            let box_ = Rect { x: dp(self.scale, 16.0), y: ry, w: w - dp(self.scale, 32.0), h: quote_h - dp(self.scale, 12.0) };
            self.canvas.round_fill(box_, dp(self.scale, 12.0), mix(ground, c.text, 22), 255);
            let qy = box_.y + (box_.h - self.tfont.mono.height) / 2;
            self.canvas.text_fit(&mut self.tfont.mono, &q, box_.x + dp(self.scale, 14.0), qy, box_.w - dp(self.scale, 28.0), c.text, box_);
            ry += quote_h;
        }
        for a in acts {
            let r = Rect { x: dp(self.scale, 8.0), y: ry, w: w - dp(self.scale, 16.0), h: row_h };
            let ib = Rect { x: r.x + dp(self.scale, 12.0), y: r.y + (r.h - dp(self.scale, 24.0)) / 2, w: dp(self.scale, 24.0), h: dp(self.scale, 24.0) };
            self.canvas.icon_in(a.icon(), ib, dp(self.scale, 20.0), c.text);
            let ty = r.y + (r.h - self.ty.body.height) / 2;
            let wx = (ib.x + ib.w + dp(self.scale, 18.0)) as f32;
            self.canvas.text(&mut self.ty.body, a.word(), wx, ty, c.text, r);
            self.hits.push((r, Hit::Act(a)));
            ry += row_h;
        }
    }

    /// A word said for a moment ("Copied"), over the bottom.
    fn draw_told(&mut self) {
        let Some((word, at)) = self.told.clone() else { return };
        let age = at.elapsed().as_secs_f32();
        if age > 1.6 {
            self.told = None;
            return;
        }
        let fade = if age > 1.3 { ((1.6 - age) / 0.3).clamp(0.0, 1.0) } else { 1.0 };
        let c = self.theme.chrome();
        let tw = self.ty.body.width(&word);
        let (pw, ph) = (tw + dp(self.scale, 40.0), dp(self.scale, 44.0));
        let y = self.canvas.height - self.bottom_inset() - dp(self.scale, 120.0);
        let pill = Rect { x: (self.canvas.width - pw) / 2, y, w: pw, h: ph };
        self.canvas.round_fill(pill, ph / 2, c.text, (fade * 255.0) as u32);
        let ty = pill.y + (ph - self.ty.body.height) / 2;
        let ink = mix(c.text, self.theme.bg, (fade * 255.0) as u32);
        self.canvas.text(&mut self.ty.body, &word, (pill.x + dp(self.scale, 20.0)) as f32, ty, ink, pill);
    }
}
