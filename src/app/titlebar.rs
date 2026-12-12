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
#[derive(Clone, Copy, PartialEq, Debug)]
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
    /// The bell: Activity, what the programs said.
    Activity,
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
    /// What it said when last drawn: drawn again when that changes.
    said: String,
    /// When it was last pressed, for a double click.
    pressed: Option<Instant>,
    /// A tab held: its workspace (by id), where it was pressed, whether
    /// it has been dragged yet, and how far into the tab it was taken (it
    /// follows the pointer by that).
    drag: Option<(u64, i32, bool, i32)>,
    /// A tab closed with the pointer, as Chrome does: the tabs kept as
    /// wide as they were while the pointer stays on the bar, so the next
    /// one's × comes under it (close, close, close); let go when the
    /// pointer leaves, the tabs then growing into the room.
    frozen: Option<i32>,
    /// How wide the tabs were last drawn, to hold when one closes.
    even_was: i32,
    /// Each tab's place as last laid out and as last drawn, by workspace
    /// (TabKey), and a slide under way from where they were drawn: a tab
    /// closed or opened, or the tabs let go, they move to their new places.
    targets_was: Vec<(TabKey, Rect)>,
    drawn_was: Vec<(TabKey, Rect)>,
    anim: Option<(Instant, Vec<(TabKey, Rect)>)>,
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
        let mark = self.cur_mark();
        let open_down = self.switcher.as_ref().is_some_and(|s| !s.up);
        // The workspace said once (5 on the "jot: pane header badge"
        // canvas, Workspaces page): at the foot. Here instead, what you are
        // looking at: the pane you are in, its project and its name. With no
        // foot bar, the workspace is said here after all.
        let once = self.foot_h() > 0;
        let tabs = self.ws_on_top();
        let looking = if once && !tabs { self.title_looking() } else { None };
        // The tabs' say: each workspace's name, color, draft; a name being
        // typed; the machine.
        let tab_said = if tabs {
            let set = self.machine_set(self.foot_machine());
            let drafts: Vec<bool> = set.iter().map(|(d, ..)| matches!(d, super::foot::FootDot::Here(wi) if self.is_draft(*wi))).collect();
            let typing = self.inline.as_ref().map(|i| (i.target, i.field.string(), i.field.selection()));
            let waiting: Vec<bool> = (0..self.workspaces.len()).map(|wi| self.ws_waiting(wi)).collect();
            // A slide under way: drawn every frame until it is done.
            let sliding = self.title.anim.as_ref().filter(|(at, _)| at.elapsed() < TAB_SLIDE).map(|(at, _)| at.elapsed().as_millis());
            format!("{set:?}{drafts:?}{typing:?}{}{}{waiting:?}{}{:?}{sliding:?}", self.current, self.machine_name(self.foot_machine()), self.waiting_count(), self.title.frozen)
        } else {
            String::new()
        };
        let said = format!("{name}\0{folder}\0{accent}\0{mark:?}\0{maximized}\0{:?}\0{}\0{open_down}\0{looking:?}\0{tab_said}\0{}\0{:?}\0{:?}{}\0{:?}{}", self.title.lit, self.canvas.width, self.cur_theme.bg, self.title.drag.filter(|d| d.2).map(|_| self.pointer.0), self.transfers_said(), self.transfers.open, self.update.ready, self.update.restarting);
        if !full && said == self.title.said {
            return;
        }
        self.title.said = said;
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
        let uh = self.fonts.ui.height;
        let ty = (h - uh) / 2;
        if tabs {
            let right = self.draw_title_right(bar, right - px(6.0));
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
                self.title.frozen = Some(self.title.even_was);
                self.delete_workspace(wi, event_loop);
            }
            Some(TitleHit::TabClose(_)) => {}
            Some(TitleHit::NewWorkspace) => self.new_workspace(),
            Some(TitleHit::Find) => self.open_palette(),
            Some(TitleHit::Activity) => {
                let r = self.title.hits.iter().find(|(_, h)| *h == TitleHit::Activity).map(|(r, _)| *r).unwrap_or_default();
                self.activity_menu(r);
                return true;
            }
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
        let k = self.foot_machine();
        let machine = self.machine_name(k);
        let micon = if k == 0 { icons::MONITOR } else { icons::SERVER };
        let (ih, cih) = (px(16.0), px(12.0));
        let ch = px(24.0).min(h - px(6.0));
        let cw = px(9.0) + ih + px(7.0) + self.fonts.ui.width(&machine) + px(6.0) + cih + px(8.0);
        let chip = Rect { x: x0, y: (h - ch) / 2, w: cw.min((x1 - x0).max(0)), h: ch };
        self.canvas.round_fill(chip, px(6.0), mix(c.side, c.text, if lit == Some(TitleHit::Machine) { 18 } else { 9 }), 255);
        self.canvas.icon_in(micon, Rect { x: chip.x + px(9.0), y: chip.y + (ch - ih) / 2, w: ih, h: ih }, ih, c.dim);
        let mx = chip.x + px(9.0) + ih + px(7.0);
        let after = self.canvas.text_fit(&mut self.fonts.ui, &machine, mx, ty, (chip.x + chip.w - mx - cih - px(14.0)).max(0), c.text, bar);
        self.canvas.icon_in(icons::CHEVRON_DOWN, Rect { x: after + px(6.0), y: chip.y + (ch - cih) / 2, w: cih, h: cih }, cih, c.dim);
        // A machine that cannot be reached: a red dot on the chip.
        if self.any_down() {
            let d = px(6.0);
            self.canvas.round_fill(Rect { x: chip.x + chip.w - d - px(3.0), y: chip.y + px(3.0), w: d, h: d }, d / 2, 0xE5484D, 255);
        }
        self.title.hits.push((chip, TitleHit::Machine));
        let line_x = chip.x + chip.w + px(10.0);
        self.canvas.fill(Rect { x: line_x, y: (h - px(16.0)) / 2, w: 1, h: px(16.0) }, c.edge);
        // The tabs.
        let set = self.machine_set(k);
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
        let even = ((room + gap) / n - gap).min(widest);
        // A tab just closed with the pointer: as wide as they were, until
        // the pointer leaves the bar (never wider than fits).
        let even = self.title.frozen.map_or(even, |f| f.min(even)).max(least);
        self.title.even_was = even;
        let named = |_: usize| true;
        // At their narrowest, the one you are in wider, its name readable
        // beside its ×.
        let here_at = set.iter().position(|(d, ..)| *d == FootDot::Here(self.current));
        let wide = if even <= least { px(150.0).max(even) } else { even };
        let width = |i: usize| if Some(i) == here_at { wide } else { even };
        let total = (n * (even + gap) - gap + if here_at.is_some() { wide - even } else { 0 }).max(0);
        let seen = total.min(room);
        let strip = Rect { x: start, y: 0, w: seen, h };
        self.title.strip = strip;
        self.title.scroll_max = (total - room).max(0);
        // The one you are in brought into view as it changes (a click, Ctrl
        // Tab, a new one), the wheel free to take it out of sight after.
        let cur_id = self.workspaces.get(self.current).map(|w| w.id);
        if let Some(at) = here_at {
            if self.title.shown != cur_id || self.title.width_was != x1 {
                let (l, r) = (at as i32 * (even + gap), at as i32 * (even + gap) + wide);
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
        let x = start + seen + gap;
        // Moved since last laid out (a tab closed or opened, the tabs let
        // go): each slides from where it was drawn to its new place, eased
        // out. Not for a window resized, nor while a tab is dragged.
        let key = |app: &App, d: &FootDot| match d {
            FootDot::Here(wi) => TabKey::Here(app.workspaces.get(*wi).map_or(0, |w| w.id)),
            FootDot::There(k, i) => TabKey::There(*k, *i),
        };
        let targets: Vec<(TabKey, Rect)> = slots.iter().map(|(i, r)| (key(self, &set[*i].0), *r)).collect();
        let dragging = self.title.drag.is_some_and(|d| d.2);
        if targets != self.title.targets_was {
            let resized = self.title.width_was != x1;
            self.title.anim = (!resized && !dragging && !self.title.drawn_was.is_empty()).then(|| (Instant::now(), std::mem::take(&mut self.title.drawn_was)));
            self.title.targets_was = targets.clone();
            self.title.width_was = x1;
        }
        let slide = self.title.anim.as_ref().filter(|(at, _)| at.elapsed() < TAB_SLIDE).map(|(at, from)| {
            let t = (at.elapsed().as_secs_f32() / TAB_SLIDE.as_secs_f32()).min(1.0);
            (super::ease::SNAP.at(t), from.clone())
        });
        if let Some((e, from)) = &slide {
            for (n, (_, r)) in slots.iter_mut().enumerate() {
                if let Some((_, f)) = from.iter().find(|(k, _)| *k == targets[n].0) {
                    let lerp = |a: i32, b: i32| a + ((b - a) as f32 * e).round() as i32;
                    *r = Rect { x: lerp(f.x, r.x), w: lerp(f.w, r.w), ..*r };
                }
            }
            self.redraw();
        } else {
            self.title.anim = None;
        }
        self.title.drawn_was = slots.iter().zip(&targets).map(|((_, r), (k, _))| (*k, *r)).collect();
        let held = self.title.drag.filter(|d| d.2).and_then(|(id, _, _, grab)| self.workspaces.iter().position(|w| w.id == id).map(|wi| (wi, grab)));
        let held_slot = held.and_then(|(wi, _)| slots.iter().position(|(i, _)| set[*i].0 == FootDot::Here(wi)));
        if let Some(s) = held_slot {
            let last = slots.remove(s);
            slots.push(last);
        }
        // (The + after the last tab, sliding with it.)
        let end_x = x;
        let clip_was = self.canvas.clip.replace(strip);
        let seen_part = |r: Rect| {
            let (a, b) = (r.x.max(strip.x), (r.x + r.w).min(strip.x + strip.w));
            Rect { x: a, w: (b - a).max(0), ..r }
        };
        for (n, &(i, slot)) in slots.iter().enumerate() {
            let (d, name, color) = (&set[i].0, &set[i].1, set[i].2);
            let here = *d == FootDot::Here(self.current);
            let floating = held_slot.is_some() && n + 1 == slots.len();
            let tab = match held {
                Some((_, grab)) if floating => Rect { x: (self.pointer.0 - grab).clamp(start, (end_x - gap - slot.w).max(start)), ..slot },
                _ => slot,
            };
            let hit = TitleHit::Tab(*d);
            let on_tab = !floating && (lit == Some(hit) || lit == Some(TitleHit::TabClose(*d)));
            if floating {
                // Its own ground under it, over the tabs it passes.
                self.canvas.round_fill(tab, px(7.0), mix(c.side, c.text, if here { 18 } else { 12 }), 255);
                self.canvas.ring(tab, px(7.0), 1, mix(c.side, c.text, 34));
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
            let close = (closes(d) && named(i) && renaming(self, d).is_none()).then(|| Rect { x: tab.x + tab.w - xpad - xs, y: tab.y + (th - xs) / 2, w: xs, h: xs });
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
                self.title.frozen = Some(self.title.even_was);
                self.delete_workspace(wi, event_loop);
                true
            }
            _ => false,
        }
    }
}

impl App {
    /// At the bar's right, before the window's buttons, ending at `x1`:
    /// Activity (the bell, and how many wait on you) and Go to anything
    /// (the palette, Ctrl K). Where they begin, returned.
    fn draw_title_right(&mut self, bar: Rect, x1: i32) -> i32 {
        let c = self.cur_theme.chrome();
        let scale = self.scale;
        let px = move |v: f32| (v * scale).round() as i32;
        let h = bar.h;
        let lit = self.title.lit;
        let (uh, sh) = (self.fonts.ui.height, self.fonts.side_small.height);
        let bh = px(24.0).min(h - px(6.0));
        let ih = px(16.0);
        // Go to anything.
        let words = "Go to anything";
        let key = "Ctrl K";
        let fw = px(9.0) + ih + px(7.0) + self.fonts.ui.width(words) + px(8.0) + self.fonts.side_small.width(key) + px(9.0);
        let find = Rect { x: x1 - fw, y: (h - bh) / 2, w: fw, h: bh };
        let on = lit == Some(TitleHit::Find);
        if on {
            self.canvas.round_fill(find, px(6.0), mix(c.side, c.text, 10), 255);
        }
        self.canvas.ring(find, px(6.0), 1, mix(c.side, c.text, if on { 30 } else { 16 }));
        self.canvas.icon_in(icons::SEARCH, Rect { x: find.x + px(9.0), y: find.y + (bh - ih) / 2, w: ih, h: ih }, ih, c.dim);
        let tx = find.x + px(9.0) + ih + px(7.0);
        let after = self.canvas.text(&mut self.fonts.ui, words, tx as f32, (h - uh) / 2, if on { c.text } else { c.dim }, bar);
        self.canvas.text(&mut self.fonts.side_small, key, (after + px(8.0)) as f32, (h - sh) / 2, c.faint, bar);
        self.title.hits.push((find, TitleHit::Find));
        // Activity: the bell; with how many wait on you, said beside it, on
        // a lighter step.
        let n = self.waiting_count();
        // A newer jot installed (update.rs): "Restart to update" in the
        // bell's place, a quiet green; the bell back after (and kept beside
        // it while something waits on you).
        let mut left = find.x;
        if self.update.ready.is_some() {
            // Nothing more said, as asked: a click restarts, the pill dimmed meanwhile.
            // A very narrow window: its icon alone (R2), the card on hover
            // saying the rest.
            let words = if self.canvas.width < px(1000.0) { "" } else { "Restart to update" };
            let uw = if words.is_empty() { px(10.0) + ih + px(10.0) } else { px(10.0) + ih + px(7.0) + self.fonts.ui.width(words) + px(11.0) };
            let ur = Rect { x: left - px(8.0) - uw, y: (h - bh) / 2, w: uw, h: bh };
            let on = lit == Some(TitleHit::Update);
            let green = 0x46C27A;
            // Clicked: still green, darker, its icon a turning arc until the
            // window closes for the new jot.
            let (fill, ink) = if self.update.restarting { (mix(c.side, green, 28), mix(green, c.text, 90)) } else { (mix(c.side, green, if on { 70 } else { 46 }), mix(green, c.text, 120)) };
            self.canvas.round_fill(ur, px(6.0), fill, 255);
            let icon = Rect { x: ur.x + px(10.0), y: ur.y + (bh - ih) / 2, w: ih, h: ih };
            match self.update.restart_at {
                Some(at) => self.draw_spinner(icon, at, ink),
                None => self.canvas.icon_in(icons::RESTART, icon, ih, ink),
            }
            self.canvas.text(&mut self.fonts.ui, words, (ur.x + px(10.0) + ih + px(7.0)) as f32, (h - uh) / 2, ink, bar);
            self.title.hits.push((ur, TitleHit::Update));
            left = ur.x;
            if n == 0 {
                return self.title_transfers(bar, left);
            }
        }
        let say = if n > 0 { format!("{n} needs you") } else { String::new() };
        let aw = if n > 0 { px(9.0) + ih + px(7.0) + self.fonts.ui.width(&say) + px(10.0) } else { px(30.0) };
        let act = Rect { x: left - px(8.0) - aw, y: (h - bh) / 2, w: aw, h: bh };
        let on = lit == Some(TitleHit::Activity);
        if n > 0 || on {
            self.canvas.round_fill(act, px(6.0), mix(c.side, c.text, if on { 24 } else { 16 }), 255);
        }
        if n > 0 {
            self.canvas.icon_in(icons::BELL, Rect { x: act.x + px(9.0), y: act.y + (bh - ih) / 2, w: ih, h: ih }, ih, c.text);
            self.canvas.text(&mut self.fonts.ui, &say, (act.x + px(9.0) + ih + px(7.0)) as f32, (h - uh) / 2, c.text, bar);
        } else {
            self.canvas.icon_in(icons::BELL, act, ih, if on { c.text } else { c.dim });
        }
        self.title.hits.push((act, TitleHit::Activity));
        self.title_transfers(bar, act.x)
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
