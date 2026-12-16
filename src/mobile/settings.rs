//! The mobile client's settings: a page of their own, over everything,
//! in from the right as Android's are. The connection (where, how it is,
//! connect again), the text's size, the key row, the keyboard on a tap,
//! and what this is.

use super::*;
use crate::canvas::{icons, mix};

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum SetHit {
    Back,
    Reconnect,
    Smaller,
    Larger,
    KeyRow,
    TwoRows,
    KeyboardOnTap,
}

impl Mobile {
    pub(super) fn set_do(&mut self, h: SetHit) {
        match h {
            SetHit::Back => self.page.go(false),
            SetHit::Reconnect => {
                if let Some(c) = &self.client {
                    self.link = Link::Reaching;
                    c.try_now();
                } else {
                    self.connect();
                }
            }
            SetHit::Smaller | SetHit::Larger => self.text_size(if h == SetHit::Larger { 1 } else { -1 }),
            SetHit::KeyRow => {
                self.prefs.key_row = !self.prefs.key_row;
                self.prefs.save();
                self.fit();
            }
            SetHit::TwoRows => {
                self.prefs.two_rows = !self.prefs.two_rows;
                self.prefs.save();
                self.fit();
            }
            SetHit::KeyboardOnTap => {
                self.prefs.keyboard_on_tap = !self.prefs.keyboard_on_tap;
                self.prefs.save();
            }
        }
        self.dirty = true;
    }

    /// The terminal's text a step larger (1) or smaller (-1), kept.
    pub(super) fn text_size(&mut self, by: i32) {
        self.prefs.text_step = (self.prefs.text_step + by).clamp(-4, 10);
        self.prefs.save();
        self.tfont = Self::terminal_font(&self.config, self.scale, self.prefs.text_step);
        // Every terminal's grid in cells of the new size: the one shown is
        // fitted again.
        if let Some(t) = self.current.and_then(|c| self.terms.get_mut(&c)) {
            t.cols = 0;
        }
        self.fit();
    }

    pub(super) fn draw_settings(&mut self) {
        let p = self.page.shown();
        if p <= 0.001 {
            return;
        }
        let c = self.theme.chrome();
        let (w, h) = (self.canvas.width, self.canvas.height);
        let x = ((1.0 - p) * w as f32).round() as i32;
        let page = Rect { x, y: 0, w, h };
        let ground = self.theme.bg;
        self.canvas.round_fill(page, 0, ground, 255);
        self.hits.push((page, Hit::Panel));
        let scale = self.scale;
        let d = move |v: f32| dp(scale, v);
        // Its app bar: back, Settings.
        let top = self.top_inset();
        let bar_h = d(BAR);
        let b = d(48.0);
        let back = Rect { x: x + d(4.0), y: top + (bar_h - b) / 2, w: b, h: b };
        self.canvas.icon_in(icons::CHEVRON_LEFT, back, d(22.0), c.text);
        self.hits.push((back, Hit::Set(SetHit::Back)));
        let tty = top + (bar_h - self.ty.title.height) / 2;
        self.canvas.text(&mut self.ty.title, "Settings", (back.x + back.w + d(4.0)) as f32, tty, c.text, page);
        let mut y = top + bar_h + d(8.0);
        let card = mix(ground, c.text, 16);
        let row_h = d(60.0);
        let pad = d(16.0);
        let line = mix(card, c.text, 26);
        // A section: its name, then its rows on one card.
        let section = |me: &mut Mobile, name: &str, y: &mut i32, rows: &[(String, String, Option<SetHit>, Option<bool>)]| {
            me.canvas.text(&mut me.ty.label, &name.to_uppercase(), (x + pad + d(8.0)) as f32, *y + d(16.0), c.dim, page);
            *y += d(16.0) + me.ty.label.height + d(8.0);
            let r = Rect { x: x + pad, y: *y, w: w - 2 * pad, h: rows.len() as i32 * row_h };
            me.canvas.round_fill(r, d(16.0), card, 255);
            for (i, (title, value, hit, switch)) in rows.iter().enumerate() {
                let rr = Rect { x: r.x, y: r.y + i as i32 * row_h, w: r.w, h: row_h };
                if i > 0 {
                    me.canvas.fill(Rect { x: rr.x + d(16.0), y: rr.y, w: rr.w - d(32.0), h: 1 }, line);
                }
                let ty = rr.y + (row_h - me.ty.body.height) / 2;
                me.canvas.text(&mut me.ty.body, title, (rr.x + d(16.0)) as f32, ty, c.text, rr);
                match (hit, switch) {
                    (Some(SetHit::Smaller), _) => {
                        // A stepper: − the size +.
                        let bw = d(44.0);
                        let plus = Rect { x: rr.x + rr.w - d(8.0) - bw, y: rr.y + (row_h - bw) / 2, w: bw, h: bw };
                        let minus = Rect { x: plus.x - bw - d(48.0), ..plus };
                        me.canvas.round_fill(minus, bw / 2, mix(card, c.text, 30), 255);
                        me.canvas.round_fill(plus, bw / 2, mix(card, c.text, 30), 255);
                        me.canvas.icon_in(icons::MINUS, minus, d(18.0), c.text);
                        me.canvas.icon_in(icons::PLUS, plus, d(18.0), c.text);
                        let vw = me.ty.body.width(value);
                        me.canvas.text(&mut me.ty.body, value, (minus.x + minus.w + (plus.x - minus.x - minus.w - vw) / 2) as f32, ty, c.text, rr);
                        me.hits.push((minus, Hit::Set(SetHit::Smaller)));
                        me.hits.push((plus, Hit::Set(SetHit::Larger)));
                    }
                    (Some(hit), Some(on)) => {
                        // A switch, the whole row its to tap.
                        let (sw, sh) = (d(52.0), d(32.0));
                        let s = Rect { x: rr.x + rr.w - d(16.0) - sw, y: rr.y + (row_h - sh) / 2, w: sw, h: sh };
                        me.canvas.round_fill(s, sh / 2, if *on { c.text } else { mix(card, c.text, 40) }, 255);
                        let k = sh - d(8.0);
                        let kx = if *on { s.x + s.w - d(4.0) - k } else { s.x + d(4.0) };
                        me.canvas.round_fill(Rect { x: kx, y: s.y + d(4.0), w: k, h: k }, k / 2, if *on { ground } else { c.text }, 255);
                        me.hits.push((rr, Hit::Set(*hit)));
                    }
                    (hit, _) => {
                        let vw = me.ty.body.width(value);
                        let tone = if hit.is_some() { c.text } else { c.dim };
                        me.canvas.text(&mut me.ty.body, value, (rr.x + rr.w - d(16.0) - vw) as f32, ty, tone, rr);
                        if let Some(hit) = hit {
                            me.hits.push((rr, Hit::Set(*hit)));
                        }
                    }
                }
            }
            *y += r.h + d(8.0);
        };
        let status = match &self.link {
            Link::Up => "Connected".to_string(),
            Link::Reaching => "Connecting".to_string(),
            Link::Down(why) => why.clone(),
        };
        let machine = self.machine();
        section(self, "Connection", &mut y, &[("Machine".into(), machine, None, None), ("Status".into(), status, None, None), ("Connect again".into(), String::new(), Some(SetHit::Reconnect), None)]);
        let size = format!("{:+}", self.prefs.text_step).replace("+0", "0");
        let (keys, two, tap) = (self.prefs.key_row, self.prefs.two_rows, self.prefs.keyboard_on_tap);
        section(self, "Terminal", &mut y, &[("Text size".into(), size, Some(SetHit::Smaller), None), ("Key row".into(), String::new(), Some(SetHit::KeyRow), Some(keys)), ("Two rows".into(), String::new(), Some(SetHit::TwoRows), Some(two)), ("Keyboard on a tap".into(), String::new(), Some(SetHit::KeyboardOnTap), Some(tap))]);
        let version = crate::version();
        section(self, "About", &mut y, &[("jot".into(), version, None, None)]);
    }
}
