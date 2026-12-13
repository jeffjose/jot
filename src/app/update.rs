//! A newer jot installed (P2 on the "jot: pane header" canvas, "Where
//! restart goes"): the binary this window runs from is looked at every
//! few seconds; replaced (a build, an install) and settled, the title
//! bar's bell steps aside for "Restart to update", whose click is the
//! palette's Restart jot (`jot restart`): every window closed and
//! opened again as it was, the terminals running on. The quake window, with
//! no title bar, has it at the right of its own bar (R1 on the "jot: not
//! built yet" canvas).

use super::*;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

/// How often the binary is looked at, and how long a new one must stay
/// as it is before it is offered (not one half written).
const LOOK_EVERY: Duration = Duration::from_secs(5);
const SETTLED: Duration = Duration::from_secs(3);

/// The binary's file as last seen: which one (inode), how big, when made.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Seen {
    ino: u64,
    len: u64,
    mtime: i64,
}

#[derive(Default)]
pub struct Update {
    /// The binary's path, and the file as this window started from it.
    path: Option<PathBuf>,
    started: Option<Seen>,
    /// A different file there, and since when it has looked so.
    changed: Option<(Seen, Instant)>,
    looked: Option<Instant>,
    /// Settled: offered, with when it was made (seconds since the epoch).
    pub ready: Option<i64>,
    /// Clicked: the restart under way.
    pub restarting: bool,
    /// Since when: its icon spins meanwhile.
    pub restart_at: Option<Instant>,
    /// When this jot and the new one were made (seconds since the epoch),
    /// read as it is offered.
    pub made: Option<(i64, i64)>,
    /// The card under the pill: up, where, its Restart, that lit.
    pub card_up: bool,
    pub card: Option<Rect>,
    pub card_button: Option<Rect>,
    pub card_lit: bool,
}

fn seen(path: &Path) -> Option<Seen> {
    let m = std::fs::metadata(path).ok().filter(|m| m.is_file() && m.len() > 0)?;
    Some(Seen { ino: m.ino(), len: m.len(), mtime: m.mtime() })
}

impl App {
    /// Once in a while (about_to_wait): the binary looked at; a new one,
    /// settled, offered in the title bar.
    pub(super) fn update_tick(&mut self) {
        let u = &mut self.update;
        if u.ready.is_some() || u.looked.is_some_and(|t| t.elapsed() < LOOK_EVERY) {
            return;
        }
        u.looked = Some(Instant::now());
        if u.path.is_none() {
            let exe = std::env::current_exe().map(|e| PathBuf::from(e.to_string_lossy().trim_end_matches(" (deleted)"))).ok();
            u.started = exe.as_deref().and_then(seen);
            u.path = exe;
            return;
        }
        let Some(now) = u.path.as_deref().and_then(seen) else { return };
        if Some(now) == u.started {
            u.changed = None;
            return;
        }
        match u.changed {
            Some((was, since)) if was == now && since.elapsed() >= SETTLED => {
                crate::debuglog::log(format!("update: a newer jot at {}", u.path.as_ref().map(|p| p.display().to_string()).unwrap_or_default()));
                u.ready = Some(now.mtime);
                let ours = option_env!("JOT_COMMIT_TIME").and_then(|t| t.parse::<i64>().ok());
                let started = u.started.map_or(now.mtime, |s| s.mtime);
                let new = u.path.as_deref().map_or(now.mtime, |p| made_at(p, now.mtime, ours));
                u.made = Some((ours.unwrap_or(started), new));
                self.quake_dirty = true;
                self.redraw();
            }
            Some((was, _)) if was == now => {}
            _ => u.changed = Some((now, Instant::now())),
        }
    }

    /// The pill clicked: said so, and every window restarted as the jot
    /// installed now.
    pub(super) fn update_restart(&mut self) {
        self.update.restarting = true;
        self.update.restart_at = Some(Instant::now());
        // Its card goes: the pill alone says it, turning.
        self.update.card_up = false;
        self.update.card = None;
        self.update.card_button = None;
        self.full = true;
        self.redraw();
        self.restart_all();
    }
}

/// How old a jot is, in words: "4 minutes old", "5 hours old".
pub(super) fn age_words(secs: i64) -> String {
    let s = secs.max(0);
    let (n, unit) = match s {
        0..=59 => return "under a minute old".into(),
        60..=3599 => (s / 60, "minute"),
        3600..=86_399 => (s / 3600, "hour"),
        _ => (s / 86_400, "day"),
    };
    format!("{n} {unit}{} old", if n == 1 { "" } else { "s" })
}

/// When a jot was made: its commit's time (`jot --made-at`), else (one too
/// old to say, or of the same commit as this one) its file's.
fn made_at(path: &Path, mtime: i64, ours: Option<i64>) -> i64 {
    let said = std::process::Command::new(path).arg("--made-at").output().ok().and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse::<i64>().ok());
    match (said, ours) {
        (Some(t), Some(o)) if t > o => t,
        (Some(t), None) => t,
        _ => mtime,
    }
}

impl App {
    /// The pointer moved with the card up: its Restart lit under it. The
    /// card comes only with a click on the pill (no card on hover).
    /// True when the pointer is on the card (its arrow set: no text cursor
    /// from the terminal under it).
    pub(super) fn update_card_track(&mut self, x: i32, y: i32) -> bool {
        if self.update.ready.is_none() || !self.update.card_up {
            return false;
        }
        let lit = self.update.card_button.is_some_and(|b| b.contains(x, y));
        if lit != self.update.card_lit {
            self.update.card_lit = lit;
            self.full = true;
            self.redraw();
        }
        let on = self.update.card.is_some_and(|c| c.contains(x, y));
        if on {
            if let Some(w) = &self.window {
                w.set_cursor(CursorIcon::Default);
            }
        }
        on
    }

    /// The pill clicked: its card (U4: how old this jot is, how old the new
    /// one, Restart) up, or gone again.
    pub(super) fn update_card_toggle(&mut self) {
        self.update.card_up = !self.update.card_up;
        if !self.update.card_up {
            self.update.card = None;
            self.update.card_button = None;
        }
        self.full = true;
        self.redraw();
    }

    /// Where the pill is, and whether its card goes over it, not under: in
    /// the title bar, or on the quake window's bar (along its foot, unless it
    /// comes up from the screen's).
    fn update_pill(&self) -> Option<(Rect, bool)> {
        let title = self.title.hits.iter().find(|(_, h)| *h == super::titlebar::TitleHit::Update).map(|(r, _)| (*r, false));
        title.or_else(|| self.quake_hits.iter().find(|(_, h)| *h == super::quake::QuakeHit::Update).map(|(r, _)| (*r, !self.quake_bar_on_top())))
    }

    /// How wide the pill is with its `words` (none: its icon alone).
    pub(super) fn update_pill_w(&mut self, words: &str) -> i32 {
        let (pad, ih) = (self.px(10.0), self.px(16.0));
        if words.is_empty() { 2 * pad + ih } else { pad + ih + self.px(7.0) + self.fonts.ui.width(words) + self.px(11.0) }
    }

    /// The pill: "Restart to update", a quiet green. Clicked: still green,
    /// darker, its icon a turning arc until the window closes for the new jot.
    pub(super) fn draw_update_pill(&mut self, r: Rect, words: &str, lit: bool) {
        let c = self.cur_theme.chrome();
        let green = 0x46C27A;
        let ih = self.px(16.0);
        let (fill, ink) = if self.update.restarting { (mix(c.side, green, 28), mix(green, c.text, 90)) } else { (mix(c.side, green, if lit { 70 } else { 46 }), mix(green, c.text, 120)) };
        self.canvas.round_fill(r, self.px(6.0), fill, 255);
        let icon = Rect { x: r.x + self.px(10.0), y: r.y + (r.h - ih) / 2, w: ih, h: ih };
        match self.update.restart_at {
            Some(at) => self.draw_spinner(icon, at, ink),
            None => self.canvas.icon_in(crate::canvas::icons::RESTART, icon, ih, ink),
        }
        let (x, y) = (icon.x + ih + self.px(7.0), r.y + (r.h - self.fonts.ui.height) / 2);
        self.canvas.text(&mut self.fonts.ui, words, x as f32, y, ink, r);
    }

    /// A press with the card up: on its Restart, restarted; elsewhere on
    /// it, nothing; off it (not on the pill, which toggles it), it goes and
    /// the press does what it does there. True when it was the card's.
    pub(super) fn update_card_click(&mut self) -> bool {
        let (x, y) = self.pointer;
        if !self.update.card_up {
            return false;
        }
        if !self.update.card.is_some_and(|c| c.contains(x, y)) {
            let on_pill = self.update_pill().is_some_and(|(r, _)| r.contains(x, y));
            if !on_pill {
                self.update_card_toggle();
            }
            return false;
        }
        if self.update.card_button.is_some_and(|b| b.contains(x, y)) && !self.update.restarting {
            self.update_restart();
        }
        true
    }

    /// A turning arc in `icon`, since `at`: three quarters of a circle,
    /// dot by dot (the canvas turns no icons).
    pub(super) fn draw_spinner(&mut self, icon: Rect, at: Instant, ink: u32) {
        let turn = at.elapsed().as_secs_f32() / 0.9 * std::f32::consts::TAU;
        let (cx, cy) = (icon.x as f32 + icon.w as f32 / 2.0, icon.y as f32 + icon.h as f32 / 2.0);
        let rad = icon.w as f32 * 0.36;
        let d = self.px(2.0).max(2);
        for i in 0..28 {
            let a = turn + i as f32 / 28.0 * std::f32::consts::TAU * 0.75;
            let (x, y) = (cx + rad * a.cos() - d as f32 / 2.0, cy + rad * a.sin() - d as f32 / 2.0);
            self.canvas.round_fill(Rect { x: x.round() as i32, y: y.round() as i32, w: d, h: d }, d / 2, ink, 255);
        }
    }

    /// The card, under the pill (over it on the quake window's bar).
    pub(super) fn draw_update_card(&mut self) {
        if !self.update.card_up || self.update.ready.is_none() {
            return;
        }
        let Some((pill, over)) = self.update_pill() else { return };
        let (ours, new) = self.update.made.unwrap_or((0, 0));
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
        let c = self.cur_theme.chrome();
        let scale = self.scale;
        let px = move |v: f32| (v * scale).round() as i32;
        let (uh, sh) = (self.fonts.ui.height, self.fonts.small.height);
        let pad = px(14.0);
        let row_h = px(28.0);
        let foot_h = px(46.0);
        let w = px(260.0);
        let h = px(8.0) + row_h * 2 + px(4.0) + foot_h;
        let x = (pill.x + pill.w - w).max(px(4.0));
        let y = if over { (pill.y - px(6.0) - h).max(px(4.0)) } else { pill.y + pill.h + px(6.0) };
        let r = Rect { x, y, w, h };
        let s = px(18.0);
        let area = Rect { x: r.x - s, y: r.y - s, w: r.w + 2 * s, h: r.h + 2 * s };
        self.float_save(area);
        self.canvas.panel(r, px(10.0), c.panel, c.edge);
        let green = 0x46C27A;
        let rows = [("Yours", age_words(now - ours), c.text), ("New", age_words(now - new), mix(green, c.text, 120))];
        let mut ty = r.y + px(8.0);
        for (label, words, ink) in rows {
            self.canvas.text(&mut self.fonts.ui, label, (r.x + pad) as f32, ty + (row_h - uh) / 2, c.dim, r);
            let ww = self.fonts.ui.width(&words);
            self.canvas.text(&mut self.fonts.ui, &words, (r.x + r.w - pad - ww) as f32, ty + (row_h - uh) / 2, ink, r);
            ty += row_h;
        }
        ty += px(4.0);
        self.canvas.fill(Rect { x: r.x + px(1.0), y: ty, w: r.w - px(2.0), h: 1 }, c.edge);
        // Restarting: the button as the pill, darker green, its arc turning
        // before its word; nothing more to click.
        let spin = self.update.restart_at;
        let label = "Restart";
        let iw = if spin.is_some() { px(14.0) + px(6.0) } else { 0 };
        let bw = self.fonts.small.width(label) + px(24.0) + iw;
        let bh = px(28.0);
        let b = Rect { x: r.x + r.w - pad - bw, y: ty + (foot_h - bh) / 2, w: bw, h: bh };
        let lit = self.update.card_lit && spin.is_none();
        let fill = if spin.is_some() { mix(c.panel, green, 50) } else { mix(c.panel, green, if lit { 120 } else { 80 }) };
        self.canvas.round_fill(b, px(6.0), fill, 255);
        if let Some(at) = spin {
            let s = px(14.0);
            self.draw_spinner(Rect { x: b.x + px(10.0), y: b.y + (bh - s) / 2, w: s, h: s }, at, mix(green, c.text, 90));
        }
        self.canvas.text(&mut self.fonts.small, label, (b.x + px(12.0) + iw) as f32, b.y + (bh - sh) / 2, c.text, b);
        self.update.card = Some(r);
        self.update.card_button = Some(b);
        self.damage.push(area);
        self.appear_float("updatecard", area, 0, if over { 6 } else { -6 });
    }
}

#[cfg(test)]
mod tests {
    use super::age_words;

    #[test]
    fn ages_in_words() {
        assert_eq!(age_words(20), "under a minute old");
        assert_eq!(age_words(60), "1 minute old");
        assert_eq!(age_words(4 * 60 + 10), "4 minutes old");
        assert_eq!(age_words(5 * 3600 + 59), "5 hours old");
        assert_eq!(age_words(86_400 * 2), "2 days old");
    }
}
