//! The sidebar, at the left of the window: the machines, and under each
//! what is on it. Its workspaces in this window, each opened or closed by
//! a click, their panes under them on a hairline; its panes that sit in a workspace
//! under another machine; and the workspaces and panes of it no window
//! here shows. A click brings any of them into view; nothing is said about
//! which are shown, as all of them are running all the same.
//!
//! At its top, Machines and + to add one; at its foot, Settings. The
//! button at its top left tucks it away (it then takes no room: the button
//! moves into the top-left pane's caption); its edge drags it wider or
//! narrower, and dragged narrow it tucks away.

use super::*;
use crate::canvas::icons;

/// What can be clicked in the sidebar.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum SideHit {
    Toggle,
    AddMachine,
    /// A machine's heading (its menu on a right click).
    Machine(usize),
    /// A new terminal on this machine.
    NewTerminal(usize),
    /// A terminal a pane here shows.
    Pane(PaneId),
    /// A terminal no pane here shows, by machine and its name there.
    Free(usize, u64),
    /// The × on a terminal's row under the pointer: ended (by machine and
    /// its name there).
    Kill(usize, u64),
    /// How the terminals are shown: 0 the list, 1 recent first, 2 by project.
    View(u8),
    Settings,
    /// A workspace's row in the list at the top (its menu on a right
    /// click); its draft's Save and Revert; + for a new one.
    Workspace(super::foot::FootDot),
    WsSave(usize),
    WsRevert(usize),
    NewWorkspace,
}

/// Its width when opened, in points, unless dragged otherwise.
pub const WIDTH: f32 = 260.0;
/// Narrowest it is drawn; dragged narrower than `CLOSE` it tucks away.
const NARROWEST: f32 = 180.0;
const CLOSE: f32 = 110.0;
/// How long the pointer rests on a terminal's row before its card shows.
pub(super) const PREVIEW_AFTER: Duration = Duration::from_millis(700);

/// This machine's name, as the sidebar heads its workspaces with.
fn hostname() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname").map(|h| h.trim().to_string()).unwrap_or_else(|_| "this machine".into())
}

/// A name for a new workspace: two words, as "amber-harbor".
pub fn random_name() -> String {
    const FIRST: &[&str] = &[
        "amber", "quiet", "copper", "slow", "bright", "silver", "misty", "brave", "lucky", "hidden", "golden", "gentle", "rapid", "solar", "frosty", "velvet", "crimson", "mellow", "nimble", "sunny", "cobalt", "dusky", "rustic", "lunar", "wild", "calm", "swift", "plain", "early", "salty",
    ];
    const SECOND: &[&str] = &[
        "harbor", "fern", "moth", "river", "kiln", "otter", "meadow", "comet", "lantern", "pebble", "maple", "falcon", "canyon", "ember", "willow", "orchid", "tide", "summit", "badger", "cedar", "prairie", "beacon", "sparrow", "glacier", "thistle", "marsh", "quarry", "heron", "grove", "delta",
    ];
    let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64) ^ std::process::id() as u64;
    let mix = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    format!("{}-{}", FIRST[(mix >> 7) as usize % FIRST.len()], SECOND[(mix >> 29) as usize % SECOND.len()])
}

impl App {
    /// How wide it is where it is shown: open, or over the panes for a
    /// moment (peek); none, tucked away.
    pub(super) fn sidebar_w(&self) -> i32 {
        if self.sidebar_open || self.side_peek.is_some() {
            self.px(self.sidebar_width.max(NARROWEST))
        } else {
            0
        }
    }

    /// How much of the window's left it takes from the panes: open only
    /// (shown over them, it takes none).
    pub(super) fn side_layout_w(&self) -> i32 {
        if self.sidebar_open {
            self.sidebar_w()
        } else {
            0
        }
    }

    /// Whether it is there to point at and click: open, or shown over the
    /// panes.
    pub(super) fn side_shown(&self) -> bool {
        self.sidebar_open || self.side_peek.is_some()
    }

    /// How far shown it is over the panes, 0 to 1 through ease::QUICK,
    /// on its way in or out.
    fn peek_through(&self) -> f32 {
        match self.side_peek {
            Some((show, from, at)) => {
                let step = super::ease::through(at.elapsed());
                if show { (from + step).min(1.0) } else { (from - step).max(0.0) }
            }
            None => 0.0,
        }
    }

    /// Shown over the panes, or put away: from where it is now, on the
    /// way in or out, as Claude Code's sidebar is (ease.rs).
    fn peek(&mut self, show: bool) {
        if self.side_peek.is_some_and(|(s, ..)| s == show) || (!show && self.side_peek.is_none()) {
            return;
        }
        let from = self.peek_through();
        self.side_peek = Some((show, from, Instant::now()));
        self.full = true;
        self.redraw();
    }

    /// The pointer moved, the sidebar tucked away: at the window's left
    /// edge, or on its button in the title bar, it is shown over the panes;
    /// gone from over it, put away again.
    pub(super) fn peek_track(&mut self, x: i32, y: i32) {
        if self.sidebar_open || crate::quake_mode() || self.drag.is_some() || self.menu.is_some() || self.palette.is_some() || self.settings.is_some() {
            return;
        }
        let top = self.title_h();
        let on_button = y < top && self.title.hits.iter().any(|(r, h)| *h == super::titlebar::TitleHit::Sidebar && r.contains(x, y));
        let at_edge = x <= self.px(3.0) && y >= top;
        if at_edge || on_button {
            return self.peek(true);
        }
        let over = x < self.sidebar_w() + self.px(16.0) && (y >= top || x < self.px(48.0));
        if self.side_peek.is_some_and(|(s, ..)| s) && !over {
            self.peek(false);
        }
    }

    /// The pointer gone from the window: put away.
    pub(super) fn peek_leave(&mut self) {
        self.peek(false);
    }

    /// Whether it is on its way in or out, to be drawn every frame.
    pub(super) fn peek_moving(&self) -> bool {
        self.side_peek.is_some()
    }

    pub(super) fn toggle_sidebar(&mut self) {
        // Shown over the panes and its button clicked: kept, in its place.
        self.side_peek = None;
        self.sidebar_open = !self.sidebar_open;
        if self.sidebar_open && self.sidebar_width < NARROWEST {
            self.sidebar_width = WIDTH;
        }
        // The quake window's is its own, not saved for the others.
        if !crate::quake_mode() {
            persist::save_sidebar(self.sidebar_open, self.sidebar_width, self.side_ws_frac);
        }
        self.side_lit = None;
        self.side_toggle = None;
        self.full = true;
        self.relayout();
    }

    /// Its right edge, where it is dragged from.
    pub(super) fn sidebar_edge_at(&self, x: i32) -> bool {
        self.sidebar_open && (x - self.sidebar_w()).abs() <= self.px(4.0)
    }

    /// Dragged to `x`: that wide, or tucked away when narrow.
    pub(super) fn sidebar_drag_to(&mut self, x: i32) {
        let w = x as f32 / self.scale;
        if w < CLOSE {
            self.sidebar_open = false;
            self.drag = None;
        } else {
            self.sidebar_width = w.clamp(NARROWEST, 520.0);
        }
        // The quake window's is its own, not saved for the others.
        if !crate::quake_mode() {
            persist::save_sidebar(self.sidebar_open, self.sidebar_width, self.side_ws_frac);
        }
        self.full = true;
        self.relayout();
    }

    /// The button to bring it back, tucked away: in the caption of the
    /// pane at the top left (`bar`), or over its corner without captions.
    /// Returns where the caption's own content starts.
    pub(super) fn draw_side_button(&mut self, bar: Rect) -> i32 {
        let c = self.cur_theme.chrome();
        let b = (bar.h - self.px(4.0)).max(self.px(18.0));
        let r = Rect { x: bar.x + self.px(3.0), y: bar.y + (bar.h - b) / 2, w: b, h: b };
        let lit = self.side_lit == Some(SideHit::Toggle);
        let lift = if self.cur_theme.dark { 0xFFFFFF } else { 0x000000 };
        self.canvas.round_fill(r, self.px(5.0), lift, if lit { 30 } else { 14 });
        self.canvas.icon_in(icons::SIDEBAR, r, self.px(13.0), if lit { c.text } else { c.dim });
        self.side_toggle = Some(r);
        r.x + r.w + self.px(6.0)
    }

    /// The sidebar drawn: in its place, or over the panes (peek), sliding
    /// in from a fifth of its width to the left on ease::SNAP and fading in
    /// on ease::FADE, a shadow at its edge; out the same way, backwards.
    pub(super) fn draw_sidebar(&mut self) {
        if self.sidebar_open || self.side_peek.is_none() {
            return self.draw_sidebar_body();
        }
        let p = self.peek_through();
        let shown = self.side_peek.is_some_and(|(s, ..)| s);
        if p <= 0.0 && !shown {
            // Put away: what was under it is back (floats_off), once more.
            self.side_peek = None;
            self.side_hits.clear();
            self.full = true;
            return self.redraw();
        }
        let w = self.sidebar_w();
        let y0 = self.title_h();
        let h = self.canvas.height - self.bottom_h() - if self.quake_bar_on_top() { 0 } else { self.quake_bar_h() } - y0;
        let shadow = self.px(14.0);
        let area = Rect { x: 0, y: y0, w: (w + shadow).min(self.canvas.width), h };
        self.float_save(area);
        self.draw_sidebar_body();
        for i in 0..shadow {
            let a = (60 * (shadow - i) * (shadow - i) / (shadow * shadow)) as u32;
            self.canvas.round_fill(Rect { x: w + i, y: y0, w: 1, h }, 0, 0x000000, a);
        }
        if p < 1.0 {
            // Between: the panel as drawn, put back over what was under it,
            // that far along.
            let (pixels, pw, ph) = self.canvas.snapshot(area, area.w);
            if let Some(under) = self.floats_under.last().cloned() {
                self.canvas.restore(&under);
            }
            let moved = super::ease::SNAP.at(p);
            let dx = (-(1.0 - moved) * 0.2 * w as f32).round().min(0.0) as i32;
            let alpha = (super::ease::FADE.at(p) * 255.0).round().clamp(0.0, 255.0) as u32;
            self.canvas.blit(&pixels, pw, ph, dx, area.y, alpha);
            self.redraw();
        }
        self.damage.push(area);
    }

    fn draw_sidebar_body(&mut self) {
        self.side_hits.clear();
        self.side_bars.clear();
        // When you went into the terminal you are in, for Recent.
        if let Some(t) = self.focused().map(|f| crate::mux::split_id(crate::mux::base_id(f))) {
            if self.term_last != Some(t) {
                self.term_last = Some(t);
                self.recent_used(t.0, t.1);
            }
        }
        if !self.side_shown() {
            // No caption held the button (captions off, or empty space or a
            // minimized row at the top left): it floats over that corner.
            // Not in the quake window, whose headers are the standalone
            // ones as they are (the palette shows its sidebar).
            if self.side_toggle.is_none() && self.title_h() == 0 && !crate::quake_mode() {
                let a = self.area();
                let bar = Rect { x: a.x, y: a.y, w: self.px(30.0), h: self.px(28.0) };
                self.draw_side_button(bar);
                self.damage.push(bar);
            }
            return;
        }
        self.side_toggle = None;
        let c = self.cur_theme.chrome();
        let w = self.sidebar_w();
        let h = self.canvas.height - self.bottom_h() - if self.quake_bar_on_top() { 0 } else { self.quake_bar_h() };
        // Under jot's title bar, when it has one.
        let y0 = self.title_h();
        let area = Rect { x: 0, y: y0, w, h: h - y0 };
        self.canvas.fill(area, c.side);
        self.canvas.fill(Rect { x: w - 1, y: y0, w: 1, h: h - y0 }, c.edge);
        let scale = self.scale;
        let px = |v: f32| (v * scale).round() as i32;
        let (nh, dh) = (self.fonts.side.height, self.fonts.side_small.height);
        let row_h = nh + px(14.0);
        let lit = self.side_lit;
        // The quiet steps: a row under the pointer, the workspace you are
        // in, and the pane you are in.
        let (hover, focus_fill) = (mix(c.side, c.text, 5), mix(c.side, c.text, 11));
        let clip = Rect { x: 0, y: y0, w: w - 1, h: h - y0 };
        let pad = px(8.0);
        let inner_w = w - 2 * pad;
        let ih = px(16.0);
        let b = px(28.0);
        let button = |app: &mut App, r: Rect, hit: SideHit, icon: char, shown: bool| {
            let on = lit == Some(hit);
            if on {
                app.canvas.round_fill(r, px(6.0), hover, 255);
            }
            if shown || on {
                app.canvas.icon_in(icon, r, ih, if on { c.text } else { c.dim });
            }
            app.side_hits.push((r, hit));
        };
        // The top: the workspaces, each a row (option A on the "jot: pane
        // header badge" canvas); then, after a line, the terminals.
        // The foot (Settings) is at the bottom; the terminals end above it.
        let foot = Rect { x: pad, y: h - row_h - px(8.0), w: inner_w, h: row_h };
        let bottom = foot.y - px(10.0);
        // With the workspaces as tabs in the title bar, the terminals have
        // the sidebar to themselves.
        let top = if self.ws_on_top() {
            self.side_split = None;
            y0 + px(6.0)
        } else {
            self.draw_side_workspaces(y0 + px(6.0), w, bottom, clip, focus_fill, hover)
        };
        // Then the button, List | Projects, and + to add a machine.
        // With jot's own title bar the button is there (see titlebar), not here.
        let mx = if self.title_h() > 0 {
            pad + px(4.0)
        } else {
            button(self, Rect { x: pad - px(2.0), y: top, w: b, h: b }, SideHit::Toggle, icons::SIDEBAR, true);
            pad - px(2.0) + b + px(8.0)
        };
        // List | Recent | Projects: the terminals machine by machine, by
        // when you were last in each, or by project.
        let view = super::projects::sidebar_view();
        let by_project = view == 2;
        {
            let mut sx = mx - px(4.0);
            // As the rows' size, in the dim ink; the one shown underlined,
            // as the Tools tabs are (SB2 on the "jot: not built yet" canvas).
            let nh = self.fonts.side.height;
            for (word, on) in [("List", 0u8), ("Recent", 1), ("Projects", 2)] {
                let sw = self.fonts.side.width(word) + px(16.0);
                let r = Rect { x: sx, y: top, w: sw, h: b };
                let picked = view == on;
                let near = lit == Some(SideHit::View(on));
                self.canvas.text(&mut self.fonts.side, word, (r.x + px(8.0)) as f32, top + (b - nh) / 2, if picked || near { c.text } else { c.dim }, clip);
                if picked {
                    let u = px(2.0).max(2);
                    self.canvas.fill(Rect { x: r.x + px(6.0), y: top + b - u, w: sw - px(12.0), h: u }, c.text);
                }
                self.side_hits.push((r, SideHit::View(on)));
                sx += sw;
            }
        }
        button(self, Rect { x: w - pad - b, y: top, w: b, h: b }, SideHit::AddMachine, icons::PLUS, true);
        // The foot: Settings, alone.
        self.canvas.fill(Rect { x: 0, y: foot.y - px(6.0), w: w - 1, h: 1 }, c.edge);
        if lit == Some(SideHit::Settings) {
            self.canvas.round_fill(foot, px(7.0), hover, 255);
        }
        let s_color = if lit == Some(SideHit::Settings) { c.text } else { c.dim };
        self.canvas.icon_in(icons::SETTINGS, Rect { x: foot.x + px(6.0), y: foot.y + (row_h - ih) / 2, w: ih, h: ih }, ih, s_color);
        self.canvas.text(&mut self.fonts.side, "Settings", (foot.x + px(6.0) + ih + px(10.0)) as f32, foot.y + (row_h - nh) / 2, s_color, clip);
        let kw = self.fonts.side_small.width("Ctrl ,");
        self.canvas.text(&mut self.fonts.side_small, "Ctrl ,", (foot.x + foot.w - px(8.0) - kw) as f32, foot.y + (row_h - dh) / 2, c.faint, clip);
        self.side_hits.push((foot, SideHit::Settings));
        // The terminals scroll, between the List | Projects row and the
        // foot, by the pixel: a row cut at either edge is drawn cut.
        let list_top = top + b + px(10.0);
        let mut y = list_top - self.side_scroll;
        // A heading or row at least partly between them is drawn, cut at the
        // edge (side_clip_begin).
        let shows = |y: i32, h: i32| y + h > list_top && y < bottom;
        let clip_rows = self.side_clip_begin(Rect { x: 0, y: list_top, w: w - 1, h: bottom - list_top });
        // Machine by machine, every terminal on it, in one flat list in the
        // order they were made: those a pane here shows (with its number
        // when it is in the workspace you are in) and those none does.
        let mut terms = self.side_terminals();
        self.tell_apart(&mut terms);
        let focus = self.focused();
        let srow = nh + px(10.0);
        // By project: each project a heading (its mark, its name, its
        // folder), its terminals under it on every machine, by their own
        // names; those in none last, as elsewhere.
        if by_project {
            let mut groups: Vec<(Option<super::projects::Project>, Vec<&SideTerm>)> = Vec::new();
            for t in &terms {
                let name = t.project.as_ref().map(|p| p.name.clone());
                match groups.iter_mut().find(|(p, _)| p.as_ref().map(|p| p.name.clone()) == name) {
                    Some((_, ts)) => ts.push(t),
                    None => groups.push((t.project.clone(), vec![t])),
                }
            }
            groups.sort_by_key(|(p, _)| p.as_ref().map_or((1, String::new()), |p| (0, p.name.to_lowercase())));
            let rows = self.project_rows();
            for (project, ts) in groups {

                let head = Rect { x: pad, y, w: inner_w, h: row_h - px(4.0) };
                if shows(head.y, head.h) {
                let mut x = head.x + px(4.0);
                let (name, folder) = match &project {
                    Some(p) => {
                        let tone = if !p.colored { c.dim } else if self.cur_theme.dark { mix(p.color, 0xFFFFFF, 64) } else { mix(p.color, 0x000000, 30) };
                        self.canvas.icon_in(p.icon, Rect { x, y: head.y + (head.h - ih) / 2, w: ih, h: ih }, ih, tone);
                        let folder = rows.iter().find(|r| r.project.name == p.name).and_then(|r| r.configured.first().or(r.folders.first()).cloned()).unwrap_or_default();
                        (p.name.clone(), folder)
                    }
                    None => {
                        self.canvas.text(&mut self.fonts.side_small, "~", x as f32, head.y + (head.h - dh) / 2, c.faint, clip);
                        ("elsewhere".to_string(), String::new())
                    }
                };
                x += ih + px(9.0);
                x = self.canvas.text(&mut self.fonts.side_small, &name, x as f32, head.y + (head.h - dh) / 2, c.dim, clip) + px(8.0);
                if !folder.is_empty() {
                    self.canvas.text_fit(&mut self.fonts.side_small, &folder, x, head.y + (head.h - dh) / 2, (head.x + head.w - x).max(0), c.faint, clip);
                }
                }
                y += head.h;
                for t in ts {

                    if !shows(y, srow) {
                        y += srow;
                        continue;
                    }
                    // Under its project's heading, by its own name: no mark,
                    // the project's name not said again.
                    let mut own = SideTerm { k: t.k, sid: t.sid, pane: t.pane, label: t.label.clone(), cmd: t.cmd.clone(), status: t.status, here: t.here, project: None, ws: t.ws, mark: None, prog: t.prog, when: None };
                    if let Some(p) = &project {
                        own.label = super::projects::without_project(&t.label, &p.name).to_string();
                    }
                    let focused = t.pane.zip(focus).is_some_and(|(p, f)| crate::mux::base_id(p) == crate::mux::base_id(f));
                    y = self.side_term_row(&own, y, srow, pad, inner_w, focused, clip, focus_fill, hover);
                }
                y += px(8.0);
            }
            self.side_clip_end(clip_rows);
            self.side_scrolled_to(y, bottom);
            self.side_scrollbar(false, list_top, bottom - list_top, w);
            self.damage.push(area);
            return;
        }
        // Recent (SB4 on the "jot: not built yet" canvas): every terminal on
        // every machine, in groups by when you were last in it (On screen,
        // Last hour, Today, Earlier), the newest first inside each; held
        // while the pointer is on the sidebar, so nothing moves under it;
        // when, at its right. Kept across restarts (recent.rs).
        if view == 1 {
            let now = super::clips::now_secs();
            let today = super::clips::local(now).0;
            let numbers = self.term_numbers.clone();
            // While the pointer is on the sidebar, each terminal stays in the
            // group it was in as it came (a click putting one on screen moves
            // it when the pointer leaves, not under it).
            let (px_, py_) = self.pointer;
            let inside = px_ >= 0 && px_ < self.sidebar_w() && py_ >= 0;
            if !inside {
                self.recent_held = None;
            }
            let mut fresh: HashMap<(usize, u64), usize> = HashMap::new();
            let mut grouped: [Vec<SideTerm>; 4] = Default::default();
            let mut times: HashMap<(usize, u64), Option<u64>> = HashMap::new();
            for t in &terms {
                let at = self.recent_at(t.k, t.sid);
                let on_screen = t.here && t.pane.is_some();
                let g = match at {
                    _ if on_screen => 0,
                    Some(a) if now.saturating_sub(a) < 3600 => 1,
                    Some(a) if super::clips::local(a).0 == today => 2,
                    _ => 3,
                };
                fresh.insert((t.k, t.sid), g);
                let g = self.recent_held.as_ref().and_then(|h| h.get(&(t.k, t.sid)).copied()).unwrap_or(g);
                let mut t = t.clone();
                t.when = at.filter(|_| !on_screen).map(|a| {
                    let s = now.saturating_sub(a);
                    match s {
                        0..=59 => "now".to_string(),
                        60..=3599 => format!("{}m", s / 60),
                        3600..=86_399 => format!("{}h", s / 3600),
                        _ => format!("{}d", s / 86_400),
                    }
                });
                times.insert((t.k, t.sid), at);
                grouped[g].push(t);
            }
            if inside && self.recent_held.is_none() {
                self.recent_held = Some(fresh);
            }
            for (g, list) in grouped.iter_mut().enumerate() {
                if list.is_empty() {
                    continue;
                }
                // The newest first; one never gone into by its number.
                list.sort_by_key(|t| (std::cmp::Reverse(times.get(&(t.k, t.sid)).copied().flatten()), numbers.get(&(t.k, t.sid)).copied().unwrap_or(usize::MAX), t.k, t.sid));
                let head = Rect { x: pad, y, w: inner_w, h: row_h - px(6.0) };
                if shows(head.y, head.h) {
                    let name = ["On screen", "Last hour", "Today", "Earlier"][g];
                    self.canvas.text(&mut self.fonts.side_small, name, (head.x + px(4.0)) as f32, head.y + head.h - dh - px(3.0), c.faint, clip);
                }
                y += head.h;
                for t in list.iter() {
                    if !shows(y, srow) {
                        y += srow;
                        continue;
                    }
                    let focused = t.pane.zip(focus).is_some_and(|(p, f)| crate::mux::base_id(p) == crate::mux::base_id(f));
                    y = self.side_term_row(t, y, srow, pad, inner_w, focused, clip, focus_fill, hover);
                }
            }
            self.side_clip_end(clip_rows);
            self.side_scrolled_to(y, bottom);
            self.side_scrollbar(false, list_top, bottom - list_top, w);
            self.damage.push(area);
            return;
        }
        // With the workspaces as tabs: the terminals of the one you are in
        // first, under its mark and name; then the rest under Elsewhere,
        // each with its workspace's mark ("P5a + this workspace first" on
        // the "jot: refresh, with Rex" canvas). Another machine's under its
        // own heading there, as before.
        let grouped = self.ws_on_top();
        if grouped {
            // Each workspace's color and mark, as its tab has them.
            let mut look: HashMap<usize, (u32, Option<char>)> = HashMap::new();
            for k in 0..self.machines.len() {
                let set = self.machine_set(k);
                let marks = self.set_marks(&set);
                for (i, (d, _, color)) in set.iter().enumerate() {
                    if let super::foot::FootDot::Here(wi) = d {
                        look.insert(*wi, (*color, marks.get(i).copied()));
                    }
                }
            }
            let here_k = self.ws_machine(self.current);
            let head = Rect { x: pad, y, w: inner_w, h: row_h - px(4.0) };
            if shows(head.y, head.h) {
                let (color, mark) = look.get(&self.current).copied().unwrap_or((self.cur_accent, None));
                let s = px(14.0);
                self.glass_tile(Rect { x: head.x + px(4.0), y: head.y + (head.h - s) / 2, w: s, h: s }, color, mark);
                let name = self.ws().name.clone();
                let x = self.canvas.text(&mut self.fonts.side_small, &name, (head.x + px(4.0) + s + px(9.0)) as f32, head.y + (head.h - dh) / 2, c.dim, clip) + px(8.0);
                self.canvas.text(&mut self.fonts.side_small, "this workspace", x as f32, head.y + (head.h - dh) / 2, c.faint, clip);
                let plus = Rect { x: head.x + head.w - px(26.0), y: head.y + (head.h - px(24.0)) / 2, w: px(24.0), h: px(24.0) };
                let near = self.side_heading == Some(here_k);
                button(self, plus, SideHit::NewTerminal(here_k), icons::PLUS, near);
                self.side_hits.push((head, SideHit::Machine(here_k)));
            }
            y += head.h;
            for t in terms.iter().filter(|t| t.here) {
                if !shows(y, srow) {
                    y += srow;
                    continue;
                }
                let focused = t.pane.zip(focus).is_some_and(|(p, f)| crate::mux::base_id(p) == crate::mux::base_id(f));
                y = self.side_term_row(t, y, srow, pad, inner_w, focused, clip, focus_fill, hover);
            }
            let rest: Vec<&SideTerm> = terms.iter().filter(|t| !t.here).collect();
            if !rest.is_empty() {
                y += px(10.0);
                let head = Rect { x: pad, y, w: inner_w, h: row_h - px(4.0) };
                if shows(head.y, head.h) {
                    self.canvas.text(&mut self.fonts.side_small, "Elsewhere", (head.x + px(4.0)) as f32, head.y + (head.h - dh) / 2, c.faint, clip);
                }
                y += head.h;
                for k in 0..self.machines.len() {
                    let mine: Vec<&&SideTerm> = rest.iter().filter(|t| t.k == k).collect();
                    if mine.is_empty() {
                        continue;
                    }
                    // Another machine's under its name.
                    if k > 0 {
                        let head = Rect { x: pad, y, w: inner_w, h: row_h - px(6.0) };
                        if shows(head.y, head.h) {
                            let up = self.machines[k].client.connected();
                            self.canvas.icon_in(icons::SERVER, Rect { x: head.x + px(4.0), y: head.y + (head.h - ih) / 2, w: ih, h: ih }, ih, c.faint);
                            let x = self.canvas.text(&mut self.fonts.side_small, &self.machines[k].host.clone().unwrap_or_default(), (head.x + px(4.0) + ih + px(9.0)) as f32, head.y + (head.h - dh) / 2, c.faint, clip) + px(8.0);
                            let s = px(7.0);
                            self.canvas.round_fill(Rect { x, y: head.y + (head.h - s) / 2, w: s, h: s }, s / 2, if up { 0x3DBB7E } else { 0xF0B43C }, 255);
                            self.side_hits.push((head, SideHit::Machine(k)));
                        }
                        y += head.h;
                    }
                    for t in mine {
                        if !shows(y, srow) {
                            y += srow;
                            continue;
                        }
                        let mut t2 = SideTerm { k: t.k, sid: t.sid, pane: t.pane, label: t.label.clone(), cmd: t.cmd.clone(), status: t.status, here: t.here, project: t.project.clone(), ws: t.ws, mark: None, prog: t.prog, when: None };
                        t2.mark = t.ws.and_then(|wi| look.get(&wi).copied());
                        let focused = t.pane.zip(focus).is_some_and(|(p, f)| crate::mux::base_id(p) == crate::mux::base_id(f));
                        y = self.side_term_row(&t2, y, srow, pad, inner_w, focused, clip, focus_fill, hover);
                    }
                }
            }
            self.side_clip_end(clip_rows);
            self.side_scrolled_to(y, bottom);
            self.side_scrollbar(false, list_top, bottom - list_top, w);
            self.damage.push(area);
            return;
        }
        for k in 0..self.machines.len() {
            let mine: Vec<&SideTerm> = terms.iter().filter(|t| t.k == k).collect();
            // A machine is listed once added, or while it holds a terminal.
            if k > 0 && !self.machines[k].added && mine.is_empty() {
                continue;
            }
            if k > 0 {
                y += px(10.0);
            }
            // Its heading: its icon, its name, how it is, and + for a new
            // terminal on it.

            let head = Rect { x: pad, y, w: inner_w, h: row_h - px(4.0) };
            let folded = self.side_folded.contains(&self.fold_key(k));
            if shows(head.y, head.h) {
            let (icon, name, note, dot) = if k == 0 && self.machines[0].host.is_none() {
                (icons::MONITOR, hostname(), "this machine".to_string(), None)
            } else {
                let up = self.machines[k].client.connected();
                (icons::SERVER, self.machines[k].host.clone().unwrap_or_default(), String::new(), Some(if up { 0x3DBB7E } else { 0xF0B43C }))
            };
            // Every machine in the same quiet gray; a remote one's dot says
            // whether it is reached.
            // Folded, a chevron in its icon's place, and how many terminals
            // it holds after its name; open, the chevron while the pointer
            // is on it, saying a click folds it.
            let icon = if folded {
                icons::CHEVRON_RIGHT
            } else if self.side_heading == Some(k) {
                icons::CHEVRON_DOWN
            } else {
                icon
            };
            self.canvas.icon_in(icon, Rect { x: head.x + px(4.0), y: head.y + (head.h - ih) / 2, w: ih, h: ih }, ih, c.faint);
            self.side_hits.push((head, SideHit::Machine(k)));
            let mut x = self.canvas.text(&mut self.fonts.side_small, &name, (head.x + px(4.0) + ih + px(9.0)) as f32, head.y + (head.h - dh) / 2, c.dim, clip) + px(8.0);
            if let Some(d) = dot {
                let s = px(7.0);
                self.canvas.round_fill(Rect { x, y: head.y + (head.h - s) / 2, w: s, h: s }, s / 2, d, 255);
                x += s + px(8.0);
            }
            if !note.is_empty() {
                x = self.canvas.text(&mut self.fonts.side_small, &note, x as f32, head.y + (head.h - dh) / 2, c.faint, clip) + px(8.0);
            }
            if folded && !mine.is_empty() {
                self.canvas.text(&mut self.fonts.side_small, &mine.len().to_string(), x as f32, head.y + (head.h - dh) / 2, c.faint, clip);
            }
            let plus = Rect { x: head.x + head.w - px(26.0), y: head.y + (head.h - px(24.0)) / 2, w: px(24.0), h: px(24.0) };
            let near = self.side_heading == Some(k);
            button(self, plus, SideHit::NewTerminal(k), icons::PLUS, near);
            }
            y += head.h;
            if folded {
                continue;
            }
            for t in mine {

                if !shows(y, srow) {
                    y += srow;
                    continue;
                }
                let focused = t.pane.zip(focus).is_some_and(|(p, f)| crate::mux::base_id(p) == crate::mux::base_id(f));
                y = self.side_term_row(t, y, srow, pad, inner_w, focused, clip, focus_fill, hover);
            }
        }
        self.side_clip_end(clip_rows);
        self.side_scrolled_to(y, bottom);
        self.side_scrollbar(false, list_top, bottom - list_top, w);
        self.damage.push(area);
    }

    /// The terminals drawn, ending at `end` (scrolled): how far they can
    /// scroll now, the list taller than its room down to `bottom`; scrolled
    /// back that far if the list got shorter.
    fn side_scrolled_to(&mut self, end: i32, bottom: i32) {
        self.side_scroll_max = (end + self.side_scroll - bottom).max(0);
        if self.side_scroll > self.side_scroll_max {
            self.side_scroll = self.side_scroll_max;
            self.side_dirty = true;
            self.redraw();
        }
    }

    /// The wheel over the sidebar's terminals: scrolled, `lines` rows at a
    /// time. True when the pointer is on the sidebar.
    pub(super) fn sidebar_wheel(&mut self, lines: isize) -> bool {
        if !self.side_shown() || self.pointer.0 >= self.sidebar_w() || self.pointer.1 < self.title_h() {
            return false;
        }
        // Above the line, the workspaces, a row at a notch; below it, the
        // terminals. Each scrolls on its own.
        let over_ws = self.side_split.is_some_and(|(r, _, _)| self.pointer.1 < r.y + r.h / 2);
        let ws_row = self.ws_row_step();
        let term_row = self.fonts.side.height + self.px(10.0);
        let to = if over_ws { (self.side_ws_scroll + lines as i32 * ws_row).clamp(0, self.side_ws_scroll_max) } else { (self.side_scroll + lines as i32 * term_row).clamp(0, self.side_scroll_max) };
        let scroll = if over_ws { &mut self.side_ws_scroll } else { &mut self.side_scroll };
        if to != *scroll {
            *scroll = to;
            self.side_dirty = true;
            self.redraw();
            // What is under the pointer now.
            let (x, y) = self.pointer;
            self.sidebar_hover(x, y);
        }
        true
    }

    /// What is under the pointer: the narrower first, a + over
    /// its row.
    fn side_hit_at(&self, x: i32, y: i32) -> Option<SideHit> {
        self.side_hits.iter().filter(|(r, _)| r.contains(x, y)).min_by_key(|(r, _)| r.w).map(|(_, h)| *h)
    }

    /// A click in the sidebar, or on its button tucked away. True when it
    /// was on it.
    pub(super) fn sidebar_click(&mut self) -> bool {
        let (x, y) = self.pointer;
        if self.side_toggle.is_some_and(|r| r.contains(x, y)) {
            self.toggle_sidebar();
            return true;
        }
        if x >= self.sidebar_w() {
            return false;
        }
        match self.side_hit_at(x, y) {
            Some(SideHit::Toggle) => self.toggle_sidebar(),
            // (Its × is taken before: side_kill_click.)
            Some(SideHit::Kill(..)) => {}
            Some(SideHit::AddMachine) => self.add_machine_prompt(),
            Some(SideHit::NewTerminal(k)) => self.new_terminal_on(k),
            // A terminal no pane shows: into the pane you are in, its own
            // running on; with Ctrl, in a new split beside it.
            // A terminal's row: held, to be dragged onto a pane, or let go
            // where it was, a click.
            Some(hit @ (SideHit::Free(..) | SideHit::Pane(_))) => self.drag = Some(Drag::Side(SideCarry { hit, from: (x, y), moving: false, over: None, slot: None })),
            Some(SideHit::Settings) => self.open_settings(),
            Some(SideHit::View(by)) => {
                super::projects::set_sidebar_view(by);
                self.side_dirty = true;
                self.redraw();
            }
            // A machine's heading: its terminals folded away, or back; its
            // menu is on a right click.
            Some(SideHit::Machine(k)) => self.fold_machine(k),
            // A workspace: gone to (a draft left behind put back as saved);
            // its name clicked twice, renamed there.
            Some(SideHit::Workspace(d)) => {
                if let super::foot::FootDot::Here(wi) = d {
                    let id = self.workspaces[wi].id;
                    if self.inline_click(super::inline::Target::Workspace(id)) {
                        return true;
                    }
                }
                self.go_dot(d);
            }
            Some(SideHit::WsSave(wi)) => self.save_workspace(wi),
            Some(SideHit::WsRevert(wi)) => self.revert_workspace(wi),
            Some(SideHit::NewWorkspace) => self.new_workspace(),
            None => {}
        }
        true
    }

    /// The pointer over the sidebar: what it is on lit, the hand on it, a
    /// heading's +; on its edge, the resize arrows. True when it is over it.
    pub(super) fn sidebar_hover(&mut self, x: i32, y: i32) -> bool {
        if self.sidebar_edge_at(x) {
            if let Some(w) = &self.window {
                w.set_cursor(CursorIcon::EwResize);
            }
            return true;
        }
        // A scrollbar's strip: the bar wider under the pointer, the row it
        // runs over not lit.
        let on_bar = self.side_shown() && self.side_bars.iter().any(|b| b.track.contains(x, y));
        if on_bar != self.side_bar_lit {
            self.side_bar_lit = on_bar;
            self.side_dirty = true;
            self.redraw();
        }
        if on_bar {
            self.side_hovered = true;
            if self.side_lit.take().is_some() {
                self.side_preview_due = None;
                self.side_dirty = true;
                self.full = true;
                self.redraw();
            }
            if let Some(w) = &self.window {
                w.set_cursor(CursorIcon::Default);
            }
            return true;
        }
        // The line between the workspaces and the terminals, lit under it.
        let on_split = self.side_split_at(x, y);
        if on_split != self.side_split_lit {
            self.side_split_lit = on_split;
            self.side_dirty = true;
            self.redraw();
        }
        if on_split {
            if self.side_lit.take().is_some() {
                self.side_dirty = true;
                self.redraw();
            }
            if let Some(w) = &self.window {
                w.set_cursor(CursorIcon::NsResize);
            }
            return true;
        }
        let on_toggle = self.side_toggle.is_some_and(|r| r.contains(x, y));
        // Below jot's title bar: above the sidebar is the title bar's.
        let inside = (x < self.sidebar_w() && y >= self.title_h()) || on_toggle;
        // Its scrollbars show while the pointer is over it.
        if inside != self.side_hovered {
            self.side_hovered = inside;
            self.side_dirty = true;
            self.redraw();
        }
        let at = if on_toggle { Some(SideHit::Toggle) } else if inside { self.side_hit_at(x, y) } else { None };
        let heading = if inside { self.heading_under(y) } else { None };
        if at != self.side_lit || heading != self.side_heading {
            // A terminal's card shows only once the pointer rests on its row,
            // not as it passes over (draw_side_preview).
            if at != self.side_lit {
                let was = self.side_preview_due.take();
                if matches!(at, Some(SideHit::Pane(_))) {
                    self.side_preview_due = Some(Instant::now() + PREVIEW_AFTER);
                }
                // A card shown goes with the row: the panes it was over drawn again.
                if was.is_some_and(|d| d <= Instant::now()) {
                    self.full = true;
                }
            }
            self.side_lit = at;
            self.side_heading = heading;
            // Only the sidebar drawn again; when it is tucked away its
            // button floats over a pane, and the window is.
            if self.side_shown() {
                self.side_dirty = true;
            } else {
                self.full = true;
            }
            self.redraw();
        }
        if !inside {
            return false;
        }
        if let Some(w) = &self.window {
            w.set_cursor(CursorIcon::Default);
        }
        true
    }

    /// Which machine's heading row is at `y`, by its + button's row.
    fn heading_under(&self, y: i32) -> Option<usize> {
        let slack = self.px(6.0);
        self.side_hits.iter().find_map(|(r, h)| match h {
            SideHit::NewTerminal(k) if y >= r.y - slack && y < r.y + r.h + slack => Some(*k),
            _ => None,
        })
    }
}

impl App {
    /// The workspaces at the sidebar's top, from `top` (option A on the
    /// "jot: pane header badge" canvas, Workspaces page): a heading with +,
    /// then one row each of the machine the foot bar shows, as the switcher
    /// has them: its mark on a square of its color, its name, its folder
    /// dim, and its Alt key at the right. The one you are in a neutral step
    /// lighter. One not as it was saved (draft.rs) says so with a dot after
    /// its name, and Revert and Save in place of its folder and key. Where
    /// the terminals begin, under a line, returned.
    ///
    /// They have their own room, the terminals theirs down to `bottom`:
    /// as many rows as fit in two fifths of the two, or the share the line
    /// under them was dragged to; no more than they need, and some left
    /// for the terminals. More than fit scroll there, on their own, and
    /// the one gone to is scrolled to.
    fn draw_side_workspaces(&mut self, top: i32, w: i32, bottom: i32, clip: Rect, focus_fill: u32, hover: u32) -> i32 {
        use super::foot::FootDot;
        let c = self.cur_theme.chrome();
        let scale = self.scale;
        let px = |v: f32| (v * scale).round() as i32;
        let (nh, dh) = (self.fonts.side.height, self.fonts.side_small.height);
        let pad = px(8.0);
        let inner_w = w - 2 * pad;
        let lit = self.side_lit;
        // Its heading, and + for a new workspace.
        let head_h = dh + px(14.0);
        self.canvas.text(&mut self.fonts.side_small, "Workspaces", (pad + px(6.0)) as f32, top + (head_h - dh) / 2, c.faint, clip);
        let b = px(24.0);
        let plus = Rect { x: w - pad - b - px(2.0), y: top + (head_h - b) / 2, w: b, h: b };
        if lit == Some(SideHit::NewWorkspace) {
            self.canvas.round_fill(plus, px(6.0), hover, 255);
        }
        self.canvas.icon_in(icons::PLUS, plus, px(13.0), if lit == Some(SideHit::NewWorkspace) { c.text } else { c.dim });
        self.side_hits.push((plus, SideHit::NewWorkspace));
        let rows_top = top + head_h;
        let set = self.machine_set(self.foot_machine());
        let marks = self.set_marks(&set);
        let row_h = nh + px(12.0);
        let step = row_h + px(2.0);
        // The room for both: down to `bottom`, less the line and the
        // List | Projects row between them.
        let room = (bottom - rows_top - Self::side_between(scale)).max(step);
        let (rows_h, max) = side_ws_room(set.len() as i32 * step, room, step, nh + px(10.0), self.side_ws_frac);
        self.side_ws_scroll_max = max;
        // The one gone to, scrolled to.
        let here_at = set.iter().position(|(d, _, _)| *d == FootDot::Here(self.current));
        if here_at.is_some() && self.side_ws_seen != here_at {
            let at = here_at.unwrap() as i32 * step;
            if at < self.side_ws_scroll {
                self.side_ws_scroll = at;
            } else if at + row_h > self.side_ws_scroll + rows_h {
                // Its row whole at the bottom of the view.
                self.side_ws_scroll = at + row_h - rows_h;
            }
        }
        self.side_ws_seen = here_at;
        // As far as it can go, no further.
        self.side_ws_scroll = self.side_ws_scroll.clamp(0, max);
        let clip_rows = self.side_clip_begin(Rect { x: 0, y: rows_top, w: w - 1, h: rows_h });
        for (i, (d, name, color)) in set.iter().enumerate() {
            let y = rows_top - self.side_ws_scroll + i as i32 * step;
            // A row at least partly in their room is drawn, cut at its edge.
            if y + row_h <= rows_top || y >= rows_top + rows_h {
                continue;
            }
            let row = Rect { x: pad, y, w: inner_w, h: row_h };
            let hit = SideHit::Workspace(*d);
            let here = *d == FootDot::Here(self.current);
            let wi = match d {
                FootDot::Here(wi) => Some(*wi),
                FootDot::There(..) => None,
            };
            let draft = wi.is_some_and(|wi| self.is_draft(wi));
            if here {
                self.canvas.round_fill(row, px(6.0), if lit == Some(hit) { mix(c.side, c.text, 16) } else { focus_fill }, 255);
            } else if lit == Some(hit) {
                self.canvas.round_fill(row, px(6.0), hover, 255);
            }
            // Its mark, dark on its color.
            let t = px(18.0);
            let tile = Rect { x: row.x + px(8.0), y: y + (row_h - t) / 2, w: t, h: t };
            self.canvas.round_fill(tile, px(4.0), *color, 255);
            if let Some(m) = marks.get(i).copied() {
                let g = px(12.0);
                self.canvas.icon_in(m, Rect { x: tile.x + (t - g) / 2, y: tile.y + (t - g) / 2, w: g, h: g }, g, mix(*color, 0x000000, 215));
            }
            let nx = tile.x + t + px(9.0);
            let mut right = row.x + row.w - px(6.0);
            self.side_hits.push((row, hit));
            // At the right: a draft's Save and Revert, else its Alt key.
            if let (true, Some(wi)) = (draft, wi) {
                let bh = px(22.0);
                let label = "Save";
                let sw = self.fonts.side_small.width(label) + px(16.0);
                let save = Rect { x: right - sw, y: y + (row_h - bh) / 2, w: sw, h: bh };
                let save_lit = lit == Some(SideHit::WsSave(wi));
                self.canvas.round_fill(save, px(5.0), if save_lit { mix(c.text, 0xFFFFFF, 60) } else { c.text }, 255);
                self.canvas.text(&mut self.fonts.side_small, label, (save.x + px(8.0)) as f32, save.y + (bh - dh) / 2, c.side, save);
                self.side_hits.push((save, SideHit::WsSave(wi)));
                let rv = Rect { x: save.x - px(4.0) - bh, y: save.y, w: bh, h: bh };
                let rv_lit = lit == Some(SideHit::WsRevert(wi));
                if rv_lit {
                    self.canvas.round_fill(rv, px(5.0), mix(c.side, c.text, 30), 255);
                }
                self.canvas.ring(rv, px(5.0), 1, c.edge);
                self.canvas.icon_in(icons::RESTART, rv, px(12.0), if rv_lit { c.text } else { c.dim });
                self.side_hits.push((rv, SideHit::WsRevert(wi)));
                right = rv.x - px(8.0);
            } else if i < 9 {
                let label = format!("Alt {}", i + 1);
                let lw = self.fonts.side_small.width(&label) + px(10.0);
                let chip = Rect { x: right - lw, y: y + (row_h - dh - px(4.0)) / 2, w: lw, h: dh + px(4.0) };
                self.canvas.ring(chip, px(4.0), 1, c.edge);
                self.canvas.text(&mut self.fonts.side_small, &label, (chip.x + px(5.0)) as f32, chip.y + px(2.0), if here { c.dim } else { c.faint }, chip);
                right = chip.x - px(8.0);
            }
            // Being renamed here: the field where its name is.
            let renaming = wi.and_then(|wi| self.workspaces.get(wi)).map(|ws| super::inline::Target::Workspace(ws.id)).filter(|t| self.inline.as_ref().is_some_and(|i| i.target == *t && i.side));
            if let Some(target) = renaming {
                self.draw_inline(target, nx, y + (row_h - nh) / 2, (right - nx).max(0), true, clip);
                continue;
            }
            // Its name, a draft's dot after it; then its folder, dim.
            let ink = if here { c.text } else { c.dim };
            let dot_room = if draft { px(14.0) } else { 0 };
            let nw = self.fonts.side.width(name).min((right - nx - dot_room).max(0));
            let after = self.canvas.text_fit(&mut self.fonts.side, name, nx, y + (row_h - nh) / 2, nw, ink, clip);
            if draft {
                let dd = px(6.0);
                self.canvas.round_fill(Rect { x: after + px(6.0), y: y + (row_h - dd) / 2, w: dd, h: dd }, dd / 2, c.text, 255);
            } else {
                let folder = match d {
                    FootDot::Here(wi) => {
                        let ws = &self.workspaces[*wi];
                        self.panes.get(&ws.focus).and_then(|p| p.pty.cwd()).and_then(|c| c.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_default()
                    }
                    FootDot::There(..) => self.dot_cwds(*d).first().and_then(|c| std::path::Path::new(c).file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_default(),
                };
                let fx = after + px(8.0);
                if !folder.is_empty() && fx < right {
                    self.canvas.text_fit(&mut self.fonts.side_small, &folder, fx, y + (row_h - dh) / 2, (right - fx).max(0), c.faint, clip);
                }
            }
        }
        self.side_clip_end(clip_rows);
        // A line, and the terminals under it; the line is dragged to give
        // the one more room, the other less.
        let y = rows_top + rows_h + px(6.0);
        let held = matches!(self.drag, Some(Drag::SideSplit));
        let lit = held || self.side_split_lit;
        self.canvas.fill(Rect { x: pad + px(6.0), y, w: inner_w - px(12.0), h: 1 }, if lit { c.dim } else { c.edge });
        self.side_split = Some((Rect { x: 0, y: y - px(4.0), w: w - 1, h: px(9.0) }, rows_top, room));
        self.side_scrollbar(true, rows_top, rows_h, w);
        y + px(6.0)
    }

    /// A part of the sidebar that scrolls (from `top`, `h` tall, scrolled
    /// `scroll` of `max`): while the pointer is over the sidebar, a thin
    /// rounded thumb at its right edge saying where in it you are and how
    /// much of it shows. Nothing when it all fits.
    fn side_scrollbar(&mut self, ws: bool, top: i32, h: i32, w: i32) {
        let (scroll, max) = if ws { (self.side_ws_scroll, self.side_ws_scroll_max) } else { (self.side_scroll, self.side_scroll_max) };
        if max <= 0 || h <= 0 {
            return;
        }
        let thumb = ((h as i64 * h as i64) / (h + max) as i64) as i32;
        let thumb = thumb.max(self.px(24.0)).min(h);
        let y = top + ((h - thumb) as i64 * scroll as i64 / max as i64) as i32;
        // Grabbed by a strip wider than it is drawn, along the edge.
        let track = Rect { x: w - 1 - self.px(12.0), y: top, w: self.px(12.0), h };
        self.side_bars.push(SideBar { ws, track, thumb: Rect { y, h: thumb, ..track } });
        let held = matches!(self.drag, Some(Drag::SideBar { ws: d, .. }) if d == ws);
        if !self.side_hovered && !held {
            return;
        }
        // Under the pointer, or held: wider, and a step brighter.
        let (px, py) = self.pointer;
        let near = held || track.contains(px, py);
        let c = self.cur_theme.chrome();
        let bw = self.px(if near { 6.0 } else { 4.0 });
        let r = Rect { x: w - 1 - bw - self.px(3.0), y, w: bw, h: thumb };
        self.canvas.round_fill(r, bw / 2, mix(c.side, c.text, if near { 110 } else { 60 }), 255);
    }

    /// A press on a sidebar scrollbar: its thumb held where it was grabbed,
    /// or, on the track, the thumb brought there first. True when it was on one.
    pub(super) fn side_bar_press(&mut self, x: i32, y: i32) -> bool {
        let Some(bar) = self.side_bars.iter().find(|b| b.track.contains(x, y)).copied() else { return false };
        let grab = if bar.thumb.contains(x, y) { y - bar.thumb.y } else { bar.thumb.h / 2 };
        self.drag = Some(Drag::SideBar { ws: bar.ws, grab });
        self.side_bar_drag(y);
        true
    }

    /// The held thumb dragged to `y`: the part it is in scrolled to match.
    pub(super) fn side_bar_drag(&mut self, y: i32) {
        let Some(Drag::SideBar { ws, grab }) = self.drag else { return };
        let Some(bar) = self.side_bars.iter().find(|b| b.ws == ws).copied() else { return };
        let room = (bar.track.h - bar.thumb.h).max(1);
        let max = if ws { self.side_ws_scroll_max } else { self.side_scroll_max };
        let to = ((y - grab - bar.track.y).clamp(0, room) as i64 * max as i64 / room as i64) as i32;
        let scroll = if ws { &mut self.side_ws_scroll } else { &mut self.side_scroll };
        if *scroll != to {
            *scroll = to;
        }
        self.side_dirty = true;
        self.redraw();
    }

    /// Before drawing the rows of a part that scrolls (`region`, `w` wide):
    /// what is just above and below it kept, for side_clip_end to put back,
    /// so that a row only partly in it shows cut at its edge (not left out)
    /// without drawing over what is round it.
    fn side_clip_begin(&mut self, region: Rect) -> SideClip {
        let spill = self.px(48.0);
        let above = self.canvas.save(Rect { x: 0, y: region.y - spill, w: region.x + region.w + 1, h: spill });
        let below = self.canvas.save(Rect { x: 0, y: region.y + region.h, w: region.x + region.w + 1, h: spill });
        SideClip { region, above, below, hits: self.side_hits.len() }
    }

    /// After: what was round the part put back, and the rows' hits only
    /// where they show.
    fn side_clip_end(&mut self, c: SideClip) {
        self.canvas.restore(&c.above);
        self.canvas.restore(&c.below);
        let r = c.region;
        let mut i = c.hits;
        while i < self.side_hits.len() {
            let h = self.side_hits[i].0;
            let (y0, y1) = (h.y.max(r.y), (h.y + h.h).min(r.y + r.h));
            if y1 <= y0 {
                self.side_hits.remove(i);
                continue;
            }
            self.side_hits[i].0 = Rect { y: y0, h: y1 - y0, ..h };
            i += 1;
        }
    }

    /// A workspace row and the gap under it, as draw_side_workspaces has it.
    fn ws_row_step(&self) -> i32 {
        self.fonts.side.height + self.px(12.0) + self.px(2.0)
    }

    /// Between the workspaces' room and the terminals': the line, and the
    /// List | Projects row.
    fn side_between(scale: f32) -> i32 {
        let px = |v: f32| (v * scale).round() as i32;
        px(13.0) + 1 + px(28.0) + px(10.0)
    }

    /// Whether (`x`, `y`) is on the line between the sidebar's workspaces
    /// and its terminals, where it is dragged from.
    pub(super) fn side_split_at(&self, x: i32, y: i32) -> bool {
        self.side_shown() && x < self.sidebar_w() && self.side_split.is_some_and(|(r, _, _)| r.contains(x, y))
    }

    /// The line dragged to `y`: the workspaces given the room above it,
    /// as a share of the two's (kept as that when the window is resized).
    pub(super) fn side_split_drag_to(&mut self, y: i32) {
        let Some((_, rows_top, room)) = self.side_split else { return };
        let to = (y - self.px(6.0) - rows_top) as f32 / room.max(1) as f32;
        self.side_ws_frac = Some(to.clamp(0.0, 1.0));
        self.side_dirty = true;
        self.redraw();
    }
}

/// The workspaces' room in the sidebar, and how far they scroll in it:
/// all `need` of it when that fits in their share of `room` (`frac`, else
/// two fifths), else that share; never less than a row (`step`), and three
/// terminals' rows (`term_row`) left below when it can be.
fn side_ws_room(need: i32, room: i32, step: i32, term_row: i32, frac: Option<f32>) -> (i32, i32) {
    let share = (room as f32 * frac.unwrap_or(0.4)) as i32;
    let most = (room - 3 * term_row).max(step);
    let h = need.min(share.clamp(step, most)).max(0);
    // Scrolled by the pixel, as any list; a row cut at either edge is drawn so.
    let max = (need - h).max(0);
    (h, max)
}

#[cfg(test)]
mod split_tests {
    use super::side_ws_room;

    #[test]
    fn workspaces_take_only_what_they_need_when_it_fits() {
        assert_eq!(side_ws_room(90, 600, 30, 20, None), (90, 0));
        assert_eq!(side_ws_room(90, 600, 30, 20, Some(0.9)), (90, 0));
    }

    #[test]
    fn many_workspaces_scroll_in_their_share() {
        // 20 rows of 30 in 600: two fifths, 240, the rest scrolled.
        assert_eq!(side_ws_room(600, 600, 30, 20, None), (240, 360));
        // Dragged to a tenth: 60.
        assert_eq!(side_ws_room(600, 600, 30, 20, Some(0.1)), (60, 540));
        // A share between rows: all of it, a row cut at the bottom.
        assert_eq!(side_ws_room(600, 600, 30, 20, Some(0.12)), (72, 528));
    }

    #[test]
    fn the_line_keeps_a_row_above_and_some_terminals_below() {
        assert_eq!(side_ws_room(600, 600, 30, 20, Some(0.0)).0, 30);
        assert_eq!(side_ws_room(600, 600, 30, 20, Some(1.0)).0, 540);
    }
}

impl App {

    /// A right click on a workspace's row: what can be done with it. Its
    /// name, mark and colors change at once; its layout is saved or put
    /// back here.
    pub(super) fn workspace_menu(&mut self, wi: usize) {
        use crate::palette::{Action, Item};
        let k = self.ws_machine(wi);
        let same: Vec<usize> = (0..self.workspaces.len()).filter(|&i| self.ws_machine(i) == k).collect();
        let at = same.iter().position(|&i| i == wi).unwrap_or(0);
        let draft = self.is_draft(wi);
        let c = |label: &str, hint: &str, action| Some(Item { label: label.into(), hint: hint.into(), action });
        // Words only, as every menu (DESIGN.md).
        let mut items = vec![c("Rename…", "", Action::WorkspaceRename(wi)), c("Icon and color…", "", Action::WorkspaceLook(wi)), None];
        if draft {
            items.extend([c("Save", "Ctrl Shift S", Action::WorkspaceSave(wi)), c("Revert to saved", "", Action::WorkspaceRevert(wi)), c("Save as new workspace", "", Action::WorkspaceSaveAsNew(wi)), None]);
        }
        if self.workspaces.get(wi).is_some_and(|w| self.layout_undo.get(&w.id).is_some_and(|u| !u.is_empty())) {
            items.extend([c("Undo layout change", "Ctrl Shift Z", Action::WorkspaceUndo(wi)), None]);
        }
        items.push(c("Duplicate", "", Action::WorkspaceDuplicate(wi)));
        if at > 0 {
            items.push(c(if self.ws_on_top() { "Move left" } else { "Move up" }, "", Action::WorkspaceMove(wi, -1)));
        }
        if at + 1 < same.len() {
            items.push(c(if self.ws_on_top() { "Move right" } else { "Move down" }, "", Action::WorkspaceMove(wi, 1)));
        }
        items.extend([None, c("Close workspace", if wi == self.current { "Ctrl W" } else { "" }, Action::WorkspaceDelete(wi))]);
        self.open_items_menu(items);
    }
}

impl App {
    /// A sidebar row under the pointer whose terminal a pane here shows:
    /// beside it, a card of that terminal as it is (its last lines, in its
    /// own font and colors), one slim line above them (its project and
    /// name, what it runs and for how long). Nothing else round it.
    pub(super) fn draw_side_preview(&mut self) {
        if !self.side_shown() || self.menu.is_some() || self.palette.is_some() || self.settings.is_some() || self.drag.is_some() {
            return;
        }
        let Some(SideHit::Pane(id)) = self.side_lit else { return };
        // Not yet: the pointer has to rest on the row a moment.
        if self.side_preview_due.is_none_or(|d| d > Instant::now()) {
            return;
        }
        let Some(row) = self.side_hits.iter().find(|(_, h)| *h == SideHit::Pane(id)).map(|(r, _)| *r) else { return };
        // A pane in the workspace you are in is in view already.
        let mut shown = Vec::new();
        self.ws().root.panes(&mut shown);
        if shown.contains(&id) {
            return;
        }
        // Its rows read afresh: not drawn here, they are not kept up to date
        // (and never were, in a workspace not yet gone to).
        if let Some(p) = self.panes.get_mut(&id) {
            let (term, lines, rows, cols) = (&mut p.term, &mut p.lines, p.rows as usize, p.cols as usize);
            term.update();
            lines.resize(rows, Vec::new());
            let mut row = Vec::new();
            term.rows(true, &[], &mut row, |y, cells, _| {
                if let Some(l) = lines.get_mut(y as usize) {
                    l.clear();
                    l.extend(cells.iter().take(cols).map(|c| if c.ch == '\0' { ' ' } else { c.ch }));
                }
            });
        }
        let Some(p) = self.panes.get(&id) else { return };
        let theme = p.theme;
        // Its last lines with anything on them, as many as fit.
        let mut lines: Vec<String> = p.lines.iter().map(|l| l.iter().collect::<String>().trim_end().to_string()).collect();
        while lines.last().is_some_and(|l| l.is_empty()) {
            lines.pop();
        }
        let keep = 14.min(lines.len());
        let lines: Vec<String> = lines.split_off(lines.len() - keep);
        let running = p.shell.running.as_ref().filter(|_| !p.shell.at_prompt).map(|(at, _, cmd)| (at.elapsed(), cmd.clone()));
        let label = self.terminal_label(id);
        let badge = self.badge_of(id).map(|(b, _)| b);
        let (cw, ch) = (self.fonts.cell_w, self.fonts.cell_h);
        let cols = lines.iter().map(|l| l.chars().count()).max().unwrap_or(0).clamp(40, 90) as i32;
        let pad = self.px(10.0);
        let head = self.fonts.small.height + self.px(12.0);
        let w = (cols * cw + 2 * pad).min(self.canvas.width - self.sidebar_w() - self.px(24.0));
        let h = head + keep.max(1) as i32 * ch + pad;
        let x = self.sidebar_w() + self.px(8.0);
        let y = row.y.min(self.canvas.height - h - self.px(8.0)).max(self.px(8.0));
        let r = Rect { x, y, w, h };
        let s = self.px(16.0);
        self.float_save(Rect { x: r.x - s, y: r.y - s, w: r.w + 2 * s, h: r.h + 2 * s });
        let c = self.cur_theme.chrome();
        self.canvas.panel(r, self.px(8.0), theme.bg, c.edge);
        // The slim line: its mark, project › name, then what runs and how long.
        let small = self.fonts.small.height;
        let ty = r.y + (head - small) / 2;
        let mut hx = r.x + pad;
        let dim = crate::canvas::mix(theme.bg, theme.fg, 140);
        if let Some(b) = &badge {
            let ih = self.px(12.0);
            self.canvas.icon_in(b.icon, Rect { x: hx, y: r.y + (head - ih) / 2, w: ih, h: ih }, ih, self.project_ink(&b));
            hx += ih + self.px(6.0);
            hx = self.canvas.text(&mut self.fonts.small, &b.name, hx as f32, ty, theme.fg, r) + self.px(5.0);
        }
        // Its own name after its project's, unless it is only that.
        let rest = badge.as_ref().map_or(label.clone(), |b| super::projects::without_project(&label, &b.name).to_string());
        if badge.as_ref().is_none_or(|b| rest != b.name) {
            if badge.is_some() {
                hx = self.canvas.text(&mut self.fonts.small, "›", hx as f32, ty, dim, r) + self.px(5.0);
            }
            hx = self.canvas.text_fit(&mut self.fonts.small, &rest, hx, ty, (r.x + r.w - pad - hx).max(0), theme.fg, r);
        }
        hx += self.px(10.0);
        if let Some((took, cmd)) = running {
            let secs = took.as_secs();
            let t = if secs >= 3600 { format!("{}h {}m", secs / 3600, secs / 60 % 60) } else if secs >= 60 { format!("{}m {}s", secs / 60, secs % 60) } else { format!("{secs}s") };
            self.canvas.text_fit(&mut self.fonts.small, &format!("{cmd} · {t}"), hx, ty, (r.x + r.w - pad - hx).max(0), dim, r);
        }
        self.canvas.fill(Rect { x: r.x + 1, y: r.y + head - 1, w: r.w - 2, h: 1 }, crate::canvas::mix(theme.bg, theme.fg, 30));
        // Its lines, in its font, in its own color.
        let body = Rect { x: r.x + pad, y: r.y + head, w: r.w - 2 * pad, h: r.h - head - pad / 2 };
        for (i, line) in lines.iter().enumerate() {
            let top = body.y + i as i32 * ch;
            for (col, chr) in line.chars().enumerate() {
                if chr == ' ' || col as i32 * cw >= body.w {
                    continue;
                }
                let g = self.fonts.glyph(chr, 0);
                self.canvas.glyph(&g, body.x + col as i32 * cw, top, theme.fg, body);
            }
        }
        self.damage.push(Rect { x: r.x - s, y: r.y - s, w: r.w + 2 * s, h: r.h + 2 * s });
    }

    /// What the sidebar shows that changes on its own (whether each
    /// pane's last command failed, its caption, whether it runs one), as one
    /// number: drawn again when it changes, and only then.
    /// Order-independent commutative hash over `self.panes` — zero heap
    /// allocations and zero sorting on every `about_to_wait` wakeup.
    pub(super) fn sidebar_moved(&mut self) -> bool {
        if !self.side_shown() {
            return false;
        }
        use std::hash::{Hash, Hasher};
        #[inline]
        fn mix64(mut x: u64) -> u64 {
            x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
            x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
            x ^ (x >> 31)
        }
        let mut panes_acc: u64 = 0;
        for (id, p) in &self.panes {
            let mut ph = std::collections::hash_map::DefaultHasher::new();
            let failed = p.shell.blocks.last().is_some_and(|b| b.exit.is_some_and(|e| e != 0));
            let running = p.shell.running.is_some() && !p.shell.at_prompt;
            (id, running, failed, p.caption.as_str()).hash(&mut ph);
            panes_acc = panes_acc.wrapping_add(mix64(ph.finish()));
        }
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (panes_acc, self.panes.len(), self.focused(), self.current).hash(&mut h);
        let sig = h.finish();
        let moved = sig != self.side_sig;
        self.side_sig = sig;
        moved
    }
}

/// A terminal as the sidebar lists it: its machine and name in that
/// machine's session; the pane here that shows it, if one does; what to
/// call it; what it runs now; and how it is (0 idle, 1 running, 2 failed).
#[derive(Clone)]
pub(super) struct SideTerm {
    pub k: usize,
    pub sid: u64,
    pub pane: Option<PaneId>,
    pub label: String,
    pub cmd: Option<String>,
    pub status: u8,
    /// Shown by a pane in the workspace you are in.
    pub here: bool,
    /// The project it is in, as a pane here last showed it.
    pub project: Option<super::projects::Project>,
    /// The workspace a pane of which shows it (the one you are in first).
    pub ws: Option<usize>,
    /// Its workspace's color and mark, drawn at its row's right, before its
    /// number (under Elsewhere, with the workspaces as tabs).
    pub mark: Option<(u32, Option<char>)>,
    /// The mark of the program it runs, when jot carries one: in its dot's
    /// place, gray.
    pub prog: Option<char>,
    /// When you were last in it ("4m", "2h"), at its row's right: Recent's.
    pub when: Option<String>,
}

impl App {
    /// Every terminal, for the sidebar: those panes here show, and those
    /// none does, in the order their sessions made them.
    pub(super) fn side_terminals(&self) -> Vec<SideTerm> {
        let mut out = Vec::new();
        for (wi, ws) in self.workspaces.iter().enumerate() {
            let mut ids = Vec::new();
            ws.root.panes(&mut ids);
            ids.retain(|id| !ws.spaces.contains(id));
            for id in &ids {
                let Some(p) = self.panes.get(id) else { continue };
                let (k, sid) = crate::mux::split_id(*id);
                let here = wi == self.current;
                // A terminal in two panes is one row, the pane here first.
                if let Some(t) = out.iter_mut().find(|t: &&mut SideTerm| (t.k, t.sid) == (k, sid)) {
                    if here && !t.here {
                        t.here = true;
                        t.pane = Some(*id);
                        t.ws = Some(wi);
                    }
                    continue;
                }
                let running = terminals::pane_running(p);
                let failed = running.is_none() && p.shell.blocks.last().is_some_and(|b| b.exit.is_some_and(|e| e != 0));
                let status = if running.is_some() { 1 } else if failed { 2 } else { 0 };
                let label = self.terminal_label(*id);
                let prog = running.as_deref().and_then(crate::canvas::icons::program_mark);
                let cmd = running.filter(|r| r.split_whitespace().next() != Some(label.as_str()) || r.contains(' '));
                let project = self.badge_of(*id).map(|(p, _)| p);
                super::projects::remember(k, sid, project.clone());
                out.push(SideTerm { k, sid, pane: Some(*id), label, cmd, status, here, project, ws: Some(wi), mark: None, prog, when: None });
            }
        }
        for f in self.free_terminals() {
            // As a pane here last showed it, while it still runs something,
            // or still does not, as then; the session's word only for one never
            // shown here, or one that has started or ended a program since.
            let seen = self.term_seen.get(&(f.k, f.sid)).filter(|s| f.running == (s.2 == 1));
            let (label, cmd, status) = match seen {
                Some((l, c, s)) => (l.clone(), c.clone(), *s),
                None => (f.label, None, u8::from(f.running)),
            };
            let seen_prog = if status == 1 { cmd.as_deref().or(Some(label.as_str())).and_then(crate::canvas::icons::program_mark) } else { None };
            out.push(SideTerm { k: f.k, sid: f.sid, pane: None, label: self.given_name(f.k, f.sid).unwrap_or(label), cmd, status, here: false, project: super::projects::remembered(f.k, f.sid), ws: None, mark: None, prog: seen_prog, when: None });
        }
        // One on its way into a pane, in no list for the moment: its row
        // stays where it is, as it was.
        for (k, spec, _) in &self.taking {
            for sid in spec.layout.as_ref().map(persist::ids_in_order).unwrap_or_default() {
                if out.iter().any(|t| (t.k, t.sid) == (*k, sid)) {
                    continue;
                }
                let Some((l, c, s)) = self.term_seen.get(&(*k, sid)) else { continue };
                out.push(SideTerm { k: *k, sid, pane: None, label: self.given_name(*k, sid).unwrap_or_else(|| l.clone()), cmd: c.clone(), status: *s, here: false, project: super::projects::remembered(*k, sid), ws: None, mark: None, prog: c.as_deref().and_then(crate::canvas::icons::program_mark), when: None });
            }
        }
        // By machine, then by number (one new since numbers were last given
        // at the end).
        out.sort_by_key(|t| (t.k, self.term_numbers.get(&(t.k, t.sid)).copied().unwrap_or(usize::MAX), t.sid));
        out
    }

    /// A terminal's row: one line, its dot, its name, what it runs dimmed,
    /// and at the right its number; a terminal no pane shows a shade
    /// quieter.
    #[allow(clippy::too_many_arguments)]
    fn side_term_row(&mut self, t: &SideTerm, y: i32, h: i32, x0: i32, w: i32, focused: bool, clip: Rect, focus_fill: u32, hover: u32) -> i32 {
        let c = self.cur_theme.chrome();
        let scale = self.scale;
        let px = |v: f32| (v * scale).round() as i32;
        let row = Rect { x: x0, y, w, h };
        let hit = match t.pane {
            Some(id) => SideHit::Pane(id),
            None => SideHit::Free(t.k, t.sid),
        };
        if focused {
            self.canvas.round_fill(row, px(6.0), focus_fill, 255);
        } else if self.side_lit == Some(hit) || self.side_lit == Some(SideHit::Kill(t.k, t.sid)) {
            self.canvas.round_fill(row, px(6.0), hover, 255);
        }
        let d = px(6.0);
        let dot = match t.status {
            1 => 0x3DBB7E,
            2 => 0xE5484D,
            _ => mix(c.side, c.text, 60),
        };
        let mut x = row.x + px(10.0);
        // Running a program jot knows: its mark, gray, where the dot would
        // be. Else in a project: its mark, in its color.
        if let Some(m) = t.prog {
            let ih = px(16.0);
            self.canvas.icon_in(m, Rect { x: x - px(3.0), y: y + (h - ih) / 2, w: ih, h: ih }, ih, if focused { c.text } else { c.dim });
            x += ih - px(3.0) + px(8.0);
        } else if let Some(pr) = &t.project {
            let ih = px(16.0);
            let tone = if !pr.colored { c.dim } else if self.cur_theme.dark { mix(pr.color, 0xFFFFFF, 40) } else { pr.color };
            self.canvas.icon_in(pr.icon, Rect { x: x - px(3.0), y: y + (h - ih) / 2, w: ih, h: ih }, ih, tone);
            x += ih - px(3.0) + px(8.0);
        } else {
            self.canvas.round_fill(Rect { x, y: y + (h - d) / 2, w: d, h: d }, d / 2, dot, 255);
            x += d + px(10.0);
        }
        // At the right: its number, which stays with it whatever pane shows
        // it; ringed when a pane here shows it.
        let mut right = row.x + row.w - px(8.0);
        // The pointer on the row: × at its far right, the terminal ended in
        // a click (asked first when it runs a command).
        let kill = SideHit::Kill(t.k, t.sid);
        if self.side_lit == Some(hit) || self.side_lit == Some(kill) {
            let kb = Rect { x: row.x + row.w - px(4.0) - px(22.0), y: y + (h - px(20.0)) / 2, w: px(22.0), h: px(20.0) };
            let on = self.side_lit == Some(kill);
            if on {
                self.canvas.round_fill(kb, px(4.0), mix(c.side, c.text, 30), 255);
            }
            self.canvas.icon_in(icons::CLOSE, kb, px(12.0), if on { c.text } else { c.dim });
            self.side_hits.push((kb, kill));
            right = kb.x - px(4.0);
        }
        if let Some(n) = self.term_numbers.get(&(t.k, t.sid)) {
            let badge = n.to_string();
            let sh = self.fonts.side_small.height;
            // All the same width, the number in the middle, so that they line up.
            let tw = self.fonts.side_small.width(&badge);
            let bw = (tw + px(10.0)).max(px(22.0));
            let chip = Rect { x: right - bw, y: y + (h - sh - px(4.0)) / 2, w: bw, h: sh + px(4.0) };
            if t.here {
                self.canvas.ring(chip, px(4.0), 1, mix(c.side, c.text, 40));
            }
            let color = if focused { c.text } else if t.here { c.dim } else { mix(c.side, c.dim, 160) };
            self.canvas.text(&mut self.fonts.side_small, &badge, (chip.x + (bw - tw) / 2) as f32, chip.y + px(2.0), color, clip);
            right = chip.x - px(6.0);
        }
        // When you were last in it (Recent's).
        if let Some(when) = &t.when {
            let dh = self.fonts.side_small.height;
            let ww = self.fonts.side_small.width(when);
            self.canvas.text(&mut self.fonts.side_small, when, (right - ww) as f32, y + (h - dh) / 2, c.faint, clip);
            right -= ww + px(8.0);
        }
        // Its workspace's mark, under Elsewhere: whose it is.
        if let Some((color, mark)) = t.mark {
            let s = px(12.0);
            self.glass_tile(Rect { x: right - s, y: y + (h - s) / 2, w: s, h: s }, color, mark);
            right -= s + px(8.0);
        }
        let nh = self.fonts.side.height;
        // Being renamed: the field where its name is.
        if self.draw_inline(super::inline::Target::Terminal(t.k, t.sid), x, y + (h - nh) / 2, (right - x - self.px(6.0)).max(0), true, clip).is_some() {
            self.side_hits.push((row, hit));
            return y + h;
        }
        let shown = t.pane.is_some();
        let name_color = if focused { c.text } else if shown { c.dim } else { mix(c.side, c.dim, 200) };
        let room = right - x;
        // Its project's name first, then the rest of its own name dim (the
        // name without the project's in front of it; nothing more when that
        // is all its name is). What it runs is not said: what a terminal is,
        // is its project.
        let (lead, rest) = match &t.project {
            Some(pr) => {
                let rest = super::projects::without_project(&t.label, &pr.name);
                (pr.name.clone(), if rest == pr.name { String::new() } else { rest.to_string() })
            }
            None => (t.label.clone(), String::new()),
        };
        let nw = self.fonts.side.width(&lead).min(room.max(0));
        let after = self.canvas.text_fit(&mut self.fonts.side, &lead, x, y + (h - nh) / 2, nw, name_color, clip);
        if !rest.is_empty() {
            let dh = self.fonts.side_small.height;
            let x2 = after + px(8.0);
            self.canvas.text_fit(&mut self.fonts.side_small, &rest, x2, y + (h - dh) / 2, (right - x2).max(0), c.faint, clip);
        }
        self.side_hits.push((row, hit));
        y + h
    }
}

impl App {
    /// A right click on a terminal's row: what can be done with it.
    pub(super) fn sidebar_menu(&mut self) -> bool {
        use crate::palette::{Action, Item};
        let (x, y) = self.pointer;
        if x >= self.sidebar_w() {
            return false;
        }
        let c = |label: &str, hint: &str, action| Some(Item { label: label.into(), hint: hint.into(), action });
        match self.side_hit_at(x, y) {
            Some(hit @ (SideHit::Free(..) | SideHit::Pane(_))) => {
                self.terminal_menu(hit);
                true
            }
            Some(SideHit::Workspace(super::foot::FootDot::Here(wi)) | SideHit::WsSave(wi) | SideHit::WsRevert(wi)) => {
                self.workspace_menu(wi);
                true
            }
            // A machine: a new terminal on it; reached again, or taken out
            // of the sidebar; the terminals on it no pane shows, ended.
            Some(SideHit::Machine(k)) => {
                let up = self.machines.get(k).is_some_and(|m| m.client.connected());
                let added = self.machines.get(k).is_some_and(|m| m.added);
                let free = self.free_terminals().into_iter().filter(|f| f.k == k && !f.elsewhere).count();
                let mut items = vec![c("New terminal", "+", Action::NewTerminalOn(k))];
                if k > 0 && !up {
                    items.push(c("Reconnect", "", Action::Reconnect(k)));
                }
                if free > 0 {
                    items.push(None);
                    items.push(c(if free == 1 { "Kill hidden terminal" } else { "Kill hidden terminals" }, "", Action::KillFreeOn(k)));
                }
                if k > 0 && added {
                    items.push(None);
                    items.push(c("Remove", "", Action::RemoveMachine(k)));
                }
                self.open_items_menu(items);
                true
            }
            _ => false,
        }
    }
}

/// What side_clip_begin kept round a part that scrolls, and where its
/// rows' hits begin.
pub(super) struct SideClip {
    region: Rect,
    above: (Rect, Vec<u32>),
    below: (Rect, Vec<u32>),
    hits: usize,
}

/// A sidebar scrollbar as last drawn: which part it scrolls (the
/// workspaces, or the terminals), the strip along the edge it is grabbed
/// by, and its thumb in it.
#[derive(Clone, Copy, Debug)]
pub(super) struct SideBar {
    pub ws: bool,
    pub track: Rect,
    pub thumb: Rect,
}

/// A terminal's row held: where the press was, whether it has moved far
/// enough to be a drag, and the pane under the pointer and where on it.
#[derive(Clone, Copy, Debug)]
pub(super) struct SideCarry {
    pub hit: SideHit,
    pub from: (i32, i32),
    pub moving: bool,
    pub over: Option<(PaneId, dnd::Zone)>,
    /// Over the sidebar's list instead: where among its machine's rows it
    /// would go (the machine, and how many of its rows come before),
    /// and the line's height on screen.
    pub slot: Option<(usize, usize, i32)>,
}

impl App {
    /// A row clicked: a terminal no pane shows into the pane you are in (in
    /// a split beside it, with Ctrl), its own running on; a shown one gone
    /// to.
    pub(super) fn side_row_click(&mut self, hit: SideHit) {
        // Clicked twice: renamed where it is.
        let terminal = match hit {
            SideHit::Free(k, sid) => Some((k, sid)),
            SideHit::Pane(id) => Some(crate::mux::split_id(id)),
            _ => None,
        };
        if let Some((k, sid)) = terminal {
            if self.inline_click(super::inline::Target::Terminal(k, sid)) {
                return;
            }
        }
        match hit {
            SideHit::Free(k, sid) => {
                let place = match self.focused() {
                    Some(at) if self.mods.control_key() => terminals::Place::Split(at, Dir::Across, false),
                    Some(at) => terminals::Place::Peek(at),
                    None => terminals::Place::Beside,
                };
                self.take_terminal(k, sid, place);
            }
            // On screen here (it has a number): its pane is gone to, nothing
            // moves (Ctrl: shown again, in a split beside the pane you are
            // in, as a file is open in two editors). Shown in another
            // workspace of this window: shown in the pane you are in too
            // (Ctrl: beside it), as a terminal no pane shows would; the
            // pane there keeps it, and the layout stays.
            SideHit::Pane(id) => {
                let (k, sid) = crate::mux::split_id(id);
                let at = self.focused().filter(|at| self.ws().root.contains(*at));
                let here = self.views(id).into_iter().find(|v| self.ws().root.contains(*v));
                match (at, here) {
                    (Some(at), _) if self.mods.control_key() => self.take_terminal(k, sid, terminals::Place::Split(at, Dir::Across, false)),
                    (Some(at), None) => self.take_terminal(k, sid, terminals::Place::Peek(at)),
                    (at, Some(v)) => {
                        // A pane showing it in focus already stays so.
                        if !at.is_some_and(|a| crate::mux::base_id(a) == crate::mux::base_id(v)) {
                            self.set_focus(v);
                        }
                    }
                    (None, None) => {
                        if let Some(wi) = self.workspaces.iter().position(|w| w.root.contains(id)) {
                            self.go_to(wi);
                        }
                        self.set_focus(id);
                    }
                }
                self.full = true;
                self.redraw();
            }
            _ => {}
        }
    }

    /// A held row dragged: the pane under the pointer, and where on it.
    pub(super) fn side_drag_move(&mut self, x: i32, y: i32) {
        let Some(Drag::Side(mut c)) = self.drag else { return };
        if !c.moving && ((x - c.from.0).abs() + (y - c.from.1).abs()) < self.px(6.0) {
            return;
        }
        c.moving = true;
        let own = if let SideHit::Pane(id) = c.hit { Some(id) } else { None };
        c.over = self.pane_at(x, y).map(|(id, _)| id).or_else(|| self.space_at(x, y)).filter(|id| Some(*id) != own).and_then(|id| self.panes.get(&id).map(|p| (id, dnd::zone(p.rect, x, y))));
        // Over the list: a place among the rows, to move it to; not a pane.
        c.slot = if self.side_shown() && x < self.sidebar_w() { self.side_slot(c.hit, y) } else { None };
        if c.slot.is_some() {
            c.over = None;
        }
        self.drag = Some(Drag::Side(c));
        if let Some(w) = &self.window {
            w.set_cursor(CursorIcon::Grabbing);
        }
        self.full = true;
        self.redraw();
    }

    /// The row let go: on a pane, its terminal shown there (the middle) or
    /// beside it (an edge); where it was, a click.
    pub(super) fn side_drag_drop(&mut self, c: SideCarry) {
        if let Some(w) = &self.window {
            w.set_cursor(CursorIcon::Default);
        }
        // Let go in the list: moved there, and numbered again.
        if let (true, Some((k, at, _))) = (c.moving, c.slot) {
            self.move_terminal(c.hit, k, at);
            self.full = true;
            return self.redraw();
        }
        let Some((target, z)) = c.over.filter(|_| c.moving) else {
            if !c.moving {
                self.side_row_click(c.hit);
            }
            self.full = true;
            return self.redraw();
        };
        let (dir, before) = match z {
            dnd::Zone::Left => (Dir::Across, true),
            dnd::Zone::Right => (Dir::Across, false),
            dnd::Zone::Top => (Dir::Down, true),
            _ => (Dir::Down, false),
        };
        match c.hit {
            SideHit::Free(k, sid) => {
                let place = if z == dnd::Zone::Swap { terminals::Place::Into(target) } else { terminals::Place::Split(target, dir, before) };
                self.take_terminal(k, sid, place);
            }
            // A shown one, in the workspace you are in: moved, as a pane is
            // by its caption.
            SideHit::Pane(id) if self.ws().root.contains(id) && self.ws().root.contains(target) => {
                self.carry_drop(dnd::Carry { pane: id, from: c.from, moving: true, over: Some((target, z)) });
            }
            // Shown in another workspace here: shown here too, there (the
            // middle of a pane) or beside it (an edge), the pane there
            // keeping it.
            SideHit::Pane(id) if self.ws().root.contains(target) => {
                let (k, sid) = crate::mux::split_id(id);
                let place = if z == dnd::Zone::Swap { terminals::Place::Into(target) } else { terminals::Place::Split(target, dir, before) };
                self.take_terminal(k, sid, place);
            }
            hit => self.side_row_click(hit),
        }
        self.full = true;
        self.redraw();
    }

    /// Where a dragged row would land, shaded in the accent, and its name
    /// beside the pointer.
    pub(super) fn draw_side_carry(&mut self) {
        let Some(Drag::Side(c)) = self.drag else { return };
        if !c.moving {
            return;
        }
        // Where in the list it would go: a line between the rows.
        if let Some((_, _, ly)) = c.slot {
            let m = self.px(8.0);
            self.canvas.round_fill(Rect { x: m, y: ly - self.px(1.0), w: self.sidebar_w() - 2 * m, h: self.px(2.0).max(2) }, self.px(1.0), self.cur_accent, 255);
        }
        if let Some((target, z)) = c.over {
            if let Some(r) = self.panes.get(&target).map(|p| p.rect) {
                let r = dnd::zone_rect(r, z);
                let m = self.px(4.0);
                let inner = Rect { x: r.x + m, y: r.y + m, w: r.w - 2 * m, h: r.h - 2 * m };
                self.canvas.round_fill(inner, self.px(8.0), self.cur_accent, 70);
                self.canvas.ring(inner, self.px(8.0), self.px(2.0), self.cur_accent);
            }
        }
        let label = self.side_terminals().into_iter().find(|t| match c.hit {
            SideHit::Free(k, sid) => t.pane.is_none() && t.k == k && t.sid == sid,
            SideHit::Pane(id) => t.pane == Some(id),
            _ => false,
        });
        if let Some(t) = label {
            let ch = self.cur_theme.chrome();
            let h = self.fonts.side.height + self.px(12.0);
            let w = self.fonts.side.width(&t.label) + self.px(24.0);
            let r = Rect { x: (self.pointer.0 + self.px(14.0)).min(self.canvas.width - w - self.px(4.0)), y: self.pointer.1 + self.px(10.0), w, h };
            self.canvas.panel(r, self.px(7.0), ch.panel, self.cur_accent);
            let (tx, ty) = (r.x + self.px(12.0), r.y + self.px(6.0));
            self.canvas.text(&mut self.fonts.side, &t.label, tx as f32, ty, ch.text, r);
        }
        self.damage.push(Rect { x: 0, y: 0, w: self.canvas.width, h: self.canvas.height });
    }
}

impl App {
    /// The terminal a row is: its machine and its name there.
    fn side_term(hit: SideHit) -> Option<(usize, u64)> {
        match hit {
            SideHit::Free(k, sid) => Some((k, sid)),
            SideHit::Pane(id) => Some(crate::mux::split_id(id)),
            _ => None,
        }
    }

    /// Where among the rows of the carried terminal's machine a point
    /// (its height) falls: the machine, how many of its rows come before,
    /// and the height of the line between them. None off that machine's
    /// rows.
    fn side_slot(&self, hit: SideHit, y: i32) -> Option<(usize, usize, i32)> {
        let (k, _) = App::side_term(hit)?;
        // That machine's rows, top to bottom, as last drawn.
        let rows: Vec<Rect> = self.side_hits.iter().filter(|(_, h)| App::side_term(*h).is_some_and(|(rk, _)| rk == k)).map(|(r, _)| *r).collect();
        let (first, last) = (rows.first()?, rows.last()?);
        // A row's height of room above and below them still counts.
        if y < first.y - first.h || y > last.y + 2 * last.h {
            return None;
        }
        let at = rows.iter().position(|r| y < r.y + r.h / 2).unwrap_or(rows.len());
        let line = match rows.get(at) {
            Some(r) => r.y,
            None => last.y + last.h,
        };
        Some((k, at, line))
    }

    /// A terminal moved to place `at` among machine `k`'s rows: that
    /// machine's numbers given again in the new order, so the rest move up
    /// or down one (10 to place 2: it is 2, 2 to 9 are 3 to 10). Another
    /// machine's numbers do not change.
    fn move_terminal(&mut self, hit: SideHit, k: usize, at: usize) {
        let Some(t) = App::side_term(hit).filter(|(tk, _)| *tk == k) else { return };
        let mut order: Vec<(usize, u64)> = self.side_terminals().into_iter().filter(|r| r.k == k).map(|r| (r.k, r.sid)).collect();
        order.dedup();
        let Some(from) = order.iter().position(|o| *o == t) else { return };
        let mut numbers: Vec<usize> = order.iter().filter_map(|o| self.term_numbers.get(o).copied()).collect();
        numbers.sort_unstable();
        if numbers.len() != order.len() {
            return;
        }
        order.remove(from);
        let at = if at > from { at - 1 } else { at }.min(order.len());
        order.insert(at, t);
        // A session that numbers its terminals numbers them again, for every
        // window; else this window does.
        if self.session_numbers.contains_key(&k) {
            let numbers: Vec<(u64, u32)> = order.iter().zip(&numbers).map(|((_, sid), n)| (*sid, *n as u32)).collect();
            if let Some(m) = self.machines.get(k) {
                m.client.renumber(numbers);
            }
            return;
        }
        for (o, n) in order.into_iter().zip(numbers) {
            self.term_numbers.insert(o, n);
        }
        self.full = true;
        self.redraw();
    }
}

impl App {
    /// How machine `k` is kept among the folded: how it is reached, ""
    /// for this one.
    pub(super) fn fold_key(&self, k: usize) -> String {
        self.machines.get(k).and_then(|m| m.host.clone()).filter(|_| k > 0).unwrap_or_default()
    }

    /// Machine `k`'s terminals folded away in the sidebar, or back, and so
    /// kept.
    pub(super) fn fold_machine(&mut self, k: usize) {
        let key = self.fold_key(k);
        if !self.side_folded.remove(&key) {
            self.side_folded.insert(key);
        }
        persist::save_folded(&self.side_folded);
        self.full = true;
        self.redraw();
    }
}

impl App {
    /// What can be done with a terminal, from its row in the sidebar or its
    /// entry on the quake window's bar. One no pane here shows: opened, or
    /// killed. One a pane here shows: gone to, and its pane closed (the
    /// terminal running on) as well as the terminal killed.
    pub(super) fn terminal_menu(&mut self, hit: SideHit) {
        use crate::palette::{Action, Item};
        let c = |label: &str, hint: &str, action| Some(Item { label: label.into(), hint: hint.into(), action });
        match hit {
            SideHit::Free(k, sid) => {
                let mut items = vec![c("Open", "", Action::ShowTerminal(k, sid))];
                if !crate::quake_mode() {
                    items.push(c("Open to the side", "Ctrl click", Action::SplitTerminal(k, sid)));
                }
                items.extend([c("Open in new window", "", Action::OpenInNewWindow(k, sid)), None, c("Rename…", "", Action::RenameTerminal(k, sid)), None, c("Kill terminal", "", Action::KillFree(k, sid))]);
                self.open_items_menu(items);
            }
            SideHit::Pane(id) => {
                if let Some(wi) = self.workspaces.iter().position(|w| w.root.contains(id)) {
                    if wi != self.current {
                        self.go_to(wi);
                    }
                }
                self.set_focus(id);
                let (k, sid) = crate::mux::split_id(id);
                self.open_items_menu(vec![
                    c("Open to the side", "Ctrl click", Action::SplitTerminal(k, sid)),
                    c("Open in new window", "", Action::OpenInNewWindow(k, sid)),
                    None,
                    c("Rename…", "", Action::RenameTerminal(k, sid)),
                    c(self.state_label(&Action::Zoom).unwrap_or_default(), "Alt Shift F", Action::Zoom),
                    c("Minimize", "", Action::Minimize),
                    c("Pop out", "Alt Shift O", Action::PopOut),
                    None,
                    c("Close pane", "Alt X", Action::Close),
                    c("Kill terminal", "", Action::EndPane),
                ]);
            }
            _ => {}
        }
    }
}

impl App {
    /// Each terminal named so it can be told from the others, wherever they
    /// are listed (the sidebar, quake's tabs): what runs with its first word
    /// after it ("cargo build"); else its folder, with the one above it
    /// where one name stands for two folders (the same folder twice is told
    /// apart by the numbers). A name given by hand stays as given.
    pub(super) fn tell_apart(&self, terms: &mut [SideTerm]) {
        let given: Vec<bool> = terms.iter().map(|t| self.given_name(t.k, t.sid).is_some()).collect();
        let base: Vec<String> = terms
            .iter()
            .zip(&given)
            .map(|(t, g)| match (&t.cmd, g) {
                (Some(cmd), false) => {
                    let words: Vec<&str> = super::commands::without_cd(cmd).split_whitespace().take(2).collect();
                    let first = words.first().map(|w| w.rsplit('/').next().unwrap_or(w)).unwrap_or("");
                    match words.get(1).filter(|w| !w.starts_with('-')) {
                        Some(second) => format!("{first} {second}"),
                        None => first.to_string(),
                    }
                }
                _ => t.label.clone(),
            })
            .collect();
        let cwds: Vec<Option<String>> = terms
            .iter()
            .zip(&given)
            .map(|(t, g)| t.pane.filter(|_| t.cmd.is_none() && !g).and_then(|p| self.panes.get(&p)).and_then(|p| p.pty.cwd()).map(|c| crate::persist::shorten(&c)))
            .collect();
        for i in 0..terms.len() {
            let n = &base[i];
            let apart = cwds[i].as_ref().is_some_and(|path| (0..terms.len()).any(|j| j != i && base[j] == *n && cwds[j].as_ref().is_some_and(|o| o != path)));
            let parts: Vec<&str> = cwds[i].as_deref().unwrap_or("").trim_end_matches('/').rsplit('/').take(2).collect();
            terms[i].label = if apart && parts.len() == 2 { format!("{}/{}", parts[1], parts[0]) } else { n.clone() };
        }
    }
}

impl App {
    /// A press on a row's ×: its terminal ended, every pane showing it
    /// with it (in whichever workspace); asked first when it runs a
    /// command. True when it was one.
    pub(super) fn side_kill_click(&mut self, event_loop: &ActiveEventLoop) -> bool {
        let (x, y) = self.pointer;
        if x >= self.sidebar_w() {
            return false;
        }
        let Some(SideHit::Kill(k, sid)) = self.side_hit_at(x, y) else { return false };
        let running = self.side_terminals().into_iter().find(|t| t.k == k && t.sid == sid && t.status == 1).map(|t| t.cmd.unwrap_or(t.label));
        match running {
            Some(cmd) => {
                use crate::palette::{Action, Item};
                self.open_items_menu(vec![Some(Item { label: format!("Kill it, and {cmd}"), hint: "it is running".into(), action: Action::KillTerm(k as u64, sid) })]);
            }
            None => self.kill_term_now(k, sid, event_loop),
        }
        self.side_lit = None;
        self.side_dirty = true;
        self.redraw();
        true
    }

    /// Terminal (`k`, `sid`) ended: each pane of this window showing it
    /// closed with it; one no pane shows, ended in its session.
    pub(in crate::app) fn kill_term_now(&mut self, k: usize, sid: u64, event_loop: &ActiveEventLoop) {
        let base = crate::mux::app_id(k, sid);
        let views: Vec<PaneId> = self.panes.keys().copied().filter(|id| crate::mux::base_id(*id) == base).collect();
        if views.is_empty() {
            return self.kill_free(k, sid);
        }
        for id in views {
            if let Some(p) = self.panes.get_mut(&id) {
                p.pty.end = true;
            }
            self.close(id, event_loop);
        }
    }
}
