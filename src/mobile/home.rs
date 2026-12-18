//! The landing page's workspace chips and their sheet, and the machines
//! sheet, as the user picked them on the "jot: Android" canvas
//! (2026-12-16).
//!
//! Chips: each workspace's own mark in its color, by last use, never more
//! than two rows; the last says how many more ("+4 ⌄") and opens every
//! workspace two to a row. A chip narrows the list to its workspace; All
//! shows everything.
//!
//! Machines: status only, no workspaces: each machine's icon in its color,
//! how it is in words (connected, or why not), its terminals and agents
//! asking, when it was last reached; Retry on the one that failed.

use super::*;
use crate::canvas::{icons, mix};

const GREEN: u32 = 0x3DDC84;
const RED: u32 = 0xE5484D;

impl Mobile {
    /// The workspaces by last use: the one whose terminal was shown last
    /// first, those never shown after in the session's order.
    pub(super) fn ws_by_use(&self) -> Vec<usize> {
        let mut order: Vec<usize> = Vec::new();
        for id in &self.prefs.recent {
            if let Some(i) = self.workspaces.iter().position(|w| w.panes.contains(id)) {
                if !order.contains(&i) {
                    order.push(i);
                }
            }
        }
        let rest: Vec<usize> = (0..self.workspaces.len()).filter(|i| !order.contains(i)).collect();
        order.extend(rest);
        order
    }

    /// Layout-only height of the workspace chips under the bar (0: no workspaces),
    /// so `draw_home` avoids rendering the entire header and chips twice per frame.
    pub(super) fn home_chips_h(&mut self) -> i32 {
        if self.workspaces.is_empty() {
            return 0;
        }
        let s = self.scale;
        let w = self.canvas.width;
        let (px, gap, ch) = (dp(s, 16.0), dp(s, 6.0), dp(s, 34.0));
        let (mark, inner) = (dp(s, 15.0), dp(s, 12.0));
        let room = w - 2 * px;
        let all_w = self.ty.sub.width("All") + 2 * inner;
        let order = self.ws_by_use();
        let mut x = all_w + gap;
        let mut rows = 1i32;
        for wi in order {
            let cw = self.ty.sub.width(&self.workspaces[wi].name) + 2 * inner + mark + dp(s, 6.0);
            if x + cw > room {
                rows = 2;
                break;
            }
            x += cw + gap;
        }
        rows * (ch + gap) + dp(s, 4.0)
    }

    /// The chips under the bar at `y`; their height (0: no workspaces).
    pub(super) fn draw_chips(&mut self, y: i32) -> i32 {
        if self.workspaces.is_empty() {
            return 0;
        }
        let c = self.theme.chrome();
        let s = self.scale;
        let w = self.canvas.width;
        let (px, gap, ch) = (dp(s, 16.0), dp(s, 6.0), dp(s, 34.0));
        let (mark, inner) = (dp(s, 15.0), dp(s, 12.0));
        let sub_h = self.ty.sub.height;
        let width = |m: &mut Self, word: &str, with_mark: bool| m.ty.sub.width(word) + 2 * inner + if with_mark { mark + dp(s, 6.0) } else { 0 };
        let order = self.ws_by_use();
        let all_w = width(self, "All", false);
        let room = w - 2 * px;
        // As many as fit in two rows, leaving room for "+N ⌄" when some don't.
        let widths: Vec<i32> = order.iter().map(|i| { let n = self.workspaces[*i].name.clone(); width(self, &n, true) }).collect();
        let lay = |k: usize, more: Option<i32>| -> Option<Vec<(i32, i32)>> {
            let mut at = Vec::new();
            let (mut x, mut row) = (all_w + gap, 0);
            let items = widths[..k].iter().copied().chain(more);
            for cw in items {
                if x + cw > room {
                    row += 1;
                    x = 0;
                    if row > 1 {
                        return None;
                    }
                }
                at.push((x, row));
                x += cw + gap;
            }
            Some(at)
        };
        let n = order.len();
        let mut shown = n;
        let mut places = lay(n, None);
        while places.is_none() && shown > 0 {
            shown -= 1;
            let more_w = width(self, &format!("+{}", n - shown), true);
            places = lay(shown, Some(more_w));
        }
        let places = places.unwrap_or_default();
        let rows = places.iter().map(|p| p.1).max().unwrap_or(0) + 1;
        let ground = self.theme.bg;
        let chip = |m: &mut Self, r: Rect, lit: bool| {
            m.canvas.round_fill(r, r.h / 2, mix(ground, c.text, if lit { 52 } else { 20 }), 255);
        };
        // All.
        let all = Rect { x: px, y, w: all_w, h: ch };
        chip(self, all, self.ws_filter.is_none());
        self.canvas.text(&mut self.ty.sub, "All", (all.x + inner) as f32, all.y + (ch - sub_h) / 2, c.text, all);
        self.hits.push((all, Hit::Chip(None)));
        for (k, (x, row)) in places.iter().enumerate() {
            let r = Rect { x: px + x, y: y + row * (ch + gap), w: if k < shown { widths[k] } else { width(self, &format!("+{}", n - shown), true) }, h: ch };
            if k < shown {
                let wi = order[k];
                chip(self, r, self.ws_filter == Some(wi));
                let (m, tint, name) = (self.workspaces[wi].mark, self.workspaces[wi].tint, self.workspaces[wi].name.clone());
                self.glass(m, tint, Rect { x: r.x + inner, y: r.y + (ch - mark) / 2, w: mark, h: mark }, mark);
                self.canvas.text(&mut self.ty.sub, &name, (r.x + inner + mark + dp(s, 6.0)) as f32, r.y + (ch - sub_h) / 2, c.text, r);
                self.hits.push((r, Hit::Chip(Some(wi))));
            } else {
                let filtered_off = self.ws_filter.is_some_and(|f| !order[..shown].contains(&f));
                chip(self, r, filtered_off);
                // "+N", then Solar's chevron (the font has no ⌄: it drew a v).
                let word = format!("+{}", n - shown);
                let end = self.canvas.text(&mut self.ty.sub, &word, (r.x + inner) as f32, r.y + (ch - sub_h) / 2, c.text, r);
                let cb = Rect { x: end + dp(s, 4.0), y: r.y, w: mark, h: ch };
                self.canvas.icon_in(icons::CHEVRON_DOWN, cb, dp(s, 13.0), c.dim);
                self.hits.push((r, Hit::MoreWs));
            }
        }
        rows * (ch + gap) + dp(s, 4.0)
    }

    /// "+N ⌄": every workspace two to a row, as the desktop's machine panel
    /// has them: its mark, its name, its terminals.
    pub(super) fn draw_ws_sheet(&mut self, p: f32) {
        let c = self.theme.chrome();
        let s = self.scale;
        let (w, h) = (self.canvas.width, self.canvas.height);
        let n = self.workspaces.len() as i32;
        let cell_h = dp(s, 48.0);
        let rows = (n + 1) / 2;
        let sh = dp(s, 28.0) + self.ty.label.height + dp(s, 14.0) + rows * (cell_h + dp(s, 6.0)) + dp(s, 16.0) + self.bottom_inset();
        let y = h - (p * sh as f32).round() as i32;
        let ground = mix(self.theme.bg, c.text, 14);
        let panel = Rect { x: 0, y, w, h: sh + dp(s, 24.0) };
        self.canvas.round_fill(panel, dp(s, 24.0), ground, 255);
        self.hits.push((panel, Hit::Panel));
        let grab = Rect { x: (w - dp(s, 36.0)) / 2, y: y + dp(s, 10.0), w: dp(s, 36.0), h: dp(s, 4.0) };
        self.canvas.round_fill(grab, dp(s, 2.0), mix(ground, c.text, 70), 255);
        let head = format!("WORKSPACES · {}", self.machine().to_uppercase());
        self.canvas.text(&mut self.ty.label, &head, dp(s, 24.0) as f32, y + dp(s, 28.0), c.dim, panel);
        let top = y + dp(s, 28.0) + self.ty.label.height + dp(s, 14.0);
        let (px, gap) = (dp(s, 14.0), dp(s, 6.0));
        let cw = (w - 2 * px - gap) / 2;
        let (sub_h, body_h) = (self.ty.sub.height, self.ty.body.height);
        for k in 0..self.workspaces.len() {
            let (col, row) = ((k % 2) as i32, (k / 2) as i32);
            let r = Rect { x: px + col * (cw + gap), y: top + row * (cell_h + gap), w: cw, h: cell_h };
            // Lit: the list's filter on the list; in a terminal, its own.
            let lit = if self.home { self.ws_filter == Some(k) } else { self.current.is_some_and(|id| self.workspaces[k].panes.contains(&id)) };
            self.canvas.round_fill(r, dp(s, 12.0), mix(ground, c.text, if lit { 44 } else { 22 }), 255);
            let (m, tint, name) = (self.workspaces[k].mark, self.workspaces[k].tint, self.workspaces[k].name.clone());
            let count = self.workspaces[k].panes.iter().filter(|p| self.terms.contains_key(p)).count();
            let ms = dp(s, 18.0);
            self.glass(m, tint, Rect { x: r.x + dp(s, 12.0), y: r.y + (cell_h - ms) / 2, w: ms, h: ms }, ms);
            let tx = r.x + dp(s, 12.0) + ms + dp(s, 10.0);
            let count = if count > 0 { count.to_string() } else { String::new() };
            let cw_ = self.ty.sub.width(&count);
            self.canvas.text_fit(&mut self.ty.body, &name, tx, r.y + (cell_h - body_h) / 2, r.x + r.w - tx - cw_ - dp(s, 20.0), c.text, r);
            self.canvas.text(&mut self.ty.sub, &count, (r.x + r.w - dp(s, 12.0) - cw_) as f32, r.y + (cell_h - sub_h) / 2, c.dim, r);
            self.hits.push((r, Hit::Chip(Some(k))));
        }
    }

    /// A machine's color, as the desktop's badges: the one config.toml
    /// gives it, else one picked by its name.
    pub(super) fn machine_color(&self, name: &str) -> u32 {
        // As the desktop's host_color: the color the desktop's config gives
        // it (sent with the machine), only one of MACHINE_COLORS (one that
        // reads as a state is drawn as Auto), else one by its name.
        let given = self.prefs.looks.iter().find(|l| l.0 == name).map(|l| l.1.clone()).filter(|c| crate::theme::MACHINE_COLORS.iter().any(|m| m.eq_ignore_ascii_case(c.trim())));
        match given {
            Some(c) => crate::theme::accent(c.trim()),
            None => crate::theme::machine_tint(name),
        }
    }

    /// A machine's mark, as the desktop's host_mark: the icon its config
    /// gives it (any of Solar's bold set), else Solar's server.
    pub(super) fn machine_mark(&self, name: &str) -> char {
        self.prefs.looks.iter().find(|l| l.0 == name).and_then(|l| crate::app::solar_icon(&l.2)).unwrap_or(crate::canvas::icons::PROJECT[2])
    }

    /// What the phone saw of the machine shown, kept for when it is not:
    /// now, and its terminals.
    pub(super) fn note_seen(&mut self) {
        if self.link != Link::Up {
            return;
        }
        let name = self.machine();
        let n = self.terms.len() as u32;
        self.prefs.seen.retain(|s| s.0 != name);
        self.prefs.seen.push((name, crate::mux::now_ms(), n));
        self.prefs.save();
    }

    /// The machines sheet.
    pub(super) fn draw_machines(&mut self, p: f32) {
        let c = self.theme.chrome();
        let s = self.scale;
        let (w, h) = (self.canvas.width, self.canvas.height);
        let row_h = dp(s, 64.0);
        let machines = self.prefs.machines.clone();
        let shown = self.machine();
        // The machines, then Google (reaching them from anywhere).
        let n = machines.len().max(1) as i32 + 1;
        let sh = dp(s, 28.0) + self.ty.title.height + dp(s, 12.0) + n * row_h + dp(s, 16.0) + self.bottom_inset();
        let y = h - (p * sh as f32).round() as i32;
        let ground = mix(self.theme.bg, c.text, 14);
        let panel = Rect { x: 0, y, w, h: sh + dp(s, 24.0) };
        self.canvas.round_fill(panel, dp(s, 24.0), ground, 255);
        self.hits.push((panel, Hit::Panel));
        let grab = Rect { x: (w - dp(s, 36.0)) / 2, y: y + dp(s, 10.0), w: dp(s, 36.0), h: dp(s, 4.0) };
        self.canvas.round_fill(grab, dp(s, 2.0), mix(ground, c.text, 70), 255);
        self.canvas.text(&mut self.ty.title, "Machines", dp(s, 24.0) as f32, y + dp(s, 28.0), c.text, panel);
        let mut ry = y + dp(s, 28.0) + self.ty.title.height + dp(s, 12.0);
        if machines.is_empty() {
            let says = "Looking for machines on this network…";
            self.canvas.text_fit(&mut self.ty.sub, says, dp(s, 24.0), ry + dp(s, 8.0), w - dp(s, 48.0), c.dim, panel);
        }
        let (body_h, sub_h) = (self.ty.body.height, self.ty.sub.height);
        let asking = self.terms.values().filter(|t| t.waits.is_some()).count();
        for (i, (name, _)) in machines.iter().enumerate() {
            let r = Rect { x: dp(s, 10.0), y: ry, w: w - dp(s, 20.0), h: row_h - dp(s, 4.0) };
            let here = *name == shown;
            if here {
                self.canvas.round_fill(r, dp(s, 14.0), mix(ground, c.text, 26), 255);
            }
            let color = self.machine_color(name);
            let ib = Rect { x: r.x + dp(s, 10.0), y: r.y, w: dp(s, 28.0), h: r.h };
            let mark = self.machine_mark(name);
            self.canvas.icon_in(mark, ib, dp(s, 20.0), color);
            let tx = ib.x + ib.w + dp(s, 12.0);
            // How it is, in words; a color only where it means something.
            let (state, state_ink, rest): (String, u32, String) = if here {
                match &self.link {
                    Link::Up => {
                        let mut rest = format!(" · {} terminals", self.terms.len());
                        if asking > 0 {
                            rest.push_str(&format!(" · {asking} asking"));
                        }
                        ("Connected".into(), GREEN, rest)
                    }
                    Link::Reaching => ("Connecting…".into(), c.dim, String::new()),
                    Link::Down(why) => (why.clone(), RED, String::new()),
                }
            } else {
                match self.prefs.seen.iter().find(|s| s.0 == *name) {
                    Some((_, at, n)) => ("Last reached".into(), c.dim, format!(" {} · {n} terminals", ago(*at))),
                    None => ("Not reached from this phone yet".into(), c.dim, String::new()),
                }
            };
            let right_w = if here && matches!(self.link, Link::Down(_)) { dp(s, 76.0) } else { dp(s, 40.0) };
            let room = r.x + r.w - tx - right_w;
            let ty = r.y + (r.h - body_h - sub_h) / 2;
            self.canvas.text_fit(&mut self.ty.body, name, tx, ty, room, c.text, r);
            let used = self.canvas.text_fit(&mut self.ty.sub, &state, tx, ty + body_h, room, state_ink, r);
            if !rest.is_empty() {
                self.canvas.text_fit(&mut self.ty.sub, &rest, used, ty + body_h, (tx + room - used).max(0), c.dim, r);
            }
            if here && matches!(self.link, Link::Down(_)) {
                // Retry, at its end.
                let rw = self.ty.sub.width("Retry") + dp(s, 24.0);
                let b = Rect { x: r.x + r.w - dp(s, 10.0) - rw, y: r.y + (r.h - dp(s, 32.0)) / 2, w: rw, h: dp(s, 32.0) };
                self.canvas.round_fill(b, dp(s, 16.0), mix(ground, c.text, 34), 255);
                self.canvas.text(&mut self.ty.sub, "Retry", (b.x + dp(s, 12.0)) as f32, b.y + (b.h - sub_h) / 2, c.text, b);
                self.hits.push((b, Hit::Set(settings::SetHit::Reconnect)));
            } else if here {
                let cb = Rect { x: r.x + r.w - dp(s, 40.0), y: r.y, w: dp(s, 32.0), h: r.h };
                self.canvas.icon_in(icons::CHECK, cb, dp(s, 20.0), c.text);
            }
            self.hits.push((r, Hit::Machine(i)));
            ry += row_h;
        }
        if machines.is_empty() {
            ry += row_h;
        }
        // Google: who is signed in, or a way to; what it is doing now.
        let g = crate::reach::State::load().google;
        let r = Rect { x: dp(s, 10.0), y: ry, w: w - dp(s, 20.0), h: row_h - dp(s, 4.0) };
        let shield = crate::app::solar_icon("shield-check").unwrap_or(icons::INFO);
        let ib = Rect { x: r.x + dp(s, 10.0), y: r.y, w: dp(s, 28.0), h: r.h };
        self.canvas.icon_in(shield, ib, dp(s, 20.0), if g.is_some() { GREEN } else { c.dim });
        let tx = ib.x + ib.w + dp(s, 12.0);
        let (title, act) = match &g {
            Some(g) => (g.email.clone(), "Sign out"),
            None => ("Sign in with Google".to_string(), "Sign in"),
        };
        let under = if !self.reach_says.is_empty() && !self.reach_says.starts_with("Signed in as") {
            self.reach_says.clone()
        } else if g.is_some() {
            "Your machines, from anywhere".into()
        } else {
            "To reach your machines from anywhere".into()
        };
        let aw = self.ty.sub.width(act) + dp(s, 24.0);
        let room = r.x + r.w - tx - aw - dp(s, 16.0);
        let ty = r.y + (r.h - body_h - sub_h) / 2;
        self.canvas.text_fit(&mut self.ty.body, &title, tx, ty, room, c.text, r);
        self.canvas.text_fit(&mut self.ty.sub, &under, tx, ty + body_h, room, c.dim, r);
        let b = Rect { x: r.x + r.w - dp(s, 10.0) - aw, y: r.y + (r.h - dp(s, 32.0)) / 2, w: aw, h: dp(s, 32.0) };
        self.canvas.round_fill(b, dp(s, 16.0), mix(ground, c.text, 34), 255);
        self.canvas.text(&mut self.ty.sub, act, (b.x + dp(s, 12.0)) as f32, b.y + (b.h - sub_h) / 2, c.text, b);
        self.hits.push((r, Hit::Set(settings::SetHit::Google)));
    }
}

impl Mobile {
    /// The landing page's card for reaching machines, when none is reached
    /// (its height; none while connected or connecting).
    pub(super) fn reach_card_h(&self) -> Option<i32> {
        matches!(self.link, Link::Down(_)).then(|| dp(self.scale, 176.0))
    }

    /// Why no machine is reached, and the way to: Sign in with Google (or,
    /// signed in, Try again), what signing in is doing under it.
    pub(super) fn draw_reach_card(&mut self, r: Rect) {
        let c = self.theme.chrome();
        let s = self.scale;
        let ground = mix(self.theme.bg, c.text, 16);
        self.canvas.round_fill(r, dp(s, 18.0), ground, 255);
        self.hits.push((r, Hit::Panel));
        let g = crate::reach::State::load().google;
        let pad = dp(s, 18.0);
        let shield = crate::app::solar_icon("shield-check").unwrap_or(icons::INFO);
        let ib = Rect { x: r.x + pad, y: r.y + pad, w: dp(s, 26.0), h: dp(s, 26.0) };
        self.canvas.icon_in(shield, ib, dp(s, 24.0), if g.is_some() { GREEN } else { c.text });
        let tx = ib.x + ib.w + dp(s, 12.0);
        let room = r.x + r.w - pad - tx;
        let (body_h, sub_h) = (self.ty.body.height, self.ty.sub.height);
        let title = match &g {
            Some(g) => format!("Signed in as {}", g.email),
            None => "Reach your machines from anywhere".to_string(),
        };
        self.canvas.text_fit(&mut self.ty.body, &title, tx, ib.y + (ib.h - body_h) / 2, room, c.text, r);
        // Why not reached; what signing in is doing, when it is.
        let why = match &self.link {
            Link::Down(why) => why.clone(),
            _ => String::new(),
        };
        let busy = !self.reach_says.is_empty() && !self.reach_says.starts_with("Signed in as");
        // Only wanting a sign-in is not an error: said plainly, not in red.
        let machine = self.machine();
        let wants_sign_in = why.contains("Sign in with Google");
        let line1 = if busy {
            self.reach_says.clone()
        } else if wants_sign_in {
            format!("Away from {machine}'s network")
        } else {
            why.trim_start_matches(&format!("{machine}: ")).to_string()
        };
        let line2 = if g.is_none() { "Use the Google account your machines are linked to." } else { "This phone is let in by any machine linked to it." };
        let y1 = ib.y + ib.h + dp(s, 10.0);
        let ink = if busy || wants_sign_in { c.text } else { RED };
        self.canvas.text_fit(&mut self.ty.sub, &line1, r.x + pad, y1, r.w - 2 * pad, ink, r);
        self.canvas.text_fit(&mut self.ty.sub, line2, r.x + pad, y1 + sub_h + dp(s, 2.0), r.w - 2 * pad, c.dim, r);
        let bh = dp(s, 44.0);
        let b = Rect { x: r.x + pad, y: r.y + r.h - pad - bh, w: r.w - 2 * pad, h: bh };
        let (label, hit) = match &g {
            None => ("Sign in with Google", Hit::Set(settings::SetHit::Google)),
            Some(_) => ("Try again", Hit::Set(settings::SetHit::Reconnect)),
        };
        self.canvas.round_fill(b, bh / 2, mix(ground, c.text, 40), 255);
        let lw = self.ty.body.width(label);
        self.canvas.text(&mut self.ty.body, label, (b.x + (b.w - lw) / 2) as f32, b.y + (bh - body_h) / 2, c.text, b);
        self.hits.push((b, hit));
    }
}

/// How long ago `at` (ms), in a word or two.
fn ago(at: u64) -> String {
    let secs = crate::mux::now_ms().saturating_sub(at) / 1000;
    match secs {
        0..=59 => "just now".into(),
        60..=3599 => format!("{}m ago", secs / 60),
        3600..=86399 => format!("{}h ago", secs / 3600),
        _ => format!("{}d ago", secs / 86400),
    }
}

impl Mobile {
    /// The terminal header's strip of where it is (folder, machine): there
    /// over a terminal, not on the list.
    pub(super) fn strip_h(&self) -> i32 {
        if self.home || self.current.is_none() || self.link != Link::Up {
            0
        } else {
            dp(self.scale, 26.0)
        }
    }
}
