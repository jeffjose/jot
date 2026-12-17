//! jot's own title bar, in place of the desktop's (whose font and look
//! jot cannot choose: Xfwm's on Xubuntu, the frame's on GNOME): a slim bar
//! in the sidebar's ground and the interface font, the workspace (its
//! color, its name) and the folder of the pane you are in, and the
//! window's buttons at the right, borderless, in Solar's line icons.
//! Dragged, it moves the window; double-clicked, it maximizes it. The
//! edges resize it (edges.rs). `title-bar = "system"` in the config gives
//! the desktop's bar back.

use super::*;
use crate::canvas::icons;

/// What can be pressed in the bar.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum TitleHit {
    /// The sidebar, shown or tucked away: here, where it never moves.
    Sidebar,
    /// The workspace's chip: the switcher, down from it.
    Workspace,
    /// The machine's chip, before the tabs: the machines, down from it.
    Machine,
    /// A workspace's tab: gone to; its menu on a right click; dragged,
    /// moved among the others.
    Tab(super::foot::FootDot),
    /// The × on a tab, the pointer on it: the workspace closed, once you
    /// say so.
    TabClose(super::foot::FootDot),
    /// Files going to or coming from other machines (transfers.rs).
    Transfers,
    /// The roamer, brought up or put away.
    Roamer,
    /// One of jot's own panels (panel.rs), by its place among PANELS.
    Panel(u8),
    /// A newer jot installed: restart (update.rs).
    Update,
    /// Go to anything: the palette.
    Find,
    /// + after the tabs: a new workspace.
    NewWorkspace,
    Minimize,
    Maximize,
    Close,
}

/// The bar's state between frames.
#[derive(Default)]
pub struct TitleBar {
    /// Its buttons, where they were drawn.
    pub(super) hits: Vec<(Rect, TitleHit)>,
    /// The button under the pointer.
    lit: Option<TitleHit>,
    /// Signature hash of what it said when last drawn: drawn again when that changes.
    said: u64,
    /// When it was last pressed, for a double click.
    pressed: Option<Instant>,
    /// A tab held: its workspace (by id), where it was pressed, whether
    /// it has been dragged yet, and how far into the tab it was taken (it
    /// follows the pointer by that).
    drag: Option<(u64, i32, bool, i32)>,
    /// A tab closed with the pointer, as Chrome does: the tabs kept as
    /// wide as they were while the pointer stays on the bar, so the next
    /// one's × comes under it (close, close, close), or after the last one
    /// wider, so the × of the one before it does; one added with the +, as
    /// narrow as keeps the + under the pointer (Row). Let go when the
    /// pointer leaves, the tabs then as wide as they would be.
    frozen: Option<Widths>,
    /// Held so by the +, which stays where it is for every click after.
    pinned: bool,
    /// The tabs as last laid out, to work out what to hold them at.
    row: Row,
    /// Each tab's place as last laid out and as last drawn, by workspace
    /// (TabKey), and a slide under way from where they were drawn: a tab
    /// closed or opened, or the tabs let go, they move to their new places.
    targets_was: Vec<(TabKey, Rect)>,
    drawn_was: Vec<(TabKey, Rect)>,
    anim: Option<Slide>,
    /// What each tab looked like and where the + was, as last drawn, and
    /// those closed still narrowing away: for the next slide to start from.
    faces_was: Vec<Face>,
    gone_was: Vec<Gone>,
    plus_was: i32,
    width_was: i32,
    /// The tabs scrolled sideways, more of them than fit (as Chrome's are,
    /// with the wheel): how far, how far they can go, where they are drawn,
    /// and the workspace last brought into view (the one you are in kept
    /// in sight as it changes, Ctrl Tab too).
    scroll: i32,
    scroll_max: i32,
    strip: Rect,
    shown: Option<u64>,
}

/// A tab, whatever its place: a workspace here by its id, one a machine
/// holds by the machine and its place in the listing.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum TabKey {
    Here(u64),
    There(usize, usize),
}

/// A tab's looks, kept to draw it as it goes once its workspace is closed.
#[derive(Clone)]
struct Face {
    key: TabKey,
    name: String,
    color: u32,
    mark: Option<char>,
    here: bool,
}

/// A tab closed, narrowing away: from where it was, to nothing at `to`.
#[derive(Clone)]
struct Gone {
    face: Face,
    from: Rect,
    to: i32,
}

/// The tabs on their way: since when, from where, those going, and where
/// the + was.
struct Slide {
    at: Instant,
    from: Vec<(TabKey, Rect)>,
    gone: Vec<Gone>,
    plus: i32,
}

/// How wide the tabs are: each, and how many of the first are a pixel wider,
/// so that all of them end just where they should (rounded off alone, a few
/// pixels went at each click, and the + or the × from under the pointer).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
struct Widths {
    each: i32,
    more: i32,
}

impl Widths {
    fn of(&self, i: i32) -> i32 {
        self.each + i32::from(i < self.more)
    }

    /// Where tab `i` begins, from the first.
    fn at(&self, i: i32, gap: i32) -> i32 {
        i * (self.each + gap) + i.min(self.more)
    }
}

/// The tabs in a row: how many, how wide each, how wide all of them are
/// and have room for, and the bounds on a tab's width.
#[derive(Clone, Copy, Default)]
struct Row {
    n: i32,
    even: Widths,
    total: i32,
    room: i32,
    gap: i32,
    widest: i32,
    least: i32,
}

impl Row {
    /// How wide `n` tabs are to fill what these take up.
    fn fill(&self, n: i32) -> Widths {
        let all = self.total.min(self.room) + self.gap;
        Widths { each: all / n.max(1) - self.gap, more: all % n.max(1) }
    }

    /// How wide to hold the tabs once one is closed with the pointer: as
    /// they are, the next one's × coming under it; after the last, so the
    /// rest end where it did and the × of the one before it does (C1 on the
    /// "jot: not built yet" canvas). With one left there is no × to bring.
    fn closed(&self, last: bool) -> Widths {
        let fill = self.fill(self.n - 1);
        if last && self.n > 2 && fill.each >= self.least { fill } else { self.even }
    }

    /// How wide to hold the tabs once the + is clicked: where the new tab
    /// has no room of its own and the rest must narrow, so that the + stays
    /// under the pointer (it moved a little, and the new tab's × came where
    /// it was: the next click closed the tab). Widths `held` already, after a
    /// close, are kept while there is room. None: as wide as they would be.
    /// Once the + is `pinned` there it stays, as long as they can narrow.
    fn added(&self, held: bool, pinned: bool) -> Option<Widths> {
        if held && self.total + self.gap + self.even.each <= self.room {
            return Some(self.even);
        }
        let n = self.n + 1;
        let free = ((self.room + self.gap) / n - self.gap).min(self.widest);
        if free < self.least {
            return None;
        }
        let shift = (n * (free + self.gap) - self.gap).min(self.room) - self.total.min(self.room);
        let fill = self.fill(n);
        ((pinned || shift < free) && fill.each >= self.least).then_some(fill)
    }
}

/// How long tabs take to slide to their new places: jot's motion (ease.rs).
const TAB_SLIDE: Duration = super::ease::QUICK;

impl App {
    /// The bar's height: none with the desktop's bar, in the quake window,
    /// or full screen.
    pub(super) fn title_h(&self) -> i32 {
        let ours = !crate::quake_mode() && self.window.as_ref().is_some_and(|w| !w.is_decorated() && w.fullscreen().is_none());
        if ours {
            self.fonts.ui.height + self.px(16.0)
        } else {
            0
        }
    }

    pub(super) fn draw_titlebar(&mut self, full: bool) {
        // A phone has its header in the title bar's place (phone.rs).
        if self.phone.is_some() {
            return self.draw_phone(full);
        }
        let h = self.title_h();
        if h == 0 || self.workspaces.is_empty() {
            return;
        }
        // The pane you are in: what it said that wanted you, put away.
        if self.activity_seen() {
            self.side_dirty = true;
        }
        let maximized = self.window.as_ref().is_some_and(|w| w.is_maximized());
        let ws = self.ws();
        let name = ws.name.clone();
        let folder = self.panes.get(&ws.focus).and_then(|p| p.pty.cwd()).map(|c| persist::shorten(&c)).unwrap_or_default();
        let accent = self.cur_accent;
        let tabs = self.ws_on_top();
        let mark = if tabs { None } else { self.cur_mark() };
        let open_down = self.switcher.as_ref().is_some_and(|s| !s.up);
        // The workspace said once (5 on the "jot: pane header badge"
        // canvas, Workspaces page): at the foot. Here instead, what you are
        // looking at: the pane you are in, its project and its name. With no
        // foot bar, the workspace is said here after all.
        let once = self.foot_h() > 0;
        let looking = if once && !tabs { self.title_looking() } else { None };
        // Zero-alloc signature hash of everything that affects the title bar.
        let sig = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            name.hash(&mut h);
            folder.hash(&mut h);
            accent.hash(&mut h);
            mark.hash(&mut h);
            maximized.hash(&mut h);
            self.title.lit.hash(&mut h);
            self.canvas.width.hash(&mut h);
            open_down.hash(&mut h);
            looking.hash(&mut h);
            tabs.hash(&mut h);
            if tabs {
                let set = self.tab_set(self.foot_machine());
                set.len().hash(&mut h);
                for (d, n, c) in &set {
                    d.hash(&mut h);
                    n.hash(&mut h);
                    c.hash(&mut h);
                    let draft = matches!(d, super::foot::FootDot::Here(wi) if self.is_draft(*wi));
                    draft.hash(&mut h);
                }
                if let Some(i) = &self.inline {
                    true.hash(&mut h);
                    i.target.hash(&mut h);
                    i.field.text.hash(&mut h);
                    i.field.selection().hash(&mut h);
                } else {
                    false.hash(&mut h);
                }
                self.workspaces.len().hash(&mut h);
                for wi in 0..self.workspaces.len() {
                    self.ws_waiting(wi).hash(&mut h);
                }
                let sliding = self.title.anim.as_ref().filter(|s| s.at.elapsed() < TAB_SLIDE).map(|s| s.at.elapsed().as_millis());
                sliding.hash(&mut h);
                self.current.hash(&mut h);
                self.machine_name(self.foot_machine()).hash(&mut h);
                self.title.scroll.hash(&mut h);
                self.title.frozen.hash(&mut h);
            }
            self.cur_theme.bg.hash(&mut h);
            self.title.drag.filter(|d| d.2).map(|_| self.pointer.0).hash(&mut h);
            self.transfers_said().hash(&mut h);
            self.transfers.open.hash(&mut h);
            self.update.ready.hash(&mut h);
            self.update.restarting.hash(&mut h);
            self.panel.v.up.hash(&mut h);
            self.roamer_dot().hash(&mut h);
            (self.roam_beside() || self.roam_over()).hash(&mut h);
            h.finish().max(1)
        };
        if !full && sig == self.title.said {
            return;
        }
        self.title.said = sig;
        let c = self.cur_theme.chrome();
        let scale = self.scale;
        let px = move |v: f32| (v * scale).round() as i32;
        let bar = Rect { x: 0, y: 0, w: self.canvas.width, h };
        self.canvas.fill(bar, c.side);
        self.canvas.fill(Rect { x: 0, y: h - 1, w: bar.w, h: 1 }, c.edge);
        // The buttons, from the right: close, maximize, minimize.
        // Small, as Linear's and Vercel's are: 28 by 24, the icons 12.
        let (bw, bh) = (px(28.0), px(24.0).min(h - px(6.0)));
        let icon = px(14.0);
        let mut right = bar.w - px(8.0);
        self.title.hits.clear();
        for (hit, glyph) in [(TitleHit::Close, icons::CLOSE), (TitleHit::Maximize, if maximized { icons::WIN_RESTORE } else { icons::WIN_MAX }), (TitleHit::Minimize, icons::MINUS)] {
            let r = Rect { x: right - bw, y: (h - bh) / 2, w: bw, h: bh };
            let lit = self.title.lit == Some(hit);
            let color = match (hit, lit) {
                (TitleHit::Close, true) => {
                    self.canvas.round_fill(r, px(5.0), 0xE5484D, 46);
                    0xFF6B6F
                }
                (_, true) => {
                    self.canvas.round_fill(r, px(5.0), mix(c.side, c.text, 14), 255);
                    c.text
                }
                _ => c.dim,
            };
            self.canvas.icon_in(glyph, r, icon, color);
            self.title.hits.push((r, hit));
            right = r.x - px(1.0);
        }
        // At the far left: the sidebar's button, in one place whether the
        // sidebar is shown or not (not in the sidebar, which it hides, nor
        // in a pane's caption once it is hidden).
        let side = Rect { x: px(6.0), y: (h - bh) / 2, w: bw, h: bh };
        let side_lit = self.title.lit == Some(TitleHit::Sidebar);
        if side_lit {
            self.canvas.round_fill(side, px(5.0), mix(c.side, c.text, 14), 255);
        }
        self.canvas.icon_in(icons::SIDEBAR, side, px(16.0), if side_lit { c.text } else { c.dim });
        self.title.hits.push((side, TitleHit::Sidebar));
        let right = self.draw_title_panels(bar, right);
        let uh = self.fonts.ui.height;
        let ty = (h - uh) / 2;
        if tabs {
            let right = self.draw_title_right(bar, right);
            self.draw_title_tabs(bar, side.x + side.w + px(6.0), right - px(12.0));
            self.damage.push(bar);
            return;
        }
        if once {
            // Its project in the bar's ink, then › and the rest of its name
            // dimmer; nothing to click: the bar drags the window there.
            if let Some((project, rest)) = looking {
                let room = (right - px(12.0)).max(0);
                let mut x = side.x + side.w + px(8.0);
                if !project.is_empty() {
                    x = self.canvas.text_fit(&mut self.fonts.ui, &project, x, ty, (room - x).max(0), c.text, bar);
                    if !rest.is_empty() {
                        x = self.canvas.text(&mut self.fonts.ui, "›", (x + px(6.0)) as f32, ty, c.dim, bar) + px(6.0);
                    }
                }
                if !rest.is_empty() {
                    self.canvas.text_fit(&mut self.fonts.ui, &rest, x, ty, (room - x).max(0), if project.is_empty() { c.text } else { c.dim }, bar);
                }
            }
            self.damage.push(bar);
            return;
        }
        // Then the workspace as the foot bar has it at its left: its mark
        // on a square of its color, its name, the folder and a chevron, one
        // thing, which a click opens the switcher down from.
        let room = Rect { x: 0, y: 0, w: (right - px(12.0)).max(0), h };
        let ts = (bh - px(2.0)).max(uh);
        let x0 = side.x + side.w + px(4.0);
        let name_w = self.fonts.ui.width(&name).min((room.w - x0 - ts - px(10.0)).max(0));
        let fx = x0 + px(4.0) + ts + px(10.0) + name_w + px(10.0);
        let folder_w = if folder.is_empty() { 0 } else { self.fonts.ui.width(&folder).min((room.w - fx).max(0)) };
        let cih = px(12.0);
        let cx = if folder.is_empty() { fx - px(10.0) } else { fx + folder_w } + px(8.0);
        let area = Rect { x: x0, y: (h - bh) / 2, w: (cx + cih + px(8.0) - x0).max(0), h: bh };
        let lit = self.title.lit == Some(TitleHit::Workspace);
        let open = self.switcher.as_ref().is_some_and(|s| !s.up);
        if lit || open {
            self.canvas.round_fill(area, px(6.0), accent, if open { 110 } else { 70 });
        }
        self.mark_tile(Rect { x: x0 + px(4.0), y: (h - ts) / 2, w: ts, h: ts }, accent, mark, true);
        let nx = x0 + px(4.0) + ts + px(10.0);
        self.canvas.text_fit(&mut self.fonts.ui, &name, nx, ty, name_w, c.text, room);
        if !folder.is_empty() {
            self.canvas.text_fit(&mut self.fonts.ui, &folder, fx, ty, folder_w, c.dim, room);
        }
        self.canvas.icon_in(icons::CHEVRON_DOWN, Rect { x: cx, y: (h - cih) / 2, w: cih, h: cih }, cih, c.dim);
        self.title.hits.push((area, TitleHit::Workspace));
        self.damage.push(bar);
    }

    /// What the pane you are in is, as the title bar says it: its
    /// project's name, and the rest of its own name (the name given to its
    /// terminal, else the title its program sets), without the project's
    /// in front. Either may be empty; None with no pane.
    fn title_looking(&self) -> Option<(String, String)> {
        let id = self.ws().focus;
        let p = self.panes.get(&id)?;
        let (k, sid) = crate::mux::split_id(id);
        let caption = self.given_name(k, sid).unwrap_or_else(|| p.caption.clone());
        Some(match self.badge_of(id) {
            Some((pr, _)) => {
                let rest = super::projects::without_project(&caption, &pr.name);
                let rest = if rest == pr.name { String::new() } else { rest.to_string() };
                (pr.name, rest)
            }
            None => (String::new(), caption),
        })
    }

    /// The pointer over the bar: its button lit; the arrow, the hand on a
    /// button. True when it is over the bar.
    pub(super) fn title_hover(&mut self, x: i32, y: i32) -> bool {
        let over = y < self.title_h();
        // Off the bar: tabs held after a close let go, to grow into the room.
        if !over && self.title.frozen.take().is_some() {
            self.redraw();
        }
        let lit = if over { self.title.hits.iter().find(|(r, _)| r.contains(x, y)).map(|(_, h)| *h) } else { None };
        if lit != self.title.lit {
            self.title.lit = lit;
            self.redraw();
        }
        if over {
            if let Some(w) = &self.window {
                // The arrow over the window's own buttons too, as every desktop has it.
                w.set_cursor(CursorIcon::Default);
            }
        }
        over
    }

    /// The pointer gone from the window: no button lit.
    pub(super) fn title_leave(&mut self) {
        if self.title.lit.take().is_some() | self.title.frozen.take().is_some() {
            self.redraw();
        }
    }

    /// A tab held and the pointer moved: past the middle of the tab beside
    /// it, the two change places, as a browser's tabs do. True while one
    /// is held (the move is the tab's).
    pub(super) fn title_drag_move(&mut self, x: i32) -> bool {
        use super::foot::FootDot;
        let Some((id, from, moving, grab)) = self.title.drag else { return false };
        if !moving {
            if (x - from).abs() < self.px(5.0) {
                return true;
            }
            self.title.drag = Some((id, from, true, grab));
        }
        let Some(wi) = self.workspaces.iter().position(|w| w.id == id) else {
            self.title.drag = None;
            return true;
        };
        // The tabs as last drawn (none until drawn again after a move).
        let mut tabs: Vec<(Rect, usize)> = self.title.hits.iter().filter_map(|(r, h)| if let TitleHit::Tab(FootDot::Here(i)) = h { Some((*r, *i)) } else { None }).collect();
        tabs.sort_by_key(|(r, _)| r.x);
        let Some(at) = tabs.iter().position(|(_, i)| *i == wi) else { return true };
        // The tab as drawn, following the pointer: its edge past the middle
        // of the one beside it, the two change places.
        let mid = |r: &Rect| r.x + r.w / 2;
        let (left, right) = (x - grab, x - grab + tabs[at].0.w);
        let by = if tabs.get(at + 1).is_some_and(|(r, _)| right > mid(r)) {
            1
        } else if at > 0 && left < mid(&tabs[at - 1].0) {
            -1
        } else {
            0
        };
        if by != 0 {
            self.move_workspace(wi, by);
            // Where the tabs are is known again once drawn.
            self.title.hits.retain(|(_, h)| !matches!(h, TitleHit::Tab(_) | TitleHit::TabClose(_)));
        }
        // Drawn again where the pointer is: the tab follows it.
        self.full = true;
        self.redraw();
        true
    }

    /// A held tab let go. True when one was.
    pub(super) fn title_drag_end(&mut self) -> bool {
        let held = self.title.drag.take();
        // Put down in its place; what is lit found again as the pointer moves
        // (the tab under it now is another).
        if held.is_some_and(|d| d.2) {
            let (x, y) = self.pointer;
            self.title.lit = self.title.hits.iter().find(|(r, _)| r.contains(x, y)).map(|(_, h)| *h).filter(|h| matches!(h, TitleHit::Tab(_)));
            self.full = true;
            self.redraw();
        }
        held.is_some()
    }

    /// A press on the bar: its button done, or the window moved (dragged)
    /// or maximized (twice). True when it was on the bar.
    pub(super) fn title_press(&mut self, event_loop: &ActiveEventLoop) -> bool {
        let (x, y) = self.pointer;
        if y >= self.title_h() {
            return false;
        }
        let Some(w) = self.window.clone() else { return true };
        match self.title.hits.iter().find(|(r, _)| r.contains(x, y)).map(|(_, h)| *h) {
            Some(TitleHit::Sidebar) => self.toggle_sidebar(),
            Some(TitleHit::Workspace) => {
                let r = self.title.hits.iter().find(|(_, h)| *h == TitleHit::Workspace).map(|(r, _)| *r).unwrap_or_default();
                self.toggle_switcher(false, (r.x, r.y + r.h));
            }
            Some(TitleHit::Machine) => {
                let r = self.title.hits.iter().find(|(_, h)| *h == TitleHit::Machine).map(|(r, _)| *r).unwrap_or_default();
                self.toggle_hosts(r);
                return true;
            }
            // A tab: gone to; its name clicked twice, renamed there.
            Some(TitleHit::Tab(d)) => {
                if let super::foot::FootDot::Here(wi) = d {
                    let id = self.workspaces[wi].id;
                    if self.inline_click(super::inline::Target::Workspace(id)) {
                        return true;
                    }
                    // Held: dragged, it moves among the tabs.
                    let r = self.title.hits.iter().find(|(_, h)| *h == TitleHit::Tab(d)).map(|(r, _)| *r).unwrap_or_default();
                    self.title.drag = Some((id, x, false, x - r.x));
                }
                self.go_dot(d);
            }
            // Its ×: closed at once, nothing asked; its terminals run on.
            Some(TitleHit::TabClose(super::foot::FootDot::Here(wi))) => {
                // The tabs held as wide as they are, so the next × comes
                // under the pointer (TitleBar::frozen).
                self.title.frozen = Some(self.title.row.closed(self.last_tab(wi)));
                self.title.pinned = false;
                self.delete_workspace(wi, event_loop);
            }
            Some(TitleHit::TabClose(_)) => {}
            Some(TitleHit::NewWorkspace) => {
                let t = &mut self.title;
                let kept = t.frozen.is_some() && !t.pinned;
                t.frozen = t.row.added(kept, t.frozen.is_some() && t.pinned);
                t.pinned = t.frozen.is_some() && !(kept && t.frozen == Some(t.row.even));
                self.new_workspace();
            }
            Some(TitleHit::Find) => self.open_palette(),
            Some(TitleHit::Roamer) => self.roam_button(),
            Some(TitleHit::Panel(i)) => self.panel_toggle(super::panel::PANELS[(i as usize).min(2)]),
            Some(TitleHit::Update) => {
                self.update_card_toggle();
                return true;
            }
            Some(TitleHit::Transfers) => {
                self.transfers.open = !self.transfers.open;
                self.full = true;
                self.redraw();
                return true;
            }
            Some(TitleHit::Minimize) => w.set_minimized(true),
            Some(TitleHit::Maximize) => w.set_maximized(!w.is_maximized()),
            Some(TitleHit::Close) => {
                let t = Instant::now();
                crate::debuglog::log("quit: asked");
                self.save_scrollback();
                self.save();
                crate::debuglog::log(format!("quit: saved in {:?}", t.elapsed()));
                event_loop.exit();
            }
            None => {
                let twice = self.title.pressed.is_some_and(|t| t.elapsed() < Duration::from_millis(400));
                if twice {
                    self.title.pressed = None;
                    w.set_maximized(!w.is_maximized());
                } else {
                    self.title.pressed = Some(Instant::now());
                    let _ = w.drag_window();
                }
            }
        }
        self.full = true;
        self.redraw();
        true
    }
}

impl App {
    /// The workspaces as tabs across the bar, from `x0` to `x1` ("P5a" on
    /// the "jot: refresh, with Rex" canvas): first the machine whose they
    /// are, a chip that opens the machines; a line; then a tab each, its
    /// mark in Glass, its name, and on the one you are in its Alt key; one
    /// not as it was saved a dot after its name. + after them, a new one.
    /// Short of room, the tabs you are not in lose their names, their marks
    /// left.
    fn draw_title_tabs(&mut self, bar: Rect, x0: i32, x1: i32) {
        use super::foot::FootDot;
        let c = self.cur_theme.chrome();
        let scale = self.scale;
        let px = move |v: f32| (v * scale).round() as i32;
        let h = bar.h;
        // A tab being dragged: nothing lit under it (what was lit is behind).
        let lit = if self.title.drag.is_some_and(|d| d.2) { None } else { self.title.lit };
        let uh = self.fonts.ui.height;
        let ty = (h - uh) / 2;
        let hover = mix(c.side, c.text, 10);
        // The machine's chip.
        // Its badge, as its panes' headers have it (this machine's gray,
        // with the monitor), then the chevron ("jot: left panel" canvas,
        // Place-2).
        let k = self.foot_machine();
        let (ih, cih) = (px(16.0), px(12.0));
        let ch = px(24.0).min(h - px(6.0));
        let cw = px(4.0) + self.machine_badge_w(k) + px(6.0) + cih + px(8.0);
        let chip = Rect { x: x0, y: (h - ch) / 2, w: cw.min((x1 - x0).max(0)), h: ch };
        self.canvas.round_fill(chip, px(6.0), mix(c.side, c.text, if lit == Some(TitleHit::Machine) { 18 } else { 9 }), 255);
        let after = self.draw_machine_badge(k, chip.x + px(4.0), chip.y + ch / 2, bar);
        self.canvas.icon_in(icons::CHEVRON_DOWN, Rect { x: after + px(6.0), y: chip.y + (ch - cih) / 2, w: cih, h: cih }, cih, c.dim);
        // A machine that cannot be reached: a red dot on the chip.
        if self.any_down() {
            let d = px(6.0);
            self.canvas.round_fill(Rect { x: chip.x + chip.w - d - px(3.0), y: chip.y + px(3.0), w: d, h: d }, d / 2, 0xE5484D, 255);
        }
        self.title.hits.push((chip, TitleHit::Machine));
        // Go to anything (Ctrl K), beside it.
        let find = Rect { x: chip.x + chip.w + px(4.0), y: (h - px(24.0)) / 2, w: px(28.0), h: px(24.0) };
        let on = lit == Some(TitleHit::Find);
        if on {
            self.canvas.round_fill(find, px(5.0), mix(c.side, c.text, 14), 255);
        }
        self.canvas.icon_in(icons::SEARCH, find, ih, if on { c.text } else { c.dim });
        self.title.hits.push((find, TitleHit::Find));
        let line_x = find.x + find.w + px(6.0);
        self.canvas.fill(Rect { x: line_x, y: (h - px(16.0)) / 2, w: 1, h: px(16.0) }, c.edge);
        // The tabs.
        let set = self.tab_set(k);
        let marks = self.set_marks(&set);
        let th = px(26.0).min(h - px(4.0));
        let ts = px(16.0);
        let gap = px(6.0);
        let plus_w = px(24.0);
        let start = line_x + px(11.0);
        let room = (x1 - start - plus_w - gap).max(0);
        // A × at a named tab's right, shown with the pointer on the tab,
        // over the end of its name (no room kept for it: the tab stays as
        // wide): a workspace of this window's, while the machine has another
        // to go to.
        let mine = set.iter().filter(|(d, ..)| matches!(d, FootDot::Here(_))).count();
        let closes = |d: &FootDot| mine > 1 && matches!(d, FootDot::Here(_));
        let (xs, xpad) = (px(16.0), px(5.0));
        let renaming = |app: &App, d: &FootDot| match d {
            FootDot::Here(wi) => app.workspaces.get(*wi).map(|ws| super::inline::Target::Workspace(ws.id)).filter(|t| app.inline.as_ref().is_some_and(|i| i.target == *t)),
            FootDot::There(..) => None,
        };
        // Every tab as wide as the others, as Chrome has them: full width
        // while they fit, then all narrower together as there are more, the
        // names cut with …; at their narrowest, the rest scroll sideways
        // under the wheel (R3 on the "jot: not built yet" canvas): no
        // scrollbar, no "+N", a fade at either end where there are more.
        let n = set.len().max(1) as i32;
        let (widest, least) = (px(180.0), px(6.0) + ts + px(8.0) + px(40.0));
        let fits = (room + gap) / n - gap;
        // A tab just closed or added with the pointer: held as wide as that
        // asks, until the pointer leaves the bar (never wider than fits).
        let widths = self.title.frozen.filter(|f| f.each >= least && f.at(n, gap) - gap <= room).unwrap_or(Widths { each: fits.min(widest).max(least), more: 0 });
        let even = widths.each;
        let named = |_: usize| true;
        // At their narrowest, the one you are in wider, its name readable
        // beside its ×.
        let here_at = set.iter().position(|(d, ..)| *d == FootDot::Here(self.current));
        let wide = if even <= least { px(150.0).max(even) } else { even };
        let width = |i: usize| if Some(i) == here_at && wide > even { wide } else { widths.of(i as i32) };
        let total = (widths.at(n, gap) - gap + if here_at.is_some() { wide - even } else { 0 }).max(0);
        let seen = total.min(room);
        self.title.row = Row { n: set.len() as i32, even: widths, total, room, gap, widest, least };
        self.title.scroll_max = (total - room).max(0);
        // The one you are in brought into view as it changes (a click, Ctrl
        // Tab, a new one), the wheel free to take it out of sight after.
        let cur_id = self.workspaces.get(self.current).map(|w| w.id);
        if let Some(at) = here_at {
            if self.title.shown != cur_id || self.title.width_was != x1 {
                let (l, r) = (widths.at(at as i32, gap), widths.at(at as i32, gap) + wide);
                let edge = px(24.0).min((room - wide).max(0) / 2);
                if l - edge < self.title.scroll {
                    self.title.scroll = l - edge;
                } else if r + edge > self.title.scroll + room {
                    self.title.scroll = r + edge - room;
                }
                self.title.shown = cur_id;
            }
        }
        self.title.scroll = self.title.scroll.clamp(0, self.title.scroll_max);
        let scroll = self.title.scroll;
        // Each tab's place, then the tabs drawn: a tab held and dragged
        // last, over the others, where the pointer has it (its place left
        // empty for it), the others moving aside as it passes them.
        let mut x = start - scroll;
        let mut slots: Vec<(usize, Rect)> = Vec::new();
        for i in 0..set.len() {
            slots.push((i, Rect { x, y: (h - th) / 2, w: width(i), h: th }));
            x += width(i) + gap;
        }
        let mut end_x = start + seen + gap;
        // Moved since last laid out (a tab closed or opened, the tabs let
        // go): each slides from where it was drawn to its new place, eased
        // out, the + with them. A new one grows from nothing beside the tab
        // before it (A1 on the "jot: not built yet" canvas); one closed
        // narrows away. Not for a window resized, nor while a tab is
        // dragged.
        let key = |app: &App, d: &FootDot| match d {
            FootDot::Here(wi) => TabKey::Here(app.workspaces.get(*wi).map_or(0, |w| w.id)),
            FootDot::There(k, i) => TabKey::There(*k, *i),
        };
        let targets: Vec<(TabKey, Rect)> = slots.iter().map(|(i, r)| (key(self, &set[*i].0), *r)).collect();
        let dragging = self.title.drag.is_some_and(|d| d.2);
        if targets != self.title.targets_was {
            let resized = self.title.width_was != x1;
            let mut from = std::mem::take(&mut self.title.drawn_was);
            let mut gone = std::mem::take(&mut self.title.gone_was);
            // (Another machine's tabs in their place: nothing to follow.)
            let same = targets.iter().any(|(k, _)| from.iter().any(|(f, _)| f == k));
            self.title.anim = (!resized && !dragging && same).then(|| {
                let mut to = start - scroll;
                for (k, _) in &self.title.targets_was {
                    if let Some((_, r)) = targets.iter().find(|(t, _)| t == k) {
                        to = r.x + r.w + gap;
                    } else if let (Some((_, r)), Some(face)) = (from.iter().find(|(f, _)| f == k), self.title.faces_was.iter().find(|f| f.key == *k)) {
                        gone.push(Gone { face: face.clone(), from: *r, to });
                    }
                }
                let mut x = start - scroll;
                for (k, r) in &targets {
                    match from.iter().find(|(f, _)| f == k) {
                        Some((_, f)) => x = f.x + f.w + gap,
                        None => from.push((*k, Rect { x, w: 0, ..*r })),
                    }
                }
                Slide { at: Instant::now(), from, gone, plus: self.title.plus_was }
            });
            self.title.targets_was = targets.clone();
            self.title.width_was = x1;
        }
        // (FADE, not SNAP: a whole row moved with SNAP's jump and its hair
        // past the end is too much.)
        let slide = self.title.anim.take().filter(|s| s.at.elapsed() < TAB_SLIDE);
        let sliding = slide.is_some();
        if let Some(s) = slide {
            let e = super::ease::FADE.at(super::ease::through(s.at.elapsed()));
            let lerp = |a: i32, b: i32| a + ((b - a) as f32 * e).round() as i32;
            for (n, (_, r)) in slots.iter_mut().enumerate() {
                if let Some((_, f)) = s.from.iter().find(|(k, _)| *k == targets[n].0) {
                    *r = Rect { x: lerp(f.x, r.x), w: lerp(f.w, r.w), ..*r };
                }
            }
            end_x = lerp(s.plus, end_x);
            self.title.gone_was = s.gone.iter().map(|g| Gone { from: Rect { x: lerp(g.from.x, g.to), w: lerp(g.from.w, 0), ..g.from }, ..g.clone() }).collect();
            self.title.anim = Some(s);
            self.redraw();
        } else {
            self.title.gone_was.clear();
        }
        self.title.plus_was = end_x;
        // Where the tabs are seen: to the +, wherever that is by now.
        let strip = Rect { x: start, y: 0, w: (end_x - gap - start).clamp(0, room), h };
        self.title.strip = strip;
        self.title.drawn_was = slots.iter().zip(&targets).map(|((_, r), (k, _))| (*k, *r)).collect();
        self.title.faces_was = set.iter().enumerate().map(|(i, (d, name, color))| Face { key: key(self, d), name: name.clone(), color: *color, mark: marks.get(i).copied(), here: Some(i) == here_at }).collect();
        let held = self.title.drag.filter(|d| d.2).and_then(|(id, _, _, grab)| self.workspaces.iter().position(|w| w.id == id).map(|wi| (wi, grab)));
        let held_slot = held.and_then(|(wi, _)| slots.iter().position(|(i, _)| set[*i].0 == FootDot::Here(wi)));
        if let Some(s) = held_slot {
            let last = slots.remove(s);
            slots.push(last);
        }
        let clip_was = self.canvas.clip.replace(strip);
        let seen_part = |r: Rect| {
            let (a, b) = (r.x.max(strip.x), (r.x + r.w).min(strip.x + strip.w));
            Rect { x: a, w: (b - a).max(0), ..r }
        };
        // Those closed, under the rest, fading into the bar as they narrow.
        if sliding {
            let faded = self.title.anim.as_ref().map_or(255, |s| (255.0 * super::ease::FADE.at(super::ease::through(s.at.elapsed()))) as u32);
            for Gone { face, from: tab, .. } in self.title.gone_was.clone() {
                let clip = seen_part(tab);
                if clip.w <= 0 {
                    continue;
                }
                self.canvas.clip = Some(clip);
                self.canvas.round_fill(tab, px(7.0), mix(mix(c.side, c.text, if face.here { 36 } else { 9 }), c.side, faded), 255);
                self.glass_tile(Rect { x: tab.x + px(6.0), y: tab.y + (th - ts) / 2, w: ts, h: ts }, mix(face.color, c.side, faded), face.mark);
                let nx = tab.x + px(6.0) + ts + px(8.0);
                self.canvas.text_fit(&mut self.fonts.ui, &face.name, nx, ty, (tab.x + tab.w - nx - px(10.0)).max(0), mix(c.dim, c.side, faded), tab);
            }
            self.canvas.clip = Some(strip);
        }
        for (n, &(i, slot)) in slots.iter().enumerate() {
            let (d, name, color) = (&set[i].0, &set[i].1, set[i].2);
            let here = *d == FootDot::Here(self.current);
            let floating = held_slot.is_some() && n + 1 == slots.len();
            let tab = match held {
                Some((_, grab)) if floating => Rect { x: (self.pointer.0 - grab).clamp(start, (end_x - gap - slot.w).max(start)), ..slot },
                _ => slot,
            };
            // On its way and narrow still: nothing of it past its own edge.
            if sliding {
                let seen = seen_part(tab);
                if seen.w <= 0 {
                    continue;
                }
                self.canvas.clip = Some(seen);
            }
            let hit = TitleHit::Tab(*d);
            let on_tab = !floating && (lit == Some(hit) || lit == Some(TitleHit::TabClose(*d)));
            if floating {
                // Its own ground under it, over the tabs it passes.
                self.canvas.round_fill(tab, px(7.0), mix(c.side, c.text, if here { 36 } else { 18 }), 255);
                self.canvas.ring(tab, px(7.0), 1, mix(c.side, c.text, if here { 62 } else { 34 }));
            } else if here {
                // The one you are in (P1 on the "jot: not built yet" canvas):
                // lighter, edged; the others a faint fill, no edge.
                self.canvas.round_fill(tab, px(7.0), mix(c.side, c.text, if on_tab { 42 } else { 36 }), 255);
                self.canvas.ring(tab, px(7.0), 1, mix(c.side, c.text, 62));
            } else {
                self.canvas.round_fill(tab, px(7.0), mix(c.side, c.text, if on_tab { 18 } else { 9 }), 255);
            }
            self.glass_tile(Rect { x: tab.x + px(6.0), y: tab.y + (th - ts) / 2, w: ts, h: ts }, color, marks.get(i).copied());
            if named(i) {
                let nx = tab.x + px(6.0) + ts + px(8.0);
                if let Some(target) = renaming(self, d) {
                    self.draw_inline(target, nx, ty, (tab.x + tab.w - nx - px(10.0)).max(0), false, tab);
                } else {
                    // What sits after the name, kept room for: the draft's
                    // dot and the waiting ring (no Alt N: Ctrl Tab and the
                    // palette say it).
                    let draft = matches!(d, FootDot::Here(wi) if self.is_draft(*wi));
                    let waits = !here && matches!(d, FootDot::Here(wi) if self.ws_waiting(*wi));
                    // The one you are in has its × always: room kept for it.
                    let x_room = if here && closes(d) { xs + xpad } else { 0 };
                    let end = tab.x + tab.w - px(10.0) - x_room - if draft { px(12.0) } else { 0 } - if waits { px(16.0) } else { 0 };
                    let room_name = (end - nx).max(0);
                    let ex = self.canvas.text_fit(&mut self.fonts.ui, name, nx, ty, room_name, if here { c.text } else { c.dim }, tab);
                    if draft {
                        let dd = px(6.0);
                        self.canvas.round_fill(Rect { x: ex + px(6.0), y: (h - dd) / 2, w: dd, h: dd }, dd / 2, c.text, 255);
                    }
                }
            }
            let close = (closes(d) && named(i) && renaming(self, d).is_none() && tab.w > px(6.0) + ts + xs + 2 * xpad).then(|| Rect { x: tab.x + tab.w - xpad - xs, y: tab.y + (th - xs) / 2, w: xs, h: xs });
            // One of its panes waiting on you: a ring at its right (the ×
            // there in its place while the pointer is on the tab).
            if !here && !(on_tab && close.is_some()) && matches!(d, FootDot::Here(wi) if self.ws_waiting(*wi)) {
                let rd = px(7.0);
                let rx = tab.x + tab.w - px(9.0) - rd;
                let ry = (h - rd) / 2;
                self.canvas.round_fill(Rect { x: rx, y: ry, w: rd, h: rd }, rd / 2, c.text, 255);
                let inner = px(1.5).max(1);
                self.canvas.round_fill(Rect { x: rx + inner, y: ry + inner, w: rd - 2 * inner, h: rd - 2 * inner }, (rd - 2 * inner) / 2, c.side, 255);
            }
            // The ×, over the end of the name: the tab's own ground under
            // it, the name fading into that a few pixels before. The tab
            // you are in has it always, in the text's ink, as Chrome's does
            // (its name kept clear of it); the others with the pointer on
            // them, dimmer.
            if let Some(xr) = close {
                let on_x = lit == Some(TitleHit::TabClose(*d));
                if on_tab || here {
                    let ground = if here { mix(c.side, c.text, if on_tab { 42 } else { 36 }) } else { mix(c.side, c.text, 18) };
                    let (top, tall) = (tab.y + px(3.0), th - px(6.0));
                    let cover = xr.x - px(4.0);
                    let fade = px(10.0);
                    for s in 0..fade {
                        self.canvas.round_fill(Rect { x: cover - fade + s, y: top, w: 1, h: tall }, 0, ground, (255 * (s + 1) / (fade + 1)) as u32);
                    }
                    self.canvas.fill(Rect { x: cover, y: top, w: xr.x + xs - cover, h: tall }, ground);
                    if on_x {
                        self.canvas.round_fill(xr, px(4.0), mix(c.side, c.text, 24), 255);
                    }
                    self.canvas.icon_in(icons::CLOSE, xr, px(12.0), if on_x || here { c.text } else { c.dim });
                }
                if seen_part(xr).w == xr.w {
                    self.title.hits.push((xr, TitleHit::TabClose(*d)));
                }
            }
            // (Its place, held or not: where the others make room; the part
            // in sight only.)
            let part = seen_part(slot);
            if part.w > 0 {
                self.title.hits.push((part, hit));
            }
        }
        // Where there are more past an end: the tabs fade into the bar.
        let fade = px(28.0);
        for (more, left) in [(scroll > 0, true), (scroll < self.title.scroll_max, false)] {
            if more {
                for s in 0..fade {
                    let a = 255 - 255 * s / fade;
                    let col = if left { strip.x + s } else { strip.x + strip.w - 1 - s };
                    self.canvas.round_fill(Rect { x: col, y: 0, w: 1, h }, 0, c.side, a as u32);
                }
            }
        }
        self.canvas.clip = clip_was;
        let plus = Rect { x: end_x, y: (h - px(24.0)) / 2, w: plus_w, h: px(24.0) };
        if lit == Some(TitleHit::NewWorkspace) {
            self.canvas.round_fill(plus, px(6.0), hover, 255);
        }
        self.canvas.icon_in(icons::PLUS, plus, px(16.0), if lit == Some(TitleHit::NewWorkspace) { c.text } else { c.dim });
        self.title.hits.push((plus, TitleHit::NewWorkspace));
    }

    /// Whether workspace `wi`'s tab is the last of them.
    fn last_tab(&self, wi: usize) -> bool {
        let id = self.workspaces.get(wi).map(|w| w.id);
        self.title.targets_was.last().is_some_and(|(k, _)| id.is_some_and(|id| *k == TabKey::Here(id)))
    }

    /// The wheel over the tabs, more of them than fit: they scroll sideways
    /// (down to the right, up to the left), as Chrome's do. True when it
    /// was theirs.
    pub(super) fn title_wheel(&mut self, lines: isize) -> bool {
        let (x, y) = self.pointer;
        if y >= self.title_h() || !self.title.strip.contains(x, y) || self.title.scroll_max == 0 {
            return false;
        }
        let to = (self.title.scroll + lines as i32 * self.px(20.0)).clamp(0, self.title.scroll_max);
        if to != self.title.scroll {
            self.title.scroll = to;
            self.full = true;
            self.redraw();
        }
        true
    }

    /// A right click on the bar: a tab's menu. True when it was on one.
    pub(super) fn title_menu(&mut self) -> bool {
        let (x, y) = self.pointer;
        if y >= self.title_h() {
            return false;
        }
        match self.title.hits.iter().find(|(r, _)| r.contains(x, y)).map(|(_, h)| *h) {
            Some(TitleHit::Tab(super::foot::FootDot::Here(wi))) => {
                self.workspace_menu(wi);
                true
            }
            _ => false,
        }
    }

    /// A middle click on the bar: a tab closed, as a browser's is (its
    /// terminals run on, Ctrl Shift T brings it back). True when it was on
    /// one.
    pub(super) fn title_middle(&mut self, event_loop: &ActiveEventLoop) -> bool {
        let (x, y) = self.pointer;
        if y >= self.title_h() || crate::quake_mode() {
            return false;
        }
        match self.title.hits.iter().find(|(r, _)| r.contains(x, y)).map(|(_, h)| *h) {
            Some(TitleHit::Tab(super::foot::FootDot::Here(wi)) | TitleHit::TabClose(super::foot::FootDot::Here(wi))) => {
                self.title.frozen = Some(self.title.row.closed(self.last_tab(wi)));
                self.title.pinned = false;
                self.delete_workspace(wi, event_loop);
                true
            }
            _ => false,
        }
    }
}

impl App {
    /// At the bar's right, before the window's buttons, ending at `x1`: the
    /// roamer, Notes, Clipboard, To-do, each lit while it is up (T2 on the
    /// "Side panels" boards). A dot on the roamer's while it is put away:
    /// something in it waits on you, failed, or is done. Where they begin.
    fn draw_title_panels(&mut self, bar: Rect, x1: i32) -> i32 {
        let c = self.cur_theme.chrome();
        let px = self.pxer();
        let h = bar.h;
        let (bw, bh) = (px(28.0), px(24.0).min(h - px(6.0)));
        // A line between them and the window's buttons.
        let line = x1 - px(5.0);
        self.canvas.fill(Rect { x: line, y: (h - px(16.0)) / 2, w: 1, h: px(16.0) }, c.edge);
        let mut right = line - px(5.0);
        let up = self.panel_tab();
        let roam = self.roam_beside() || (self.roam_over() && self.in_roamer());
        let panel = |i: usize| up == Some(super::panel::PANELS[i]);
        for (hit, glyph, on) in [(TitleHit::Panel(2), icons::TODO, panel(2)), (TitleHit::Panel(1), icons::CLIPBOARD, panel(1)), (TitleHit::Panel(0), icons::NOTES, panel(0)), (TitleHit::Roamer, icons::TERMINAL, roam)] {
            let r = Rect { x: right - bw, y: (h - bh) / 2, w: bw, h: bh };
            let lit = self.title.lit == Some(hit);
            if on || lit {
                self.canvas.round_fill(r, px(5.0), mix(c.side, c.text, if on { 30 } else { 14 }), 255);
            }
            self.canvas.icon_in(glyph, r, px(16.0), if on || lit { c.text } else { c.dim });
            if let (TitleHit::Roamer, Some(dot)) = (hit, self.roamer_dot()) {
                let d = px(6.0);
                self.canvas.round_fill(Rect { x: r.x + r.w - d - px(3.0), y: r.y + px(2.0), w: d, h: d }, d / 2, dot, 255);
            }
            self.title.hits.push((r, hit));
            right = r.x - px(2.0);
        }
        right
    }

    /// Before those, ending at `x1`, what is there only at times: Restart to
    /// update (update.rs), files on their way. Where they begin.
    fn draw_title_right(&mut self, bar: Rect, x1: i32) -> i32 {
        let px = self.pxer();
        let bh = px(24.0).min(bar.h - px(6.0));
        let mut left = x1;
        if self.update.ready.is_some() {
            // Nothing more said, as asked: a click restarts, the pill dimmed meanwhile.
            // A very narrow window: its icon alone (R2), the card on hover
            // saying the rest.
            let words = if self.canvas.width < px(1000.0) { "" } else { "Restart to update" };
            let uw = self.update_pill_w(words);
            let ur = Rect { x: left - px(8.0) - uw, y: (bar.h - bh) / 2, w: uw, h: bh };
            self.draw_update_pill(ur, words, self.title.lit == Some(TitleHit::Update));
            self.title.hits.push((ur, TitleHit::Update));
            left = ur.x;
        }
        self.title_transfers(bar, left)
    }

    /// What the button under the pointer is.
    pub(super) fn title_tip(&self) -> Option<(Rect, String)> {
        let (x, y) = self.pointer;
        let (r, hit) = self.title.hits.iter().find(|(r, _)| r.contains(x, y))?;
        let words = match hit {
            TitleHit::Find => "Go to anything  ·  Ctrl K",
            TitleHit::Roamer => "Roamer  ·  Alt `",
            TitleHit::Panel(i) => super::panel::PANELS[(*i as usize).min(2)].name(),
            _ => return None,
        };
        Some((*r, words.to_string()))
    }

    /// Files going or come (transfers.rs), before `left`: ↑ or ↓, how far,
    /// how many; a click lists them. Where they begin, returned.
    fn title_transfers(&mut self, bar: Rect, left: i32) -> i32 {
        let c = self.cur_theme.chrome();
        let scale = self.scale;
        let px = move |v: f32| (v * scale).round() as i32;
        let h = bar.h;
        let lit = self.title.lit;
        let uh = self.fonts.ui.height;
        let bh = px(24.0).min(h - px(6.0));
        let ih = px(16.0);
        let act = Rect { x: left, ..Rect::default() };
        // Files going or come (transfers.rs): ↑ or ↓, how far, how many;
        // a click lists them.
        // Done or failed: its icon after the arrow, not a letter.
        let Some((say, mark)) = self.transfers_said() else { return act.x };
        let mw = if mark.is_some() { px(5.0) + ih } else { 0 };
        let tw = px(9.0) + self.fonts.ui.width(&say) + mw + px(9.0);
        let tr = Rect { x: act.x - px(6.0) - tw, y: (h - bh) / 2, w: tw, h: bh };
        let on = lit == Some(TitleHit::Transfers) || self.transfers.open;
        self.canvas.round_fill(tr, px(6.0), mix(c.side, c.text, if on { 24 } else { 16 }), 255);
        let end = self.canvas.text(&mut self.fonts.ui, &say, (tr.x + px(9.0)) as f32, (h - uh) / 2, c.text, bar);
        if let Some(m) = mark {
            self.canvas.icon_in(m, Rect { x: end + px(5.0), y: tr.y + (bh - ih) / 2, w: ih, h: ih }, ih, c.text);
        }
        self.title.hits.push((tr, TitleHit::Transfers));
        tr.x
    }
}

#[cfg(test)]
mod tests {
    use super::{Row, Widths};

    fn laid(n: i32, even: Widths, room: i32) -> Row {
        Row { n, even, total: even.at(n, 6) - 6, room, gap: 6, widest: 180, least: 70 }
    }

    /// `n` tabs, nothing held.
    fn row(n: i32, room: i32) -> Row {
        laid(n, Widths { each: ((room + 6) / n - 6).min(180).max(70), more: 0 }, room)
    }

    /// Where tab `i`'s right edge is.
    fn right(r: &Row, i: i32) -> i32 {
        r.even.at(i, r.gap) + r.even.of(i)
    }

    #[test]
    fn the_last_tab_closed_again_and_again_at_one_spot() {
        for room in (400..1600).step_by(7) {
            let mut r = row((room / 100).max(3), room);
            let spot = right(&r, r.n - 1);
            while r.n > 2 {
                r = laid(r.n - 1, r.closed(true), room);
                assert_eq!(right(&r, r.n - 1), spot, "room {room}, {} tabs", r.n);
            }
            // One left has no × to bring.
            assert_eq!(r.closed(true), r.even);
        }
    }

    #[test]
    fn a_tab_closed_in_the_middle_brings_the_next_under_the_pointer() {
        let r = row(8, 766);
        let after = laid(7, r.closed(false), 766);
        assert_eq!(right(&after, 3), right(&r, 3));
    }

    #[test]
    fn the_plus_clicked_again_and_again_at_one_spot() {
        // In a bar of any width: from the first click it does not move on,
        // it does not for any after, until the tabs scroll. (It went a tab
        // over once they were narrow enough for one more, and a few pixels
        // at each click.)
        for room in (400..1600).step_by(7) {
            let mut r = row(1, room);
            let (mut spot, mut pins) = (0, 0);
            loop {
                match r.added(false, pins > 0) {
                    Some(w) => {
                        if pins == 0 {
                            spot = r.total;
                        }
                        pins += 1;
                        r = laid(r.n + 1, w, room);
                        assert_eq!(r.total, spot, "room {room}, {} tabs", r.n);
                    }
                    // Room for one more: it goes a whole tab over.
                    None if pins == 0 && (room + 6) / (r.n + 1) - 6 >= 70 => {
                        let next = row(r.n + 1, room);
                        assert!(next.total - r.total >= next.even.each, "room {room}");
                        r = next;
                    }
                    None => {
                        assert!((r.total + 6) / (r.n + 1) - 6 < 70, "room {room}, {} tabs: let go", r.n);
                        break;
                    }
                }
            }
            assert!(pins > 0, "room {room}");
        }
    }

    #[test]
    fn the_plus_after_a_close_keeps_the_tabs_as_they_are() {
        let held = laid(5, Widths { each: 91, more: 0 }, 766);
        assert_eq!(held.added(true, false), Some(held.even));
    }
}
