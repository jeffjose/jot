//! Settings' pages drawn (settings.rs does what they say). A page is lines
//! under small gray group names; the ones that are only lines are made by
//! `lines`, which the search field goes through too. Workspaces, Machines,
//! Quake and Shortcuts have more to them, and a drawing each.

use super::settings::*;
use super::*;
use crate::canvas::{icons, mix};
use crate::field::TextField;
use crate::font;
use crate::theme::{Chrome, ACCENTS};
use crate::webstate::State;

/// The red of something wrong.
const RED: u32 = 0xE5484D;

/// A control at a line's right.
#[derive(Clone)]
enum Ctl {
    Switch(Key, bool),
    Seg(Key, &'static [&'static str], usize),
    Choice(String, Hit),
    Step(Key, String),
    Button(&'static str, Hit),
    Icon(char, Hit),
    /// One of a few that can each be on: its mark and name, lit when it is.
    Agent(char, String, bool, Hit),
    /// Words, in gray; in the terminal's font.
    Text(String),
    Mono(&'static str),
    Accents(Option<usize>),
    /// A field: what it says, what is typed in it, whether that will do.
    Field(String, Option<TextField>, bool, i32, Hit),
}

/// What comes after a line's name.
#[derive(Clone)]
enum Left {
    Text(String),
    Red(String),
    Link(String, Hit),
    Icon(char, Hit),
    /// A color as a pane shows it; a command in the editor's colors.
    Color(&'static str),
    Code,
    Ligatures,
}

/// A line: a setting, or a few that share one.
#[derive(Clone, Default)]
struct Line {
    page: usize,
    group: &'static str,
    name: &'static str,
    /// Its name where it is found, away from its group; other words for it.
    find: &'static str,
    also: &'static str,
    /// Of the line above.
    under: bool,
    /// Only to be found: its page shows it another way.
    hidden: bool,
    left: Vec<Left>,
    ctls: Vec<Ctl>,
    reset: Option<Hit>,
    /// The settings sharing it, found one by one.
    parts: Vec<(&'static str, Ctl, Option<Hit>)>,
}

/// The page being drawn: where, with what, and what can be clicked on it.
struct Page<'a> {
    cv: &'a mut Canvas,
    f: &'a mut font::Fonts,
    c: Chrome,
    scale: f32,
    hover: Option<Hit>,
    hits: Vec<(Rect, Hit)>,
    copied: Option<Hit>,
    view: Rect,
    x: i32,
    right: i32,
    y: i32,
    /// A line over it: a rule parts them, as the next is drawn.
    ruled: bool,
    uh: i32,
    sh: i32,
    row_h: i32,
    ctl_h: i32,
    /// What is looked for, small letters.
    q: String,
    scheme: super::editor::syntax::Scheme,
}

impl Page<'_> {
    fn px(&self, v: f32) -> i32 {
        (v * self.scale).round() as i32
    }

    /// The rule between this line and the one over it in its group.
    fn rule(&mut self) {
        if std::mem::replace(&mut self.ruled, true) {
            let color = mix(self.c.panel, self.c.edge, 130);
            self.cv.fill(Rect { x: self.x, y: self.y - 1, w: self.right - self.x, h: 1 }, color);
        }
    }

    fn icon(&mut self, icon: char, r: Rect, size: i32, color: u32) {
        self.cv.icon_in(icon, r, size, color);
    }

    /// A group's name.
    fn group(&mut self, name: &str) {
        if name.is_empty() {
            return;
        }
        self.ruled = false;
        self.y += self.px(20.0);
        self.cv.text(&mut self.f.small, name, self.x as f32, self.y, self.c.dim, self.view);
        self.y += self.sh + self.px(5.0);
    }

    /// The ground a control stands on, lit under the pointer.
    fn ground(&mut self, r: Rect, hit: Hit) {
        let color = if self.hover == Some(hit) { self.c.hover } else { self.c.field };
        self.cv.round_fill(r, self.px(6.0), color, 255);
    }

    fn mid_text(&mut self, text: &str, x: i32, mid: i32, color: u32) -> i32 {
        self.cv.text(&mut self.f.ui, text, x as f32, mid - self.uh / 2, color, self.view)
    }

    fn small(&mut self, text: &str, x: i32, mid: i32, color: u32) -> i32 {
        self.cv.text(&mut self.f.small, text, x as f32, mid - self.sh / 2, color, self.view)
    }

    /// Words centered in a button.
    fn label(&mut self, text: &str, r: Rect, color: u32) {
        let w = self.f.ui.width(text);
        self.cv.text(&mut self.f.ui, text, (r.x + (r.w - w) / 2) as f32, r.y + (r.h - self.uh) / 2, color, r);
    }

    fn button(&mut self, x: i32, mid: i32, text: &str, hit: Hit) -> Rect {
        let r = Rect { x, y: mid - self.ctl_h / 2, w: self.f.ui.width(text) + self.px(20.0), h: self.ctl_h };
        self.ground(r, hit);
        self.label(text, r, self.c.text);
        self.hits.push((r, hit));
        r
    }

    fn icon_button(&mut self, x: i32, mid: i32, icon: char, hit: Hit) {
        let b = self.ctl_h;
        let r = Rect { x, y: mid - b / 2, w: b, h: b };
        let lit = self.hover == Some(hit);
        if lit {
            self.cv.round_fill(r, self.px(6.0), self.c.hover, 255);
        }
        let icon = if self.copied == Some(hit) { icons::CHECK } else { icon };
        self.icon(icon, r, self.px(16.0), if lit { self.c.text } else { self.c.dim });
        self.hits.push((r, hit));
    }

    /// A field: what is typed in it, else what it says, else what it wants.
    fn field(&mut self, r: Rect, says: &str, typed: Option<&TextField>, hint: &str, ok: bool, hit: Hit) {
        if typed.is_some() {
            self.cv.round_fill(r, self.px(6.0), self.c.field, 255);
            self.cv.ring(r, self.px(6.0), 1, if ok { self.c.faint } else { RED });
        } else {
            self.ground(r, hit);
        }
        let (tx, ty) = (r.x + self.px(10.0), r.y + (r.h - self.uh) / 2);
        let room = r.w - self.px(20.0);
        let empty = typed.map_or(says.is_empty(), |f| f.text.is_empty());
        if empty {
            self.cv.text(&mut self.f.ui, hint, tx as f32, ty, self.c.faint, r);
        }
        match typed {
            Some(f) => {
                f.draw(self.cv, &mut self.f.ui, tx, ty, self.c.text, mix(self.c.panel, self.c.text, 60), true, r);
            }
            None => {
                self.cv.text_fit(&mut self.f.ui, says, tx, ty, room, self.c.text, r);
            }
        }
        self.hits.push((r, hit));
    }

    /// Text in the terminal's font, its ligatures made, a color to each part.
    fn code(&mut self, parts: &[(&str, u32, u8)], x: i32, y: i32, clip: Rect) -> i32 {
        let chars: Vec<char> = parts.iter().flat_map(|(t, _, _)| t.chars()).collect();
        let inks: Vec<(u32, u8)> = parts.iter().flat_map(|(t, c, s)| t.chars().map(|_| (*c, *s))).collect();
        let mut ids: Vec<Option<u16>> = vec![None; chars.len()];
        // A word at a time, as a pane has them.
        let mut i = 0;
        for word in chars.split(|c| *c == ' ') {
            if word.len() > 1 {
                let text: String = word.iter().collect();
                for &(k, id) in self.f.shape(&text, false).unwrap_or_default() {
                    if let Some(at) = ids.get_mut(i + k as usize) {
                        *at = Some(id);
                    }
                }
            }
            i += word.len() + 1;
        }
        let cw = self.f.cell_w;
        for (i, ch) in chars.iter().enumerate() {
            let at = x + i as i32 * cw;
            if *ch == ' ' || at + cw > clip.x + clip.w {
                continue;
            }
            let (ink, style) = inks[i];
            let g = match ids[i] {
                Some(id) => self.f.glyph_id(id, style),
                None => self.f.glyph(*ch, style),
            };
            self.cv.glyph(g, at, y, ink, clip);
        }
        x + chars.len() as i32 * cw
    }

    /// A control with its right edge at `right`: where the next one ends.
    fn ctl(&mut self, ctl: &Ctl, right: i32, mid: i32) -> i32 {
        let (gap, b) = (self.px(8.0), self.ctl_h);
        match ctl {
            Ctl::Switch(key, on) => {
                let (w, h) = (self.px(34.0), self.px(20.0));
                let r = Rect { x: right - w, y: mid - h / 2, w, h };
                let hit = Hit::Toggle(*key);
                // Neutral, on or off: the accent is for what it means.
                let track = if *on { mix(self.c.panel, self.c.text, 215) } else { self.c.hover };
                self.cv.round_fill(r, h / 2, track, 255);
                let d = self.px(14.0);
                let inset = (h - d) / 2;
                let kx = if *on { r.x + w - d - inset } else { r.x + inset };
                let knob = if *on { self.c.panel } else if self.hover == Some(hit) { self.c.text } else { self.c.dim };
                self.cv.round_fill(Rect { x: kx, y: r.y + inset, w: d, h: d }, d / 2, knob, 255);
                let m = self.px(5.0);
                self.hits.push((Rect { x: r.x - m, y: r.y - m, w: w + 2 * m, h: h + 2 * m }, hit));
                r.x - gap
            }
            Ctl::Seg(key, names, at) => self.seg(names, *at, right, mid, |i| Hit::Pick(*key, i)) - gap,
            Ctl::Choice(text, hit) => {
                let w = self.f.ui.width(text) + self.px(34.0);
                let r = Rect { x: right - w, y: mid - b / 2, w, h: b };
                self.ground(r, *hit);
                self.mid_text(text, r.x + self.px(10.0), mid, self.c.text);
                let i = self.px(12.0);
                self.icon(icons::CHEVRON_DOWN, Rect { x: r.x + w - self.px(21.0), y: mid - i / 2, w: i, h: i }, i, self.c.dim);
                self.hits.push((r, *hit));
                r.x - gap
            }
            Ctl::Step(key, value) => {
                let (bw, vw) = (self.px(24.0), self.f.ui.width(value).max(self.px(38.0)));
                let r = Rect { x: right - 2 * bw - vw, y: mid - b / 2, w: 2 * bw + vw, h: b };
                self.cv.round_fill(r, self.px(6.0), self.c.field, 255);
                for (x, by, glyph) in [(r.x, -1, "−"), (r.x + bw + vw, 1, "+")] {
                    let (part, hit) = (Rect { x, y: r.y, w: bw, h: b }, Hit::Step(*key, by));
                    let lit = self.hover == Some(hit);
                    if lit {
                        self.cv.round_fill(part, self.px(6.0), self.c.hover, 255);
                    }
                    self.label(glyph, part, if lit { self.c.text } else { self.c.dim });
                    self.hits.push((part, hit));
                }
                self.label(value, Rect { x: r.x + bw, w: vw, ..r }, self.c.text);
                r.x - gap
            }
            Ctl::Button(text, hit) => {
                let w = self.f.ui.width(text) + self.px(20.0);
                self.button(right - w, mid, text, *hit);
                right - w - gap
            }
            Ctl::Icon(icon, hit) => {
                // Its glyph at the edge, as a control's side would be.
                let x = right - b + self.px(6.0);
                self.icon_button(x, mid, *icon, *hit);
                x - self.px(4.0)
            }
            Ctl::Agent(mark, name, on, hit) => {
                let (pad, s) = (self.px(9.0), self.px(14.0));
                let w = self.agent_w(name);
                let r = Rect { x: right - w, y: mid - b / 2, w, h: b };
                if *on || self.hover == Some(*hit) {
                    self.cv.round_fill(r, self.px(6.0), if *on { self.c.hover } else { self.c.field }, 255);
                }
                let ink = if *on { self.c.text } else { self.c.faint };
                self.icon(*mark, Rect { x: r.x + pad, y: mid - s / 2, w: s, h: s }, s, ink);
                self.mid_text(name, r.x + pad + s + self.px(6.0), mid, ink);
                self.hits.push((r, *hit));
                r.x - self.px(4.0)
            }
            Ctl::Text(text) => {
                let w = self.f.small.width(text);
                self.small(text, right - w, mid, self.c.dim);
                right - w - gap
            }
            Ctl::Mono(text) => {
                let w = self.f.mono.width(text);
                let h = self.f.mono.height;
                self.cv.text(&mut self.f.mono, text, (right - w) as f32, mid - h / 2, self.c.dim, self.view);
                right - w - gap
            }
            Ctl::Accents(at) => {
                let colors: Vec<u32> = ACCENTS.iter().map(|a| a.1).collect();
                self.dots(&colors, *at, right - self.dots_w(colors.len(), self.px(7.0)), mid, self.px(7.0), Hit::Accent) - self.dots_w(colors.len(), self.px(7.0)) - gap
            }
            Ctl::Field(says, typed, ok, w, hit) => {
                let w = if *w == 0 { (self.f.ui.width(says) + self.px(20.0)).min(self.px(260.0)) } else { *w };
                let r = Rect { x: right - w, y: mid - b / 2, w, h: b };
                self.field(r, says, typed.as_ref(), "", *ok, *hit);
                r.x - gap
            }
        }
    }

    /// How wide an agent's switch is (Ctl::Agent).
    fn agent_w(&mut self, name: &str) -> i32 {
        self.px(38.0) + self.f.ui.width(name)
    }

    /// Two or three choices, all in view: where they start.
    fn seg(&mut self, names: &[&str], at: usize, right: i32, mid: i32, hit: impl Fn(usize) -> Hit) -> i32 {
        let (pad, inset, b) = (self.px(10.0), self.px(2.0), self.ctl_h);
        let widths: Vec<i32> = names.iter().map(|n| self.f.ui.width(n) + 2 * pad).collect();
        let w = widths.iter().sum::<i32>() + inset * (names.len() as i32 + 1);
        let r = Rect { x: right - w, y: mid - b / 2, w, h: b };
        self.cv.round_fill(r, self.px(7.0), mix(self.c.panel, self.c.side, 190), 255);
        self.cv.ring(r, self.px(7.0), 1, mix(self.c.panel, self.c.edge, 130));
        let mut x = r.x + inset;
        for (i, name) in names.iter().enumerate() {
            let part = Rect { x, y: r.y + inset, w: widths[i], h: b - 2 * inset };
            let h = hit(i);
            if i == at {
                self.cv.round_fill(part, self.px(5.0), self.c.hover, 255);
            }
            self.label(name, part, if i == at || self.hover == Some(h) { self.c.text } else { self.c.dim });
            self.hits.push((part, h));
            x += widths[i] + inset;
        }
        r.x
    }

    fn dots_w(&self, n: usize, gap: i32) -> i32 {
        n as i32 * (self.px(16.0) + gap) - gap
    }

    /// Colors to pick from, the one there ringed: where they end.
    fn dots(&mut self, colors: &[u32], at: Option<usize>, x: i32, mid: i32, gap: i32, hit: impl Fn(usize) -> Hit) -> i32 {
        let d = self.px(16.0);
        let mut dx = x;
        for (i, color) in colors.iter().enumerate() {
            let r = Rect { x: dx, y: mid - d / 2, w: d, h: d };
            self.cv.round_fill(r, d / 2, *color, 255);
            let h = hit(i);
            let m = self.px(3.0);
            let ring = Rect { x: r.x - m, y: r.y - m, w: d + 2 * m, h: d + 2 * m };
            if at == Some(i) {
                self.cv.ring(ring, d / 2 + m, self.px(1.5).max(1), self.c.text);
            } else if self.hover == Some(h) {
                self.cv.ring(ring, d / 2 + m, 1, self.c.dim);
            }
            self.hits.push((ring, h));
            dx += d + gap;
        }
        dx - gap
    }

    /// A setting's name; what matches what is looked for in full ink, the
    /// rest in gray.
    fn name(&mut self, name: &str, x: i32, mid: i32, color: u32) -> i32 {
        let low = name.to_lowercase();
        let at = low.find(&self.q).filter(|_| !self.q.is_empty() && low.len() == name.len());
        match at {
            Some(at) => {
                let (a, rest) = name.split_at(at);
                let (b, c) = rest.split_at(self.q.len());
                let x = self.mid_text(a, x, mid, self.c.dim);
                let x = self.mid_text(b, x, mid, self.c.text);
                self.mid_text(c, x, mid, self.c.dim)
            }
            None => self.mid_text(name, x, mid, color),
        }
    }

    /// A line drawn, and the rule under it.
    fn line(&mut self, name: &str, under: bool, left: &[Left], ctls: &[Ctl], reset: Option<Hit>) {
        self.rule();
        let mid = self.y + self.row_h / 2;
        let mut right = self.right;
        for ctl in ctls.iter().rev() {
            right = self.ctl(ctl, right, mid);
        }
        if let Some(hit) = reset {
            let b = self.px(22.0);
            let r = Rect { x: right - b, y: mid - b / 2, w: b, h: b };
            let ink = if self.hover == Some(hit) { self.c.text } else { self.c.dim };
            self.icon(icons::RESTART, r, self.px(14.0), ink);
            self.hits.push((r, hit));
            right = r.x - self.px(8.0);
        }
        let x = self.x + if under { self.px(16.0) } else { 0 };
        let mut x = self.name(name, x, mid, if under { self.c.dim } else { self.c.text }) + self.px(12.0);
        for part in left {
            x = self.left(part, x, mid, right - x);
        }
        self.y += self.row_h;
    }

    /// A line with a mark before its name.
    fn marked(&mut self, mark: char, name: &str, left: &[Left], ctls: &[Ctl]) {
        self.rule();
        self.ruled = false;
        let s = self.px(18.0);
        self.icon(mark, Rect { x: self.x, y: self.y + (self.row_h - s) / 2, w: s, h: s }, s, self.c.dim);
        let x = self.x;
        self.x += s + self.px(12.0);
        self.line(name, false, left, ctls, None);
        self.x = x;
    }

    fn left(&mut self, part: &Left, x: i32, mid: i32, room: i32) -> i32 {
        let gap = self.px(8.0);
        match part {
            Left::Text(t) | Left::Red(t) => {
                let ink = if matches!(part, Left::Red(_)) { RED } else { self.c.dim };
                self.cv.text_fit(&mut self.f.small, t, x, mid - self.sh / 2, room.max(0), ink, self.view) + gap
            }
            Left::Link(t, hit) => {
                let lit = self.hover == Some(*hit);
                let end = self.small(t, x, mid, if lit { self.c.text } else { self.c.dim });
                if lit {
                    self.cv.fill(Rect { x, y: mid + self.sh / 2, w: end - x, h: 1 }, self.c.dim);
                }
                self.hits.push((Rect { x, y: mid - self.ctl_h / 2, w: end - x, h: self.ctl_h }, *hit));
                end
            }
            Left::Icon(icon, hit) => {
                self.icon_button(x, mid, *icon, *hit);
                x + self.ctl_h
            }
            Left::Color(mark) => {
                let (text, color) = ("#3E63DD", 0x3E63DDu32);
                let (cw, ch) = (self.f.cell_w, self.f.cell_h);
                let w = text.len() as i32 * cw;
                if ch > self.row_h || w > room {
                    return x;
                }
                let r = Rect { x, y: mid - ch / 2, w, h: ch };
                let mut ink = self.c.text;
                match *mark {
                    "Background" | "Mixed" => {
                        self.cv.fill(r, color);
                        ink = crate::canvas::on(color);
                    }
                    "Soft background" => {
                        self.cv.fill(r, mix(self.c.panel, color, 85));
                        self.cv.fill(Rect { y: r.y + ch - self.px(2.0), h: self.px(2.0), ..r }, color);
                    }
                    "Underline" => self.cv.fill(Rect { y: r.y + ch - self.px(2.0), h: self.px(2.0), ..r }, color),
                    "Square" => {
                        let d = (cw * 9 / 10).min(ch);
                        self.cv.fill(Rect { x: r.x, y: mid - d / 2, w: d, h: d }, color);
                        return self.code(&[(text, ink, 0)], x + cw + self.px(3.0), r.y, self.view) + gap;
                    }
                    _ => {}
                }
                self.code(&[(text, ink, 0)], x, r.y, self.view) + gap
            }
            Left::Ligatures => {
                let ch = self.f.cell_h;
                if ch > self.row_h {
                    return x;
                }
                let dim = self.c.dim;
                self.code(&[("=> != ->", dim, 0)], x, mid - ch / 2, self.view) + gap
            }
            Left::Code => {
                let sample = "git log --oneline | grep \"fix\"";
                let (cw, ch) = (self.f.cell_w, self.f.cell_h);
                let pad = self.px(8.0);
                let w = sample.len() as i32 * cw + 2 * pad;
                let h = ch + self.px(6.0);
                if h > self.row_h || w > room {
                    return x;
                }
                let r = Rect { x, y: mid - h / 2, w, h };
                self.cv.round_fill(r, self.px(5.0), self.scheme.bg, 255);
                let lines = vec![sample.chars().collect::<Vec<char>>()];
                for tok in super::editor::syntax::tokens(&lines).into_iter().flatten() {
                    for k in tok.start..tok.end {
                        if lines[0][k] != ' ' {
                            let ink = self.scheme.color(tok.kind);
                            let g = self.f.glyph(lines[0][k], 0);
                            self.cv.glyph(g, r.x + pad + k as i32 * cw, mid - ch / 2, ink, r);
                        }
                    }
                }
                x + w + gap
            }
        }
    }

    /// The ground of a row opened, `rows` lines tall with its own.
    fn opened(&mut self, rows: i32) {
        let m = self.px(12.0);
        let r = Rect { x: self.x - m, y: self.y, w: self.right - self.x + 2 * m, h: rows * self.row_h + self.px(6.0) };
        self.cv.round_fill(r, self.px(8.0), mix(self.c.panel, self.c.side, 200), 255);
    }

    /// A row of a list: its mark, its name, what is said of it at the right,
    /// and the chevron that opens it.
    fn entry(&mut self, mark: char, ink: u32, name: &str, detail: &str, open: bool, hit: Hit) {
        self.rule();
        let mid = self.y + self.row_h / 2;
        let m = self.px(12.0);
        let r = Rect { x: self.x - m, y: self.y + 1, w: self.right - self.x + 2 * m, h: self.row_h - 3 };
        if self.hover == Some(hit) && !open {
            self.cv.round_fill(r, self.px(7.0), self.c.field, 255);
        }
        let s = self.px(18.0);
        self.icon(mark, Rect { x: self.x, y: mid - s / 2, w: s, h: s }, s, ink);
        let end = self.name(name, self.x + s + self.px(12.0), mid, self.c.text);
        let i = self.px(12.0);
        let chev = Rect { x: self.right - i, y: mid - i / 2, w: i, h: i };
        self.icon(if open { icons::CHEVRON_DOWN } else { icons::CHEVRON_RIGHT }, chev, i, self.c.dim);
        let room = chev.x - self.px(10.0) - end - self.px(16.0);
        let w = self.f.small.width(detail).min(room);
        if w > 0 {
            let x = chev.x - self.px(10.0) - w;
            self.cv.text_fit(&mut self.f.small, detail, x, mid - self.sh / 2, w, self.c.dim, self.view);
        }
        self.hits.push((r, hit));
        self.y += self.row_h;
    }

    /// A machine's badge as a pane's header has it: Solar's server on a deep
    /// shade of its color, then its name, dark or light, on the color.
    /// Where it ends.
    fn machine_badge(&mut self, x: i32, mid: i32, name: &str, color: u32, glyph: char) -> i32 {
        let (white, black) = (0xFFFFFF, 0x000000);
        let h = self.f.ui.height - self.px(1.0);
        let (blk, ih, r) = (self.px(18.0), self.px(12.0), self.px(4.0));
        let (p6, p7) = (self.px(6.0), self.px(7.0));
        let w = blk + p6 + self.f.ui.width(name) + p7;
        let all = Rect { x, y: mid - h / 2, w, h };
        self.cv.round_fill(all, r, color, 255);
        let mark = Rect { x, y: all.y, w: blk, h };
        self.cv.round_fill(mark, r, mix(color, black, 97), 255);
        self.cv.fill(Rect { x: mark.x + blk - r, w: r, ..mark }, mix(color, black, 97));
        self.icon(glyph, Rect { x: x + (blk - ih) / 2, y: mid - ih / 2, w: ih, h: ih }, ih, mix(color, white, 140));
        let ink = if crate::theme::luma(color) > 0.45 { mix(color, black, 215) } else { mix(color, white, 230) };
        let ty = mid - self.f.ui.height / 2;
        self.cv.text(&mut self.f.ui, name, (x + blk + p6) as f32, ty, ink, self.view);
        x + w
    }

    /// A line of a row opened: what it is in gray, then where its controls
    /// start, and its middle.
    fn inner(&mut self, name: &str) -> (i32, i32) {
        let mid = self.y + self.row_h / 2;
        self.small(name, self.x, mid, self.c.dim);
        self.y += self.row_h;
        (self.x + self.px(92.0), mid)
    }

    /// A line that adds something: a +, then its field once clicked.
    fn add(&mut self, words: &str, hint: &str, typing: Option<&TextField>, hit: Hit) {
        self.rule();
        let mid = self.y + self.row_h / 2;
        match typing {
            Some(f) => {
                let r = Rect { x: self.x, y: mid - self.ctl_h / 2, w: self.right - self.x, h: self.ctl_h };
                self.field(r, "", Some(f), hint, true, hit);
            }
            None => {
                let ink = if self.hover == Some(hit) { self.c.text } else { self.c.dim };
                let (s, box_) = (self.px(14.0), self.px(18.0));
                self.icon(icons::PLUS, Rect { x: self.x, y: mid - box_ / 2, w: box_, h: box_ }, s, ink);
                let end = self.mid_text(words, self.x + box_ + self.px(12.0), mid, ink);
                self.hits.push((Rect { x: self.x, y: self.y, w: end - self.x, h: self.row_h }, hit));
            }
        }
        self.y += self.row_h;
    }
}

/// What a shortcut or a line is found by: every word typed somewhere in it.
fn found(q: &str, name: &str, more: &[&str]) -> bool {
    q.split_whitespace().all(|w| name.to_lowercase().contains(w) || more.iter().any(|m| m.to_lowercase().contains(w)))
}

impl App {
    /// The settings that are a line each, page by page, as they are now.
    fn lines(&self, st: &Settings) -> Vec<Line> {
        let c = &self.config;
        let reset = |key: Key| self.modified(key).then_some(Hit::Reset(key));
        let at = |choices: &[&str], now: &str| choices.iter().position(|n| n.eq_ignore_ascii_case(now)).unwrap_or(0);
        let switch = |page, group, name, also, key, on| Line { page, group, name, also, ctls: vec![Ctl::Switch(key, on)], reset: reset(key), ..Default::default() };
        let mut out = vec![
            switch(GENERAL, "Startup", "Open at login", "autostart boot start", Key::Login, (st.section == GENERAL || !st.search.text.is_empty()) && crate::login::on()),
            Line { page: GENERAL, group: "Startup", name: "Last session", also: "restore resume reboot", ctls: vec![Ctl::Seg(Key::Restore, &["Restore", "Ask"], at(RESTORES, &c.restore))], reset: reset(Key::Restore), ..Default::default() },
            Line { page: GENERAL, group: "About", name: "Version", also: "about commit", ctls: vec![Ctl::Text(crate::version().trim_start_matches("jot ").to_string()), Ctl::Icon(icons::COPY, Hit::CopyVersion)], ..Default::default() },
            Line { page: GENERAL, group: "About", name: "Configuration", also: "config.toml file", ctls: vec![Ctl::Text(persist::shorten(&persist::config_path())), Ctl::Button("Open", Hit::OpenConfig)], ..Default::default() },
            Line { page: GENERAL, group: "About", name: "Debug log", also: "file", ctls: vec![Ctl::Text(persist::shorten(&crate::debuglog::log_path())), Ctl::Button("Open", Hit::OpenLog), Ctl::Switch(Key::Debug, crate::debug())], ..Default::default() },
        ];
        // Start at boot, as it stands, first; what keeps it from working
        // said with what fixes it.
        if let Some(b) = &st.boot {
            let mut boot = Line { page: GENERAL, group: "Startup", name: "Start at boot", also: "restart reboot systemd service background keep running terminals", ..Default::default() };
            let wanted = c.start_at_boot;
            match (b.systemd, b.on, b.running) {
                (false, ..) => boot.left = vec![Left::Text("Needs systemd".into())],
                (true, false, _) if wanted => {
                    boot.left = vec![Left::Red("Not enabled".into())];
                    boot.ctls = vec![Ctl::Button("Fix", Hit::BootFix), Ctl::Switch(Key::Boot, true)];
                }
                (true, on, running) => {
                    boot.left = vec![Left::Text(if !on { String::new() } else if running { "Running".into() } else { "From the next restart".into() })];
                    boot.ctls = vec![Ctl::Switch(Key::Boot, on)];
                }
            }
            out.insert(0, boot);
            // Started as the machine starts only with Linger on; without it,
            // at the next login.
            if b.systemd && b.on && !b.linger {
                out.insert(1, Line { page: GENERAL, group: "Startup", name: "Before login", find: "Start before login", also: "linger boot loginctl", under: true, left: vec![Left::Red("Off: starts at login".into())], ctls: vec![Ctl::Icon(icons::COPY, Hit::CopyLinger), Ctl::Button("Turn on", Hit::LingerFix)], ..Default::default() });
            }
        }
        // Only a machine has a boot: a browser's tab shows what its machine has.
        if cfg!(target_arch = "wasm32") {
            out.retain(|l| l.name != "Start at boot");
        }
        let accent = ACCENTS.iter().position(|(_, a)| *a == self.accent);
        let font = |key: Key, size: Key| if self.modified(key) && self.modified(size) { Some(Hit::ResetFont(key)) } else { reset(key).or(reset(size)) };
        let fonts = [
            ("Terminal", Key::Family, Key::Size, c.font_family.clone(), self.font_size, "Terminal font", "Terminal font size"),
            ("Interface", Key::UiFamily, Key::UiSize, c.ui_font_family.clone(), c.ui_font_size, "Interface font", "Interface font size"),
        ];
        out.push(Line { page: APPEARANCE, name: "Theme", also: "color dark light", ctls: vec![Ctl::Choice(self.theme.name.to_string(), Hit::Themes)], reset: reset(Key::Theme), ..Default::default() });
        out.push(Line { page: APPEARANCE, name: "Accent color", also: "highlight", ctls: vec![Ctl::Accents(accent)], reset: reset(Key::Accent), ..Default::default() });
        for (name, family, size, face, points, find, find_size) in fonts {
            let (a, b) = (Ctl::Choice(face, Hit::Open(family)), Ctl::Step(size, format!("{points}")));
            out.push(Line { page: APPEARANCE, group: "Fonts", name, ctls: vec![a.clone(), b.clone()], reset: font(family, size), parts: vec![(find, a, reset(family)), (find_size, b, reset(size))], ..Default::default() });
        }
        out.push(Line { page: APPEARANCE, group: "Fonts", name: "Line height", also: "spacing", ctls: vec![Ctl::Step(Key::LineHeight, format!("{:.2}", c.line_height))], reset: reset(Key::LineHeight), ..Default::default() });
        out.push(Line { left: vec![Left::Ligatures], ..switch(APPEARANCE, "Fonts", "Ligatures", "font", Key::Ligatures, c.ligatures) });
        out.push(switch(APPEARANCE, "Fonts", "Bold text", "font weight", Key::Bold, c.bold_text));

        out.push(switch(TERMINAL, "Panes", "Pane headers", "captions title", Key::Captions, c.captions));
        out.push(switch(TERMINAL, "Panes", "Command status", "bars success failure exit duration", Key::CommandBars, c.command_bars));
        out.push(switch(TERMINAL, "Panes", "Path and link chips", "prompt url", Key::PromptChips, c.prompt_chips));
        let mark = COLOR_MARKS[at(COLOR_MARKS, &c.color_marks)];
        out.push(Line { page: TERMINAL, group: "Colors", name: "Color previews", also: "hex rgb output", left: vec![Left::Color(mark)], ctls: vec![Ctl::Choice(mark.to_string(), Hit::Open(Key::ColorMarks))], reset: reset(Key::ColorMarks), ..Default::default() });
        let scheme = super::editor::syntax::scheme(&c.editor_colors, self.cur_theme).name;
        out.push(Line { page: TERMINAL, group: "Colors", name: "Command editor colors", also: "syntax scheme", left: vec![Left::Code], ctls: vec![Ctl::Choice(scheme.to_string(), Hit::Open(Key::EditorColors))], reset: reset(Key::EditorColors), ..Default::default() });
        out.push(Line { page: TERMINAL, group: "Colors", name: "Minimum contrast", also: "readable faint", ctls: vec![Ctl::Step(Key::Contrast, format!("{:.1}", c.min_contrast))], reset: reset(Key::Contrast), ..Default::default() });

        out.push(switch(WORKSPACES, "", "Workspace colors", "accent", Key::WsColors, c.workspace_colors));

        // This machine: its Downloads folder, and jot in the browser there.
        let this = "This machine";
        let typed = st.medit.as_ref().filter(|e| e.was.is_empty()).map(|e| e.downloads.clone());
        // As wide as it is, and wider to type in.
        let w = if typed.is_some() { self.px(260.0) } else { 0 };
        let downloads = Ctl::Field(c.downloads.clone(), typed, true, w, if st.medit.as_ref().is_some_and(|e| e.was.is_empty()) { Hit::EditField(3) } else { Hit::MachineEdit(0) });
        out.push(Line { page: MACHINES, group: this, name: "Downloads", also: "folder files", ctls: vec![downloads], ..Default::default() });
        let typed = st.medit.as_ref().filter(|e| e.was.is_empty()).map(|e| e.drop_folder.clone());
        let w = if typed.is_some() { self.px(260.0) } else { 0 };
        let drops = Ctl::Field(c.drop_folder.clone(), typed, true, w, if st.medit.as_ref().is_some_and(|e| e.was.is_empty()) { Hit::EditField(4) } else { Hit::MachineEdit(0) });
        out.push(Line { page: MACHINES, group: this, name: "Drop folder", also: "dragged dropped files", ctls: vec![drops], ..Default::default() });
        let left = match (&st.web_state, c.web) {
            (_, false) => vec![],
            (Some(State::On(p)), _) => vec![Left::Link(format!("localhost:{p}"), Hit::WebOpen), Left::Icon(icons::COPY, Hit::WebCopy)],
            (Some(State::Starting(_)), _) => vec![Left::Text("Starting…".into())],
            (Some(State::Taken(p, who)), _) if who.is_empty() => vec![Left::Red(format!("Port {p} is in use"))],
            (Some(State::Taken(p, who)), _) => vec![Left::Red(format!("Port {p} is in use by {who}"))],
            (None, _) => vec![Left::Red("Not running".into()), Left::Text("Run jot restart".into())],
        };
        out.push(Line { left, ..switch(MACHINES, this, "Browser access", "web localhost chrome", Key::Web, c.web) });
        if c.web {
            let typed = st.web_port.clone();
            let ok = typed.as_ref().is_none_or(|f| crate::webstate::port(&f.string()).is_some());
            out.push(Line { page: MACHINES, group: this, name: "Port", find: "Browser port", also: "web localhost", under: true, ctls: vec![Ctl::Field(c.web_port.to_string(), typed, ok, self.px(68.0), Hit::WebPort)], reset: reset(Key::WebPort), ..Default::default() });
            let size = c.web_font_size.unwrap_or(c.font_size);
            out.push(Line { page: MACHINES, group: this, name: "Text size", find: "Browser text size", also: "web font", under: true, ctls: vec![Ctl::Step(Key::WebSize, format!("{size}"))], reset: reset(Key::WebSize), ..Default::default() });
        }

        // Reaching this machine from another device (reach/): Google, the
        // devices let in, whether its door is open.
        #[cfg(not(target_arch = "wasm32"))]
        {
            let r = crate::reach::State::load();
            let group = "From anywhere";
            let (left, ctls) = match (crate::reach::cli::linking(), &r.google) {
                (Some(s), _) if s.starts_with("Waiting") => (vec![Left::Text(s)], vec![]),
                (Some(e), _) => (vec![Left::Red(e)], vec![Ctl::Button("Connect", Hit::GoogleIn)]),
                (None, Some(g)) => (vec![Left::Text(format!("Connected · {}", g.email))], vec![Ctl::Button("Disconnect", Hit::GoogleOut)]),
                (None, None) => (vec![Left::Text("Phones signed in as you reach this machine from anywhere".into())], vec![Ctl::Button("Connect", Hit::GoogleIn)]),
            };
            out.push(Line { page: MACHINES, group, name: "Google", also: "remote phone android reach sign in account anywhere 5g", left, ctls, ..Default::default() });
            let devices = if r.devices.is_empty() { "None yet".to_string() } else { r.devices.iter().map(|d| d.name.as_str()).collect::<Vec<_>>().join(", ") };
            let forget = if r.devices.is_empty() { vec![] } else { vec![Ctl::Button("Forget all", Hit::DevicesForget)] };
            out.push(Line { page: MACHINES, group, name: "Devices let in", also: "remote phone android reach", left: vec![Left::Text(devices)], ctls: forget, ..Default::default() });
            let on = !r.off;
            out.push(Line { page: MACHINES, group, name: "Let devices in", also: "remote phone android reach gate network", left: vec![Left::Text(if on { "On this network without a sign-in, elsewhere with Google".into() } else { "Off".into() })], ctls: vec![Ctl::Button(if on { "Turn off" } else { "Turn on" }, Hit::ReachToggle)], ..Default::default() });
        }

        out.push(Line { page: WORKSPACES, name: "Always open", also: "claude agy agent resume restore project keep persistent", hidden: true, ctls: vec![Ctl::Button("Edit", Hit::Section(WORKSPACES))], ..Default::default() });

        out.push(Line { page: QUAKE, name: "Quake height", also: "size", hidden: true, ctls: vec![Ctl::Step(Key::QuakeHeight, format!("{}%", c.quake_height))], reset: reset(Key::QuakeHeight), ..Default::default() });
        out.push(Line { page: QUAKE, name: "Quake width", also: "size", hidden: true, ctls: vec![Ctl::Step(Key::QuakeWidth, format!("{}%", self.quake_width()))], reset: reset(Key::QuakeWidth), ..Default::default() });
        out.push(Line { page: QUAKE, name: "Position", also: "quake top bottom", ctls: vec![Ctl::Seg(Key::QuakePosition, &["Top", "Bottom"], at(QUAKE_POSITIONS, &c.quake_position))], reset: reset(Key::QuakePosition), ..Default::default() });
        out.push(Line { page: QUAKE, name: "Alignment", also: "quake left center right", ctls: vec![Ctl::Seg(Key::QuakeAlign, &["Left", "Center", "Right"], at(QUAKE_ALIGNS, super::quake::Shape::of(c).align(&c.quake_align)))], reset: reset(Key::QuakeAlign), ..Default::default() });
        out.push(Line { page: QUAKE, name: "Display", also: "quake monitor screen pointer primary", ctls: vec![Ctl::Seg(Key::QuakeMonitor, &["Follow pointer", "Primary"], at(QUAKE_MONITORS, &c.quake_monitor))], reset: reset(Key::QuakeMonitor), ..Default::default() });
        out.push(switch(QUAKE, "", "Show on all desktops", "quake workspaces", Key::QuakeAllWorkspaces, c.quake_all_workspaces));
        out.push(switch(QUAKE, "", "Hide when unfocused", "quake focus blur", Key::QuakeHideOnBlur, c.quake_hide_on_blur));
        out.push(Line { page: QUAKE, name: "Shortcut command", also: "quake key bind", ctls: vec![Ctl::Mono("jot --quake"), Ctl::Icon(icons::COPY, Hit::CopyQuake)], ..Default::default() });
        out
    }

    pub(super) fn draw_settings(&mut self) {
        let Some(mut st) = self.settings.take() else { return };
        let c = self.theme.chrome();
        let r = self.settings_rect();
        // What it covers kept (see floats_off): its panel, or the whole
        // window while a list hangs off it, which can go past the panel.
        let area = if st.dropdown.is_some() || st.medit.as_ref().is_some_and(|e| e.icons.is_some()) {
            Rect { x: 0, y: 0, w: self.canvas.width, h: self.canvas.height }
        } else {
            let m = self.px(32.0);
            Rect { x: r.x - m, y: r.y - m, w: r.w + 2 * m, h: r.h + 2 * m }
        };
        self.float_save(area);
        let scale = self.scale;
        let px = |v: f32| (v * scale).round() as i32;
        let hover = st.hover;
        let q = st.search.string().trim().to_lowercase();
        let finding = !q.is_empty();
        let (on_ws, on_machines) = (st.section == WORKSPACES, st.section == MACHINES);
        if on_machines || finding {
            st.web_state = crate::webstate::read();
        }
        if on_ws && !finding {
            self.keep_look(&mut st);
        }
        let keeps = self.config.keep_open.clone();
        let lines = self.lines(&st);
        let ws_rows: Vec<WsRow> = if on_ws || finding {
            let given = self.ws_accents();
            self.workspaces.iter().enumerate().map(|(i, w)| WsRow { name: w.name.clone(), mark: self.ws_mark(i).unwrap_or(icons::WORKSPACE[0]), color: given.get(i).map_or(self.accent, |g| g.0), accent: w.accent.clone(), theme: w.theme.clone(), dir: self.ws_dir(i) }).collect()
        } else {
            Vec::new()
        };
        let projects = if on_ws || finding { self.project_rows() } else { Vec::new() };
        let machines = if on_machines || finding { self.machine_rows() } else { Vec::new() };
        let tests = if on_machines { self.machine_tests.lock().map(|t| t.clone()).unwrap_or_default() } else { HashMap::new() };
        let ssh_free: Vec<String> = if on_machines && st.madd.is_some() { super::machines::ssh_hosts().into_iter().filter(|h| !self.config.machine.iter().any(|s| s.host == *h)).take(6).collect() } else { Vec::new() };
        let quake = (super::quake::Shape::of(&self.config).rect(), super::quake::Shape::of(&self.config).align(&self.config.quake_align).to_ascii_lowercase(), self.config.quake_position.eq_ignore_ascii_case("bottom"), self.modified(Key::QuakeHeight) || self.modified(Key::QuakeWidth));
        let screen = if st.section == QUAKE { self.screen_shape() } else { 1.0 };
        let theme = self.theme;
        let scheme = super::editor::syntax::scheme(&self.config.editor_colors, self.cur_theme);
        let canvas_h = self.canvas.height;

        let (uh, sh) = (self.fonts.ui.height, self.fonts.small.height);
        let mut hits: Vec<(Rect, Hit)> = Vec::new();
        self.canvas.panel(r, px(12.0), c.panel, c.edge);

        // Down the left: the field that finds a setting, then the pages.
        let side = Rect { x: r.x + 1, y: r.y + 1, w: px(188.0).min(r.w / 3), h: r.h - 2 };
        self.canvas.round_fill(side, px(11.0), c.side, 255);
        self.canvas.fill(Rect { x: side.x + side.w - px(12.0), y: side.y, w: px(12.0), h: side.h }, c.side);
        self.canvas.fill(Rect { x: side.x + side.w, y: side.y, w: 1, h: side.h }, c.edge);
        let find = Rect { x: side.x + px(10.0), y: side.y + px(12.0), w: side.w - px(20.0), h: (uh + px(12.0)).max(px(32.0)) };
        self.canvas.round_fill(find, px(7.0), if hover == Some(Hit::Search) { c.hover } else { c.field }, 255);
        let typing = st.searching || finding;
        if typing {
            self.canvas.ring(find, px(7.0), 1, c.faint);
        }
        let i = px(16.0);
        self.canvas.icon_in(icons::SEARCH, Rect { x: find.x + px(9.0), y: find.y, w: i, h: find.h }, i, c.dim);
        let (tx, ty) = (find.x + px(9.0) + i + px(8.0), find.y + (find.h - uh) / 2);
        if st.search.text.is_empty() {
            self.canvas.text(&mut self.fonts.ui, "Search settings", tx as f32, ty, c.dim, find);
        }
        hits.push((find, Hit::Search));
        if typing {
            let clip = Rect { w: find.w - px(28.0), ..find };
            st.search.draw(&mut self.canvas, &mut self.fonts.ui, tx, ty, c.text, mix(c.panel, c.text, 60), true, clip);
        }
        if finding {
            let b = Rect { x: find.x + find.w - px(26.0), y: find.y + (find.h - px(22.0)) / 2, w: px(22.0), h: px(22.0) };
            self.canvas.icon_in(icons::CLOSE, b, px(12.0), if hover == Some(Hit::SearchClear) { c.text } else { c.dim });
            hits.push((b, Hit::SearchClear));
        }
        let nav_h = (uh + px(10.0)).max(px(30.0));
        let mut ny = find.y + find.h + px(10.0);
        for (i, name) in SECTIONS.iter().enumerate() {
            let row = Rect { x: find.x, y: ny, w: find.w, h: nav_h };
            // As the sidebar picks out its rows: a neutral step lighter, never
            // the accent; a fainter one under the pointer.
            let here = i == st.section && !finding;
            if here {
                self.canvas.round_fill(row, px(6.0), mix(c.side, c.text, 22), 255);
            } else if hover == Some(Hit::Section(i)) {
                self.canvas.round_fill(row, px(6.0), mix(c.side, c.text, 10), 255);
            }
            self.canvas.text(&mut self.fonts.ui, name, (row.x + px(10.0)) as f32, row.y + (nav_h - uh) / 2, if here { c.text } else { c.dim }, row);
            hits.push((row, Hit::Section(i)));
            ny += nav_h + px(2.0);
        }

        // On the right, the page, scrolled, kept inside its area.
        let view = Rect { x: side.x + side.w + 1, y: r.y + px(1.0), w: r.x + r.w - (side.x + side.w + 1) - px(1.0), h: r.h - px(2.0) };
        self.canvas.clip = Some(view);
        let top = view.y + px(14.0) - st.scroll;
        let mut p = Page {
            cv: &mut self.canvas,
            f: &mut self.fonts,
            c: theme.chrome(),
            scale,
            hover,
            hits: Vec::new(),
            copied: st.copied,
            view,
            x: view.x + px(28.0),
            right: view.x + view.w - px(52.0),
            y: top,
            ruled: false,
            uh,
            sh,
            row_h: (uh + px(18.0)).max(px(38.0)),
            ctl_h: (uh + px(8.0)).max(px(28.0)),
            q,
            scheme,
        };
        if finding {
            find_in_all(&mut p, &lines, &ws_rows, &projects, &machines);
        } else {
            match st.section {
                APPEARANCE => sample(&mut p, theme),
                QUAKE => st.screen = quake_screen(&mut p, screen, &quake),
                SHORTCUTS => shortcuts(&mut p),
                _ => {}
            }
            let mut group = "";
            for (n, l) in lines.iter().filter(|l| l.page == st.section && !l.hidden).enumerate() {
                if l.group != group {
                    group = l.group;
                    // The first starts level with the close button.
                    if n == 0 {
                        p.y -= px(14.0);
                    }
                    p.group(group);
                }
                p.line(l.name, l.under, &l.left, &l.ctls, l.reset);
            }
            match st.section {
                WORKSPACES => {
                    workspaces(&mut p, &st, &ws_rows, &keeps);
                    sessions(&mut p, &st, &keeps);
                    project_list(&mut p, &st, &projects);
                }
                MACHINES => machine_list(&mut p, &st, &machines, &tests, &ssh_free),
                _ => {}
            }
        }
        // A little room below the last row.
        let end = p.y + px(24.0);
        let page = std::mem::take(&mut p.hits);
        self.canvas.clip = None;
        st.content_h = end + st.scroll - view.y;
        st.view_h = view.h;
        let was = st.scroll;
        st.scroll = st.scroll.clamp(0, (st.content_h - st.view_h).max(0));
        // Grown shorter than it was scrolled (a row closed up): again.
        let again = st.scroll != was;
        // Only what can be seen can be clicked.
        hits.extend(page.into_iter().filter_map(|(rect, h)| {
            let top = rect.y.max(view.y);
            let bottom = (rect.y + rect.h).min(view.y + view.h);
            (bottom > top).then_some((Rect { x: rect.x, y: top, w: rect.w, h: bottom - top }, h))
        }));

        // At the top right: close.
        let cs = px(28.0);
        let close = Rect { x: r.x + r.w - cs - px(12.0), y: r.y + px(12.0), w: cs, h: cs };
        let lit = hover == Some(Hit::Close);
        if lit {
            self.canvas.round_fill(close, px(6.0), c.hover, 255);
        }
        self.canvas.icon_in(icons::CLOSE, close, px(16.0), if lit { c.text } else { c.dim });
        hits.push((close, Hit::Close));

        // The scrollbar, when the page is longer than the view.
        if st.content_h > st.view_h {
            let track = Rect { x: r.x + r.w - px(14.0), y: view.y + px(48.0), w: px(8.0), h: view.h - px(60.0) };
            let thumb_h = (track.h * st.view_h / st.content_h).max(px(32.0));
            let thumb_y = track.y + (track.h - thumb_h) * st.scroll / (st.content_h - st.view_h).max(1);
            let thumb = Rect { x: track.x + px(1.0), y: thumb_y, w: px(6.0), h: thumb_h };
            let busy = st.drag.is_some() || hover == Some(Hit::Thumb);
            self.canvas.round_fill(thumb, px(3.0), if busy { c.dim } else { c.faint }, 255);
            hits.push((track, Hit::Track));
            hits.push((Rect { x: track.x - px(4.0), y: thumb.y, w: track.w + px(8.0), h: thumb.h }, Hit::Thumb));
        }

        // A list, over everything, under what opened it.
        if let Some(d) = &mut st.dropdown {
            let shown = d.shown();
            let row = uh + px(12.0);
            let rows = if d.plain { d.items.len() } else { 10 };
            let widest = if d.plain { d.items.iter().map(|n| self.fonts.ui.width(n)).max().unwrap_or(0) + px(52.0) } else { px(280.0) };
            let w = d.anchor.w.max(widest);
            let field_h = if d.plain { 0 } else { uh + px(14.0) };
            let head = if d.plain { px(5.0) } else { px(8.0) + field_h + px(6.0) };
            let h = head + rows as i32 * row + px(5.0);
            let below = d.anchor.y + d.anchor.h + px(4.0);
            let top = if below + h <= canvas_h { below } else { (d.anchor.y - h - px(4.0)).max(0) };
            // Under its button's right edge; Add project's is at the left.
            let x = if d.key == Key::KeepAdd { d.anchor.x } else { d.anchor.x + d.anchor.w - w };
            let list = Rect { x: x.max(0), y: top, w, h };
            self.canvas.panel(list, px(8.0), c.panel, c.edge);
            if !d.plain {
                let filter = Rect { x: list.x + px(8.0), y: list.y + px(8.0), w: list.w - px(16.0), h: field_h };
                self.canvas.round_fill(filter, px(6.0), c.field, 255);
                let ty = filter.y + (field_h - uh) / 2;
                if d.filter.text.is_empty() {
                    self.canvas.text(&mut self.fonts.ui, "Filter", (filter.x + px(10.0)) as f32, ty, c.faint, filter);
                }
                d.filter.draw(&mut self.canvas, &mut self.fonts.ui, filter.x + px(10.0), ty, c.text, mix(c.panel, c.text, 60), true, filter);
            }
            d.selected = d.selected.min(shown.len().saturating_sub(1));
            if d.selected < d.first {
                d.first = d.selected;
            } else if d.selected >= d.first + rows {
                d.first = d.selected + 1 - rows;
            }
            d.first = d.first.min(shown.len().saturating_sub(rows));
            hits.push((list, Hit::Track));
            for (k, (i, name)) in shown.iter().enumerate().skip(d.first).take(rows) {
                let rr = Rect { x: list.x + px(5.0), y: list.y + head + (k - d.first) as i32 * row, w: list.w - px(10.0), h: row };
                // The row picked: the right-click menu's soft grey, never
                // the accent; the one there now is ticked.
                if hover == Some(Hit::Item(*i)) || (k == d.selected && !(d.plain && matches!(hover, Some(Hit::Item(_))))) {
                    self.canvas.round_fill(rr, px(6.0), mix(c.panel, c.text, if theme.dark { 36 } else { 22 }), 255);
                }
                let tick = d.current == Some(*i);
                self.canvas.text_fit(&mut self.fonts.ui, name, rr.x + px(10.0), rr.y + (row - uh) / 2, rr.w - px(if tick { 36.0 } else { 20.0 }), c.text, rr);
                if tick {
                    let t = px(14.0);
                    self.canvas.icon_in(icons::CHECK, Rect { x: rr.x + rr.w - t - px(8.0), y: rr.y, w: t, h: row }, t, c.dim);
                }
                hits.push((rr, Hit::Item(*i)));
            }
            if shown.is_empty() {
                self.canvas.text(&mut self.fonts.ui, if d.key == Key::KeepAdd && d.filter.string().trim().starts_with(['~', '/']) { "Enter adds this folder" } else { "No matches" }, (list.x + px(16.0)) as f32, list.y + head + px(6.0), c.faint, list);
            }
        }

        // A machine's More…: every Solar icon, by its groups, under its
        // button ("Machines · icon picker" on the "jot: left panel" canvas).
        st.icon_pop = None;
        let more = hits.iter().find(|(_, h)| *h == Hit::MachineIcons).map(|(r, _)| *r);
        if let (Some(anchor), Some(e)) = (more, st.medit.as_mut()) {
            if let Some(find) = e.icons.clone() {
                use super::machines::{icon_rows, IconRow, COMMON_ICONS, ICONS_A_ROW};
                let pad = px(10.0);
                let cell = px(36.0);
                let w = 2 * pad + ICONS_A_ROW as i32 * cell;
                let field_h = uh + px(14.0);
                let (head_h, shown_rows) = (px(24.0), 7usize);
                let foot_h = uh + px(12.0);
                let typed = find.string();
                let rows = icon_rows(&typed);
                e.icons_at = e.icons_at.min(rows.len().saturating_sub(shown_rows));
                let at = e.icons_at;
                let list_h: i32 = rows.iter().skip(at).take(shown_rows).map(|r| if matches!(r, IconRow::Head(_)) { head_h } else { cell }).sum();
                let h = pad + field_h + px(8.0) + list_h.max(cell) + px(6.0) + foot_h;
                let below = anchor.y + anchor.h + px(4.0);
                let top = if below + h <= canvas_h { below } else { (anchor.y - h - px(4.0)).max(0) };
                let pop = Rect { x: (anchor.x + anchor.w - w).clamp(0, (self.canvas.width - w).max(0)), y: top, w, h };
                self.canvas.panel(pop, px(8.0), c.panel, c.edge);
                hits.push((pop, Hit::IconPop));
                st.icon_pop = Some(pop);
                // What is typed, and how many it finds.
                let f = Rect { x: pop.x + pad, y: pop.y + pad, w: pop.w - 2 * pad, h: field_h };
                self.canvas.round_fill(f, px(6.0), c.field, 255);
                let s16 = px(14.0);
                self.canvas.icon_in(icons::SEARCH, Rect { x: f.x + px(8.0), y: f.y + (f.h - s16) / 2, w: s16, h: s16 }, s16, c.dim);
                let fx = f.x + px(30.0);
                let ty = f.y + (field_h - uh) / 2;
                if find.text.is_empty() {
                    self.canvas.text(&mut self.fonts.ui, "Find an icon", fx as f32, ty, c.faint, f);
                }
                find.draw(&mut self.canvas, &mut self.fonts.ui, fx, ty, c.text, mix(c.panel, c.text, 60), true, f);
                let n: usize = rows.iter().map(|r| if let IconRow::Cells(v) = r { v.len() } else { 0 }).sum();
                let said = if n == 1 { "1 icon".to_string() } else { format!("{n} icons") };
                let sw = self.fonts.small.width(&said);
                self.canvas.text(&mut self.fonts.small, &said, (f.x + f.w - px(10.0) - sw) as f32, f.y + (field_h - sh) / 2, c.dim, f);
                // The groups and their icons, from the row scrolled to.
                let now = e.icon.clone().unwrap_or_else(|| "server".into());
                let mut y = f.y + f.h + px(8.0);
                let mut lit_name = None;
                for row in rows.iter().skip(at).take(shown_rows) {
                    match row {
                        IconRow::Head(name) => {
                            self.canvas.text(&mut self.fonts.small, name, (pop.x + pad + px(2.0)) as f32, y + head_h - sh - px(4.0), c.dim, pop);
                            y += head_h;
                        }
                        IconRow::Cells(v) => {
                            for (j, &i) in v.iter().enumerate() {
                                let (name, glyph, _) = crate::solar_set::ICONS[i];
                                let r = Rect { x: pop.x + pad + j as i32 * cell, y, w: cell - px(4.0), h: cell - px(4.0) };
                                let hit = Hit::MachineIcon(COMMON_ICONS.len() + i);
                                let on = now == name;
                                let lit = hover == Some(hit);
                                if lit {
                                    lit_name = Some(name);
                                }
                                if on || lit {
                                    self.canvas.round_fill(r, px(6.0), mix(c.panel, c.text, if on { 40 } else { 24 }), 255);
                                }
                                let g = px(18.0);
                                self.canvas.icon_in(glyph, Rect { x: r.x + (r.w - g) / 2, y: r.y + (r.h - g) / 2, w: g, h: g }, g, if on || lit { c.text } else { c.dim });
                                hits.push((r, hit));
                            }
                            y += cell;
                        }
                    }
                }
                if n == 0 {
                    self.canvas.text(&mut self.fonts.ui, "None found", (pop.x + pad + px(4.0)) as f32, y + px(8.0), c.faint, pop);
                }
                // The one under the pointer, by name; the keys.
                let fy = pop.y + pop.h - foot_h;
                self.canvas.fill(Rect { x: pop.x + pad, y: fy, w: pop.w - 2 * pad, h: 1 }, c.edge);
                let mid_y = fy + (foot_h - sh) / 2;
                let shown_name = lit_name.unwrap_or(now.as_str());
                self.canvas.text(&mut self.fonts.small, shown_name, (pop.x + pad + px(2.0)) as f32, mid_y, c.text, pop);
                let keys = "Enter picks · Esc closes";
                let kw = self.fonts.small.width(keys);
                self.canvas.text(&mut self.fonts.small, keys, (pop.x + pop.w - pad - kw) as f32, mid_y, c.dim, pop);
            }
        }

        st.hits = hits;
        self.settings = Some(st);
        self.damage.push(area);
        if again {
            self.full = true;
            self.redraw();
        }
        // In from the right, fading (appear.rs).
        self.appear_float("settings", area, 12, 0);
    }

    /// The screen's height to its width.
    fn screen_shape(&self) -> f32 {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(m) = self.window.as_ref().and_then(|w| w.current_monitor()) {
            let s = m.size();
            if s.width > 0 && s.height > 0 {
                return s.height as f32 / s.width as f32;
            }
        }
        9.0 / 16.0
    }
}

/// A workspace, as its row says it.
struct WsRow {
    name: String,
    mark: char,
    color: u32,
    accent: Option<String>,
    theme: Option<String>,
    /// Its folder, on this machine.
    dir: Option<std::path::PathBuf>,
}

/// What is looked for, from every page, each under its page's name and
/// changed right there.
fn find_in_all(p: &mut Page, lines: &[Line], ws: &[WsRow], projects: &[super::projects::ProjectRow], machines: &[super::machines::MachineRow]) {
    let q = p.q.clone();
    let start = p.y;
    for (page, title) in SECTIONS.iter().enumerate() {
        let mut headed = false;
        let mut head = |p: &mut Page| {
            if !headed {
                headed = true;
                if p.y == start {
                    p.y -= p.px(14.0);
                }
                p.group(title);
            }
        };
        for l in lines.iter().filter(|l| l.page == page) {
            let more = [l.also, l.group, title];
            if l.parts.is_empty() {
                let name = if l.find.is_empty() { l.name } else { l.find };
                if found(&q, name, &more) {
                    head(p);
                    p.line(name, false, &l.left, &l.ctls, l.reset);
                }
            }
            for (name, ctl, reset) in &l.parts {
                if found(&q, name, &more) {
                    head(p);
                    p.line(name, false, &[], std::slice::from_ref(ctl), *reset);
                }
            }
        }
        if page == WORKSPACES {
            for (i, w) in ws.iter().enumerate().filter(|(_, w)| found(&q, &w.name, &[])) {
                head(p);
                p.entry(w.mark, w.color, &w.name, w.theme.as_deref().unwrap_or(""), false, Hit::Ws(i));
            }
            for (i, r) in projects.iter().enumerate().filter(|(_, r)| found(&q, &r.project.name, &["project"])) {
                head(p);
                let ink = if r.project.colored { r.project.color } else { p.c.dim };
                p.entry(r.project.icon, ink, &r.project.name, "Project", false, Hit::Project(i));
            }
        }
        if page == MACHINES {
            for m in machines.iter().skip(1).filter(|m| found(&q, &m.name, &[&m.host])) {
                head(p);
                let ink = p.c.dim;
                p.entry(icons::MONITOR, ink, &m.name, &m.counts, false, Hit::Section(MACHINES));
            }
        }
        if page == SHORTCUTS {
            for (i, Shortcut(group, short, keys, full)) in SHORTCUTS_LIST.iter().enumerate() {
                // Away from its group, by the name it has in full.
                let name = full.split([';', ':']).next().unwrap_or(short);
                if found(&q, name, &[group, short, keys, full, title]) {
                    head(p);
                    let r = Rect { x: p.x, y: p.y, w: p.right - p.x, h: p.row_h };
                    p.hits.push((r, Hit::Shortcut(i)));
                    p.line(name, false, &[], &[Ctl::Text(keys.to_string())], None);
                }
            }
        }
    }
    if p.y == start {
        let ink = p.c.dim;
        p.mid_text("No results", p.x, p.y + p.row_h / 2, ink);
        p.y += p.row_h;
    }
}

/// Appearance's first thing: a few lines of a terminal, as it looks now.
fn sample(p: &mut Page, t: &crate::theme::Theme) {
    let (px12, px16) = (p.px(12.0), p.px(16.0));
    let ch = p.f.cell_h;
    p.y += p.px(6.0);
    let r = Rect { x: p.x, y: p.y, w: p.right - p.x, h: 3 * ch + 2 * px12 };
    p.cv.round_fill(r, p.px(8.0), t.bg, 255);
    p.cv.ring(r, p.px(8.0), 1, mix(p.c.panel, p.c.edge, 200));
    let a = t.ansi;
    let rows: [&[(&str, u32, u8)]; 3] = [
        &[("~/scripts/jot", a[4], 1), (" ", t.fg, 0), ("main", a[5], 0), (" $ cargo test --release", t.fg, 0)],
        &[("test result: ", t.fg, 0), ("ok", a[2], 1), (". 209 passed; 0 failed", t.fg, 0)],
        &[("~/scripts/jot", a[4], 1), (" ", t.fg, 0), ("main", a[5], 0), (" $ rg ", t.fg, 0), ("\"a != b => c\"", a[3], 0), (" src", t.fg, 0)],
    ];
    let clip = Rect { w: r.w - px16, ..r };
    for (i, row) in rows.iter().enumerate() {
        p.code(row, r.x + px16, r.y + px12 + i as i32 * ch, clip);
    }
    p.y = r.y + r.h + p.px(6.0);
}

/// The workspaces: a row each, its mark and name and only what was changed;
/// one opened where it is, to change.
fn workspaces(p: &mut Page, st: &Settings, rows: &[WsRow], keeps: &[crate::keep::Keep]) {
    p.group("Workspaces");
    for (i, w) in rows.iter().enumerate() {
        let open = st.ws == Some(i);
        if open {
            p.opened(4 + w.dir.is_some() as i32);
        }
        p.entry(w.mark, w.color, &w.name, if open { "" } else { w.theme.as_deref().unwrap_or("") }, open, Hit::Ws(i));
        if !open {
            continue;
        }
        let (x, mid) = p.inner("Name");
        let r = Rect { x, y: mid - p.ctl_h / 2, w: p.px(220.0), h: p.ctl_h };
        let typed = st.renaming.as_ref().filter(|(wi, _)| *wi == i).map(|(_, f)| f);
        p.field(r, &w.name, typed, "", true, Hit::WsName(i));
        // Its own, as given it, then the accents, then any other as hex.
        let (x, mid) = p.inner("Color");
        let auto = Hit::WsAccent(i, usize::MAX);
        let r = Rect { x, y: mid - p.ctl_h / 2, w: p.f.ui.width("Auto") + p.px(20.0), h: p.ctl_h };
        if w.accent.is_none() || p.hover == Some(auto) {
            p.cv.round_fill(r, p.px(6.0), p.c.hover, 255);
        }
        let ink = if w.accent.is_none() { p.c.text } else { p.c.dim };
        p.label("Auto", r, ink);
        p.hits.push((r, auto));
        let hex_w = p.px(80.0);
        let from = r.x + r.w + p.px(12.0);
        let colors: Vec<u32> = ACCENTS.iter().map(|a| a.1).collect();
        let n = colors.len() as i32;
        let gap = ((p.right - hex_w - p.px(12.0) - from - n * p.px(16.0)) / (n - 1)).clamp(1, p.px(7.0));
        let at = w.accent.as_deref().and_then(|a| ACCENTS.iter().position(|(name, _)| name.eq_ignore_ascii_case(a)));
        p.dots(&colors, at, from, mid, gap, |c| Hit::WsAccent(i, c));
        let own = w.accent.as_deref().filter(|a| a.starts_with('#')).unwrap_or("");
        let ok = st.hex.as_ref().is_none_or(|f| f.text.is_empty() || hex_color(&f.string()).is_some());
        p.field(Rect { x: p.right - hex_w, y: mid - p.ctl_h / 2, w: hex_w, h: p.ctl_h }, own, st.hex.as_ref(), "Hex", ok, Hit::WsHex(i));
        if let Some(dir) = &w.dir {
            let (x, mid) = p.inner("Always open");
            let keep = keeps.iter().find(|k| k.dir() == *dir).cloned().unwrap_or_default();
            let mut at = x;
            for (n, (name, on)) in keep.choices().into_iter().enumerate() {
                let w = p.agent_w(&name);
                p.ctl(&Ctl::Agent(icons::program_mark(&name).unwrap_or(icons::TERMINAL), name, on.is_some(), Hit::WsAgent(i, n)), at + w, mid);
                at += w + p.px(4.0);
            }
            let (pad, y, dim, view) = (p.px(8.0), mid - p.sh / 2, p.c.dim, p.view);
            let room = p.right - at - pad;
            p.cv.text_fit(&mut p.f.small, &persist::shorten(dir), at + pad, y, room, dim, view);
        }
        let (x, mid) = p.inner("Theme");
        let name = w.theme.clone().unwrap_or_else(|| "Default".into());
        let w = p.f.ui.width(&name) + p.px(34.0);
        p.ctl(&Ctl::Choice(name, Hit::WsTheme(i)), x + w, mid);
        if rows.len() > 1 {
            p.ctl(&Ctl::Button("Close workspace", Hit::WsClose(i)), p.right, mid);
        }
        p.y += p.px(8.0);
    }
}

/// The projects always open, then the agents running.
fn sessions(p: &mut Page, st: &Settings, keeps: &[crate::keep::Keep]) {
    let mark = |program: &str| icons::program_mark(program).unwrap_or(icons::TERMINAL);
    p.group("Always open");
    for (i, k) in keeps.iter().enumerate() {
        let dir = k.dir();
        let state: Vec<(&str, Option<bool>)> = k.agents.iter().map(|a| (crate::keep::name_of(a), crate::keep::running(&dir, a, &st.live))).collect();
        let named = |what: Option<bool>| state.iter().filter(|s| s.1 == what).map(|s| s.0).collect::<Vec<_>>();
        // One thing said for all, or of which.
        let says: Vec<String> = [(Some(true), "Running", "running"), (Some(false), "Running outside jot", "outside jot"), (None, "Not running", "not running")]
            .into_iter()
            .filter_map(|(what, all, some)| match named(what) {
                n if n.is_empty() => None,
                n if n.len() == state.len() => Some(all.to_string()),
                n => Some(format!("{} {some}", n.join(", "))),
            })
            .collect();
        let says = if state.is_empty() { vec!["Shell".to_string()] } else { says };
        let mut ctls = Vec::new();
        if !named(None).is_empty() && !crate::quake_mode() {
            ctls.push(Ctl::Button("Open", Hit::KeepOpen(i)));
        }
        for (n, (name, on)) in k.choices().into_iter().enumerate() {
            ctls.push(Ctl::Agent(mark(&name), name, on.is_some(), Hit::KeepAgent(i, n)));
        }
        ctls.push(Ctl::Icon(icons::CLOSE, Hit::KeepRemove(i)));
        p.marked(icons::FOLDER, &k.folder, &[Left::Text(says.join(" · "))], &ctls);
    }
    p.add("Add workspace", "", None, Hit::KeepAdd);
    if st.live.is_empty() {
        return;
    }
    p.group("Running now");
    for (i, l) in st.live.iter().enumerate() {
        let kept = keeps.iter().any(|k| k.dir() == l.dir && k.agents.iter().any(|a| crate::keep::name_of(a) == l.program));
        let mut ctls = Vec::new();
        if !l.in_jot {
            ctls.push(Ctl::Text("Outside jot".into()));
        }
        ctls.push(if kept { Ctl::Text("Always open".into()) } else { Ctl::Button("Keep open", Hit::KeepLive(i)) });
        p.marked(mark(&l.program), &persist::shorten(&l.dir), &[Left::Text(l.name.clone())], &ctls);
    }
}

/// The projects, the same way.
fn project_list(p: &mut Page, st: &Settings, rows: &[super::projects::ProjectRow]) {
    p.group("Projects");
    for (i, row) in rows.iter().enumerate() {
        let open = st.project.as_ref() == Some(&row.project.name);
        if open {
            p.opened(6 + (row.configured.len() + row.folders.len() + row.by_hand.len()) as i32);
        }
        let detail = match (row.configured.len() + row.folders.len(), row.by_hand.len()) {
            (1, _) => row.configured.first().or(row.folders.first()).cloned().unwrap_or_default(),
            (0, 0) => String::new(),
            (0, 1) => "1 terminal".into(),
            (0, n) => format!("{n} terminals"),
            (n, _) => format!("{n} folders"),
        };
        let ink = if row.project.colored { row.project.color } else { p.c.dim };
        p.entry(row.project.icon, ink, &row.project.name, if open { "" } else { &detail }, open, Hit::Project(i));
        if !open {
            continue;
        }
        let (mut x, mid) = p.inner("Icon");
        let cell = p.px(28.0);
        for (k, glyph) in icons::PROJECT.iter().enumerate() {
            let r = Rect { x, y: mid - cell / 2, w: cell, h: cell };
            let picked = *glyph == row.project.icon;
            if picked || p.hover == Some(Hit::ProjIcon(k)) {
                p.cv.round_fill(r, p.px(6.0), p.c.hover, 255);
            }
            let ink = if picked { p.c.text } else { p.c.dim };
            p.icon(*glyph, r, p.px(16.0), ink);
            p.hits.push((r, Hit::ProjIcon(k)));
            x += cell + p.px(2.0);
        }
        let (x, mid) = p.inner("Color");
        let colors: Vec<u32> = super::projects::COLORS.iter().map(|c| c.0).collect();
        let at = colors.iter().position(|c| row.project.colored && *c == row.project.color);
        p.dots(&colors, at, x + p.px(3.0), mid, p.px(7.0), Hit::ProjColor);
        let (x, mid) = p.inner("Theme");
        let name = row.look.theme.clone().unwrap_or_else(|| "Default".into());
        let w = p.f.ui.width(&name) + p.px(34.0);
        p.ctl(&Ctl::Choice(name, Hit::ProjThemeOpen), x + w, mid);
        let (x, mid) = p.inner("Tint");
        let tint = row.look.tint.map_or("Off".to_string(), |t| format!("{t}%"));
        p.ctl(&Ctl::Step(Key::ProjTint, tint), x + 2 * p.px(24.0) + p.px(38.0), mid);
        // Its folders: the ones given it, and the repositories its terminals
        // are in.
        let mut label = "Folders";
        for (k, f) in row.configured.iter().enumerate() {
            let (x, mid) = p.inner(std::mem::take(&mut label));
            let ink = p.c.text;
            let end = p.mid_text(f, x, mid, ink);
            p.icon_button(end + p.px(4.0), mid, icons::CLOSE, Hit::FolderRemove(k));
        }
        for f in &row.folders {
            let (x, mid) = p.inner(std::mem::take(&mut label));
            let ink = p.c.text;
            p.mid_text(f, x, mid, ink);
        }
        let (x, mid) = p.inner(label);
        let typing = st.adding.as_ref().filter(|a| a.0).map(|a| &a.1);
        match typing {
            Some(f) => {
                let r = Rect { x, y: mid - p.ctl_h / 2, w: p.right - x, h: p.ctl_h };
                p.field(r, "", Some(f), "~/path/to/folder", true, Hit::FolderAdd);
            }
            None => {
                p.button(x, mid, "Add folder", Hit::FolderAdd);
            }
        }
        // The terminals put in it by hand.
        let mut label = "Terminals";
        for (sid, name) in &row.by_hand {
            let (x, mid) = p.inner(std::mem::take(&mut label));
            let ink = p.c.text;
            let room = p.right - x - p.px(40.0);
            let end = p.cv.text_fit(&mut p.f.ui, name, x, mid - p.uh / 2, room, ink, p.view);
            p.icon_button(end + p.px(4.0), mid, icons::CLOSE, Hit::SetBack(*sid));
        }
        p.y += p.px(8.0);
    }
    let typing = st.adding.as_ref().filter(|a| !a.0).map(|a| &a.1);
    p.add("Add project", "Name", typing, Hit::ProjNew);
}

/// The other machines: one that works a quiet line; one that does not says
/// why, with the button that helps. One edited, or tested, where it is.
fn machine_list(p: &mut Page, st: &Settings, rows: &[super::machines::MachineRow], tests: &HashMap<String, Vec<super::machines::Step>>, free: &[String]) {
    p.group("Remote machines");
    for (i, m) in rows.iter().enumerate().skip(1) {
        p.rule();
        let editing = st.medit.as_ref().filter(|e| !e.was.is_empty() && e.was == m.host);
        if editing.is_some() {
            p.opened(9);
        }
        // A row as Workspaces has one (an accordion): the machine's badge as
        // its panes show it, in its color (the one being picked, while it is
        // open), what is said of it, ⋮, and the chevron; a click on it opens
        // it in place, or closes it.
        let mid = p.y + p.row_h / 2;
        let row_r = Rect { x: p.x - p.px(12.0), y: p.y + 1, w: p.right - p.x + p.px(24.0), h: p.row_h - 3 };
        let open_hit = Hit::MachineEdit(i);
        if p.hover == Some(open_hit) && editing.is_none() {
            p.cv.round_fill(row_r, p.px(7.0), p.c.field, 255);
        }
        p.hits.push((row_r, open_hit));
        let shown = editing.map(|e| e.name.string()).filter(|n| !n.trim().is_empty()).unwrap_or_else(|| m.name.clone());
        // (Open: the color and icon being picked; Auto's by its name; a
        // color outside the eight as Auto.)
        let (color, mark) = match editing {
            Some(e) => (
                match e.color.as_deref().filter(|c| crate::theme::MACHINE_COLORS.iter().any(|n| n.eq_ignore_ascii_case(c.trim()))) {
                    Some(c) => crate::theme::accent(c),
                    None => crate::theme::machine_tint(m.host.rsplit('@').next().unwrap_or(&m.host)),
                },
                e.icon.as_deref().and_then(super::machines::solar_icon).unwrap_or(icons::PROJECT[2]),
            ),
            None => (m.color, m.mark),
        };
        let end = p.machine_badge(p.x, mid, &shown, color, mark) + p.px(12.0);
        let ci = p.px(12.0);
        let chev = Rect { x: p.right - ci, y: mid - ci / 2, w: ci, h: ci };
        p.icon(if editing.is_some() { icons::CHEVRON_DOWN } else { icons::CHEVRON_RIGHT }, chev, ci, p.c.dim);
        // (No ⋮: a click on the row opens it; Test, Open in config.toml and
        // Remove are by its Save.)
        let mut right = chev.x - p.px(4.0);
        match &m.why {
            Some(why) => {
                let x = p.small(super::machines::reason(why), end, mid, RED);
                p.hits.push((Rect { x: end, y: p.y, w: x - end, h: p.row_h }, Hit::MachineWhy(i)));
                if let Some(k) = m.k {
                    right = p.ctl(&Ctl::Button("Retry", Hit::MachineReconnect(k)), right - p.px(4.0), mid);
                }
            }
            None => {
                let said = if m.state == "Connected" { &m.counts } else { &m.state };
                right = p.ctl(&Ctl::Text(said.clone()), right - p.px(4.0), mid);
            }
        }
        let _ = right;
        p.y += p.row_h;
        if let Some(e) = editing {
            let w = p.px(280.0);
            for (k, label, field, hint) in [(1, "Name", &e.name, ""), (2, "Host", &e.host, "user@host"), (3, "Downloads", &e.downloads, "~/Downloads"), (4, "Drop folder", &e.drop_folder, crate::persist::DROP_FOLDER)] {
                let (x, mid) = p.inner(label);
                let r = Rect { x, y: mid - p.ctl_h / 2, w, h: p.ctl_h };
                let typed = (e.focus == k).then_some(field);
                p.field(r, &field.string(), typed, hint, true, Hit::EditField(k));
            }
            // Its badge's color: by its name (Auto), or one of the accents.
            if !e.was.is_empty() {
                let (x, mid) = p.inner("Color");
                let auto = Hit::MachineColor(usize::MAX);
                let r = Rect { x, y: mid - p.ctl_h / 2, w: p.f.ui.width("Auto") + p.px(20.0), h: p.ctl_h };
                if e.color.is_none() || p.hover == Some(auto) {
                    p.cv.round_fill(r, p.px(6.0), p.c.hover, 255);
                }
                let ink = if e.color.is_none() { p.c.text } else { p.c.dim };
                p.label("Auto", r, ink);
                p.hits.push((r, auto));
                // The eight that read as no state (theme::MACHINE_COLORS).
                let from = r.x + r.w + p.px(12.0);
                let colors: Vec<u32> = crate::theme::MACHINE_COLORS.iter().map(|n| crate::theme::accent(n)).collect();
                let n = colors.len() as i32;
                let gap = ((p.right - from - n * p.px(16.0)) / (n - 1)).clamp(1, p.px(7.0));
                let at = e.color.as_deref().and_then(|a| crate::theme::MACHINE_COLORS.iter().position(|name| name.eq_ignore_ascii_case(a.trim())));
                p.dots(&colors, at, from, mid, gap, Hit::MachineColor);
                // Its mark: ten likely ones, then More…, every Solar icon.
                let (x, mid) = p.inner("Icon");
                let t = p.px(26.0);
                let now = e.icon.clone().unwrap_or_else(|| "server".into());
                let mut tx = x;
                for (j, name) in super::machines::COMMON_ICONS.iter().enumerate() {
                    let Some(glyph) = super::machines::solar_icon(name) else { continue };
                    let r = Rect { x: tx, y: mid - t / 2, w: t, h: t };
                    let on = now == *name;
                    let lit = p.hover == Some(Hit::MachineIcon(j));
                    p.cv.round_fill(r, p.px(6.0), if on { mix(color, 0x000000, 97) } else if lit { p.c.hover } else { p.c.field }, 255);
                    if on {
                        p.cv.ring(r, p.px(6.0), p.px(1.5).max(1), p.c.text);
                    }
                    let ink = if on { mix(color, 0xFFFFFF, 140) } else { p.c.dim };
                    p.icon(glyph, Rect { x: r.x + (t - p.px(15.0)) / 2, y: r.y + (t - p.px(15.0)) / 2, w: p.px(15.0), h: p.px(15.0) }, p.px(15.0), ink);
                    p.hits.push((r, Hit::MachineIcon(j)));
                    tx += t + p.px(6.0);
                }
                // One picked from More…: its own tile, after the ten.
                if !super::machines::COMMON_ICONS.contains(&now.as_str()) {
                    if let Some(glyph) = super::machines::solar_icon(&now) {
                        let r = Rect { x: tx, y: mid - t / 2, w: t, h: t };
                        p.cv.round_fill(r, p.px(6.0), mix(color, 0x000000, 97), 255);
                        p.cv.ring(r, p.px(6.0), p.px(1.5).max(1), p.c.text);
                        p.icon(glyph, Rect { x: r.x + (t - p.px(15.0)) / 2, y: r.y + (t - p.px(15.0)) / 2, w: p.px(15.0), h: p.px(15.0) }, p.px(15.0), mix(color, 0xFFFFFF, 140));
                        tx += t + p.px(6.0);
                    }
                }
                p.button(tx + p.px(2.0), mid, "More…", Hit::MachineIcons);
            }
            let (x, mid) = p.inner("Connect");
            let names = ["At startup", "On first use"];
            let w = names.iter().map(|n| p.f.ui.width(n) + p.px(20.0)).sum::<i32>() + 3 * p.px(2.0);
            p.seg(&names, if e.start { 0 } else { 1 }, x + w, mid, |i| Hit::EditStart(i == 0));
            let (x, mid) = p.inner("");
            let r = p.button(x, mid, "Save", Hit::EditSave);
            let r = p.button(r.x + r.w + p.px(8.0), mid, "Cancel", Hit::EditCancel);
            // What its ⋮ held, by them.
            let mut bx = r.x + r.w + p.px(24.0);
            for (a, label) in ["Test", "Open in config.toml", "Remove"].iter().enumerate() {
                let b = p.button(bx, mid, label, Hit::MachineAct(a as u8));
                bx = b.x + b.w + p.px(8.0);
            }
            p.y += p.px(8.0);
        }
        if let Some(steps) = tests.get(&m.host) {
            test_steps(p, i, steps);
        }
    }
    // Another, typed, or one ~/.ssh/config names.
    p.add("Add machine", "user@host", st.madd.as_ref(), Hit::MachineAddField);
    if !free.is_empty() {
        let mut x = p.x;
        let (h, pad) = (p.sh + p.px(8.0), p.px(9.0));
        for (i, host) in free.iter().enumerate() {
            let w = p.f.small.width(host) + 2 * pad;
            if x + w > p.right {
                break;
            }
            let r = Rect { x, y: p.y, w, h };
            p.ground(r, Hit::MachineSuggest(i));
            let ink = p.c.text;
            p.small(host, x + pad, r.y + h / 2, ink);
            p.hits.push((r, Hit::MachineSuggest(i)));
            x += w + p.px(6.0);
        }
        p.y += h + p.px(6.0);
    }
}

/// A machine's test, a step a line as it goes: what it found; what failed in
/// words, and a button for what can be fixed from here.
fn test_steps(p: &mut Page, i: usize, steps: &[super::machines::Step]) {
    let line_h = p.sh + p.px(7.0);
    let x = p.x + p.px(30.0);
    let said_x = x + p.px(76.0);
    let room = p.right - said_x;
    p.y += p.px(8.0);
    for s in steps {
        let mid = p.y + p.sh / 2;
        let m = p.px(12.0);
        let ink = p.c.text;
        match s.ok {
            Some(ok) => {
                let color = if ok { p.c.dim } else { RED };
                p.icon(if ok { icons::CHECK } else { icons::DANGER }, Rect { x, y: mid - m / 2, w: m, h: m }, m, color);
            }
            None => {
                let ink = p.c.dim;
                p.small("…", x, mid, ink);
            }
        }
        p.small(s.name, x + p.px(20.0), mid, ink);
        let dim = p.c.dim;
        match s.ok {
            Some(false) => {
                for (n, l) in wrap(p, &s.said, room).iter().enumerate() {
                    p.small(l, said_x, p.y + p.sh / 2, if n == 0 { ink } else { dim });
                    p.y += line_h;
                }
                if let Some(super::machines::Fix::Run(label, _)) = &s.fix {
                    let mid = p.y + p.px(2.0) + p.ctl_h / 2;
                    p.button(said_x, mid, label, Hit::MachineFix(i));
                    p.y += p.ctl_h + p.px(10.0);
                }
            }
            Some(true) => {
                p.small(&s.said, said_x, mid, dim);
                p.y += line_h;
            }
            None => {
                p.small("Testing…", said_x, mid, dim);
                p.y += line_h;
            }
        }
    }
    p.y += p.px(6.0);
}

/// Words broken into lines no wider than `room`.
fn wrap(p: &mut Page, text: &str, room: i32) -> Vec<String> {
    let mut out = Vec::new();
    for para in text.lines() {
        let mut line = String::new();
        for word in para.split(' ') {
            let tried = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
            if p.f.small.width(&tried) > room && !line.is_empty() {
                out.push(std::mem::replace(&mut line, word.to_string()));
            } else {
                line = tried;
            }
        }
        out.push(line);
    }
    out
}

/// Where the quake window goes, on a picture of the screen: its edges dragged
/// for its size. The picture's place, for the dragging.
fn quake_screen(p: &mut Page, shape: f32, (rect, align, bottom, changed): &([f32; 4], String, bool, bool)) -> Rect {
    let room = p.right - p.x;
    let mut w = p.px(448.0).min(room);
    let mut h = (w as f32 * shape) as i32;
    if h > p.px(252.0) {
        h = p.px(252.0);
        w = (h as f32 / shape) as i32;
    }
    p.y += p.px(16.0);
    let screen = Rect { x: p.x + (room - w) / 2, y: p.y, w, h };
    p.cv.round_fill(screen, p.px(8.0), mix(p.c.panel, p.c.side, 200), 255);
    let part = |v: f32, len: i32| (v * len as f32).round() as i32;
    let win = Rect { x: screen.x + part(rect[0], w), y: screen.y + part(rect[1], h), w: part(rect[2], w), h: part(rect[3], h) };
    let inner = Rect { x: win.x + 1, y: win.y + 1, w: win.w - 2, h: win.h - 2 };
    p.cv.round_fill(inner, p.px(6.0), p.c.hover, 255);
    p.cv.ring(inner, p.px(6.0), 1, p.c.faint);
    p.cv.ring(screen, p.px(8.0), 1, p.c.edge);
    let words = format!("{:.0} × {:.0}%", rect[2] * 100.0, rect[3] * 100.0);
    let tw = p.f.small.width(&words);
    let ink = p.c.text;
    p.small(&words, win.x + (win.w - tw) / 2, win.y + win.h / 2, ink);
    // A grip on each edge it can be dragged by.
    let (long, thick, reach) = (p.px(24.0), p.px(5.0), p.px(9.0));
    let grip = |p: &mut Page, width: bool, at: i32| {
        let hit = Hit::QuakeEdge(width);
        let r = if width { Rect { x: at - thick / 2, y: win.y + (win.h - long) / 2, w: thick, h: long } } else { Rect { x: win.x + (win.w - long) / 2, y: at - thick / 2, w: long, h: thick } };
        let color = if p.hover == Some(hit) { p.c.text } else { mix(p.c.panel, p.c.text, 190) };
        p.cv.round_fill(r, thick / 2, color, 255);
        p.hits.push((if width { Rect { x: at - reach, y: win.y, w: 2 * reach, h: win.h } } else { Rect { x: win.x, y: at - reach, w: win.w, h: 2 * reach } }, hit));
    };
    if align != "right" {
        grip(p, true, win.x + win.w);
    }
    if align != "left" {
        grip(p, true, win.x);
    }
    grip(p, false, if *bottom { win.y } else { win.y + win.h });
    if *changed {
        let b = p.px(22.0);
        let r = Rect { x: p.right - b, y: screen.y + screen.h - b, w: b, h: b };
        let ink = if p.hover == Some(Hit::QuakeSize) { p.c.text } else { p.c.dim };
        p.icon(icons::RESTART, r, p.px(14.0), ink);
        p.hits.push((r, Hit::QuakeSize));
    }
    p.y = screen.y + h + p.px(12.0);
    screen
}

/// The shortcuts' groups, a column each half.
const GROUPS: [&[&str]; 2] = [&["Panes", "Workspaces", "Terminals"], &["Search", "Commands", "Text", "Window"]];

/// The shortcuts by what they are about, in two columns where there is room;
/// resting on one says it in full.
fn shortcuts(p: &mut Page) {
    let (x, right, top) = (p.x, p.right, p.y - p.px(14.0));
    let row_h = (p.uh + p.px(10.0)).max(p.px(30.0));
    let gap = p.px(36.0);
    let two = right - x >= p.px(560.0);
    let all = GROUPS.concat();
    let columns: Vec<&[&str]> = if two { GROUPS.to_vec() } else { vec![&all] };
    let w = if two { (right - x - gap) / 2 } else { right - x };
    let mut end = top;
    for (k, groups) in columns.iter().enumerate() {
        (p.x, p.y) = (x + k as i32 * (w + gap), top);
        p.right = p.x + w;
        for group in groups.iter() {
            p.group(group);
            for (i, Shortcut(_, name, keys, _)) in SHORTCUTS_LIST.iter().enumerate().filter(|(_, s)| s.0 == *group) {
                p.rule();
                let mid = p.y + row_h / 2;
                let (ink, dim) = (p.c.text, p.c.dim);
                p.mid_text(name, p.x, mid, ink);
                let kw = p.f.small.width(keys);
                p.small(keys, p.right - kw, mid, dim);
                p.hits.push((Rect { x: p.x, y: p.y, w, h: row_h }, Hit::Shortcut(i)));
                p.y += row_h;
            }
        }
        end = end.max(p.y);
    }
    (p.x, p.right, p.y) = (x, right, end);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_setting_is_found_by_its_name_or_what_else_it_is_called() {
        assert!(found("size", "Terminal font size", &[]));
        assert!(found("font term", "Terminal font size", &[]));
        assert!(found("monitor", "Display", &["quake monitor screen", "", "Quake"]));
        assert!(!found("monitor size", "Display", &["quake monitor screen"]));
    }

    // Drawn by group: one in a group no column has would not be there.
    #[test]
    fn every_shortcut_has_its_group() {
        for s in SHORTCUTS_LIST {
            assert!(GROUPS.concat().contains(&s.0), "{}", s.1);
        }
    }
}
