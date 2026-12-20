//! jot on a phone, minimal ("jot: Android" canvas, boards 2 to 4): one
//! terminal at a time. Home is the sidebar's list, the whole screen wide; a
//! terminal tapped there fills the screen under a header (back, its name,
//! its folder, a dot for each terminal of its workspace); a swipe sideways
//! goes to the next of them, a drag up or down scrolls, back (the header's
//! chevron or Android's back) returns to the list. Under the terminal, a row
//! of the keys a phone's keyboard lacks, and the keyboard itself on a tap.
//!
//! On by itself on Android; JOT_PHONE=1 tries it in a narrow window on the
//! desktop.

use super::*;
use winit::event::{Touch, TouchPhase};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Screen {
    /// The terminals, as the sidebar lists them.
    List,
    /// One terminal, full screen.
    Lane,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Gesture {
    /// Not yet told apart: a tap if it ends so.
    Undecided,
    Scroll,
    Swipe,
}

#[derive(Clone, Copy, Debug)]
struct Finger {
    id: u64,
    from: (f64, f64),
    last_y: f64,
    /// Scrolled, in pixels not yet a whole line.
    carry: f64,
    gesture: Gesture,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Key {
    Esc,
    Tab,
    Ctrl,
    Up,
    Down,
    Left,
    Right,
    Keyboard,
}

const KEYS: [Key; 8] = [Key::Esc, Key::Tab, Key::Ctrl, Key::Up, Key::Down, Key::Left, Key::Right, Key::Keyboard];

pub(super) struct Phone {
    pub screen: Screen,
    finger: Option<Finger>,
    /// Ctrl tapped: held for the next key typed.
    ctrl: bool,
    keyboard: bool,
    keys: Vec<(Rect, Key)>,
    back: Option<Rect>,
}

impl Phone {
    /// On Android always; on the desktop when JOT_PHONE is set.
    pub(super) fn wanted() -> Option<Phone> {
        let on = cfg!(target_os = "android") || std::env::var_os("JOT_PHONE").is_some_and(|v| v != "0");
        on.then(|| Phone { screen: Screen::List, finger: None, ctrl: false, keyboard: false, keys: Vec::new(), back: None })
    }
}

impl App {
    pub(super) fn phone_list(&self) -> bool {
        self.phone.as_ref().is_some_and(|p| p.screen == Screen::List)
    }

    pub(super) fn phone_lane(&self) -> bool {
        self.phone.as_ref().is_some_and(|p| p.screen == Screen::Lane)
    }

    /// The header over a terminal: a list row's height and some.
    pub(super) fn phone_bar_h(&self) -> i32 {
        if self.phone_lane() {
            self.fonts.ui.height + self.px(26.0)
        } else {
            0
        }
    }

    /// The row of keys under a terminal.
    pub(super) fn phone_keys_h(&self) -> i32 {
        if self.phone_lane() {
            self.px(46.0)
        } else {
            0
        }
    }

    /// Set up as the phone starts: the list.
    pub(super) fn phone_start(&mut self) {
        if self.phone.is_some() {
            self.sidebar_open = true;
        }
    }

    /// The terminal in focus, full screen.
    pub(super) fn phone_open_lane(&mut self) {
        let Some(focus) = self.focused() else { return };
        if let Some(p) = self.phone.as_mut() {
            p.screen = Screen::Lane;
        }
        self.sidebar_open = false;
        // A copy strip or a card left from the list goes with it.
        self.sel_copy_off();
        self.ws_mut().zoom = Some(focus);
        self.full = true;
        self.lay_out();
        self.redraw();
    }

    /// Back to the list (from a terminal); false on the list itself.
    pub(super) fn phone_back(&mut self) -> bool {
        if !self.phone_lane() {
            return false;
        }
        self.phone_keyboard(false);
        if let Some(p) = self.phone.as_mut() {
            p.screen = Screen::List;
            p.ctrl = false;
        }
        self.sidebar_open = true;
        self.sel_copy_off();
        self.full = true;
        self.lay_out();
        self.redraw();
        true
    }

    /// The next terminal of the workspace (`by` 1) or the one before (-1).
    fn phone_next(&mut self, by: i32) {
        let Some(focus) = self.focused() else { return };
        let mut ids = Vec::new();
        self.ws().root.panes(&mut ids);
        let Some(i) = ids.iter().position(|id| *id == focus) else { return };
        let j = i as i32 + by;
        if j < 0 || j >= ids.len() as i32 {
            return;
        }
        let next = ids[j as usize];
        self.set_focus(next);
        self.ws_mut().zoom = Some(next);
        self.full = true;
        self.lay_out();
        self.redraw();
    }

    fn phone_keyboard(&mut self, show: bool) {
        if let Some(p) = self.phone.as_mut() {
            p.keyboard = show;
        }
        if let Some(w) = &self.window {
            w.set_ime_allowed(show);
        }
        self.full = true;
        self.redraw();
    }

    /// A finger on the screen: told apart as a tap, a drag up or down (a
    /// scroll), or a swipe sideways (the next terminal), before anything
    /// under it hears of it.
    pub(super) fn phone_touch(&mut self, t: Touch, event_loop: &ActiveEventLoop) {
        self.phone_finger(t.phase, t.id, t.location.x, t.location.y, event_loop);
    }

    /// Whether a finger (or, trying it on the desktop, the left button) is down.
    pub(super) fn phone_pressed(&self) -> bool {
        self.phone.as_ref().is_some_and(|p| p.finger.is_some())
    }

    /// A finger, by its phase, id and place: the mouse on the desktop is finger 0.
    pub(super) fn phone_finger(&mut self, phase: TouchPhase, id: u64, x: f64, y: f64, event_loop: &ActiveEventLoop) {
        let slop = self.px(10.0) as f64;
        match phase {
            TouchPhase::Started => {
                if let Some(p) = self.phone.as_mut() {
                    p.finger = Some(Finger { id, from: (x, y), last_y: y, carry: 0.0, gesture: Gesture::Undecided });
                }
                self.mouse_move(x as i32, y as i32);
            }
            TouchPhase::Moved => {
                let lane = self.phone_lane();
                let Some(mut f) = self.phone.as_ref().and_then(|p| p.finger).filter(|f| f.id == id) else { return };
                let (dx, dy) = (x - f.from.0, y - f.from.1);
                if f.gesture == Gesture::Undecided {
                    if dy.abs() > slop && dy.abs() >= dx.abs() {
                        f.gesture = Gesture::Scroll;
                    } else if lane && dx.abs() > slop && dx.abs() > dy.abs() {
                        f.gesture = Gesture::Swipe;
                    }
                }
                if f.gesture == Gesture::Scroll {
                    // Content follows the finger: down shows what is above.
                    f.carry += f.last_y - y;
                    let line = self.fonts.cell_h.max(1) as f64;
                    let lines = (f.carry / line).trunc();
                    if lines != 0.0 {
                        f.carry -= lines * line;
                        self.pointer = (f.from.0 as i32, f.from.1 as i32);
                        let n = lines as isize;
                        if !(self.phone_list() && self.sidebar_wheel(n)) {
                            self.scroll(n);
                        }
                    }
                }
                f.last_y = y;
                self.pointer = (x as i32, y as i32);
                if let Some(p) = self.phone.as_mut() {
                    p.finger = Some(f);
                }
            }
            TouchPhase::Ended | TouchPhase::Cancelled => {
                let Some(f) = self.phone.as_mut().and_then(|p| p.finger.take()).filter(|f| f.id == id) else { return };
                if phase == TouchPhase::Cancelled {
                    return;
                }
                let dx = x - f.from.0;
                match f.gesture {
                    Gesture::Swipe if dx.abs() > self.canvas.width as f64 / 6.0 => self.phone_next(if dx < 0.0 { 1 } else { -1 }),
                    Gesture::Undecided => self.phone_tap(f.from.0 as i32, f.from.1 as i32, event_loop),
                    _ => {}
                }
            }
        }
    }

    /// A tap: the header's back, a key of the row, a terminal of the list
    /// (opened), else the pointer's click where it is.
    fn phone_tap(&mut self, x: i32, y: i32, event_loop: &ActiveEventLoop) {
        let back = self.phone.as_ref().and_then(|p| p.back);
        if back.is_some_and(|b| b.contains(x, y)) {
            self.phone_back();
            return;
        }
        let key = self.phone.as_ref().and_then(|p| p.keys.iter().find(|(r, _)| r.contains(x, y)).map(|(_, k)| *k));
        if let Some(k) = key {
            self.phone_key(k);
            return;
        }
        let opens = self.phone_list() && self.side_hits.iter().any(|(r, h)| r.contains(x, y) && matches!(h, sidebar::SideHit::Pane(_) | sidebar::SideHit::Free(..)));
        self.mouse_move(x, y);
        self.mouse_press(MouseButton::Left, event_loop);
        self.mouse_release();
        if opens {
            self.phone_open_lane();
        } else if self.phone_lane() && self.panes_area().contains(x, y) {
            // On the terminal: the keyboard, to type into it.
            self.phone_keyboard(true);
        }
    }

    fn phone_key(&mut self, k: Key) {
        let seq: &[u8] = match k {
            Key::Esc => b"\x1b",
            Key::Tab => b"\t",
            Key::Up => b"\x1b[A",
            Key::Down => b"\x1b[B",
            Key::Right => b"\x1b[C",
            Key::Left => b"\x1b[D",
            Key::Ctrl => {
                if let Some(p) = self.phone.as_mut() {
                    p.ctrl = !p.ctrl;
                }
                self.full = true;
                self.redraw();
                return;
            }
            Key::Keyboard => {
                let shown = self.phone.as_ref().is_some_and(|p| p.keyboard);
                self.phone_keyboard(!shown);
                return;
            }
        };
        self.phone_send(seq);
    }

    fn phone_send(&mut self, bytes: &[u8]) {
        let Some(id) = self.focused() else { return };
        if let Some(p) = self.panes.get(&id) {
            p.pty.write(bytes);
        }
    }

    /// A key typed on a phone: back, or a letter with Ctrl held from the
    /// row (true: taken).
    pub(super) fn phone_key_event(&mut self, event: &winit::event::KeyEvent) -> bool {
        if self.phone.is_none() || event.state != ElementState::Pressed {
            return false;
        }
        // (Android's back; a browser keeps its own.)
        #[cfg(not(target_arch = "wasm32"))]
        let back = matches!(event.logical_key, winit::keyboard::Key::Named(winit::keyboard::NamedKey::GoBack | winit::keyboard::NamedKey::BrowserBack));
        #[cfg(target_arch = "wasm32")]
        let back = false;
        if back || matches!(event.physical_key, PhysicalKey::Code(KeyCode::BrowserBack)) {
            return self.phone_back();
        }
        let ctrl = self.phone.as_ref().is_some_and(|p| p.ctrl);
        if ctrl {
            if let Some(c) = event.text.as_deref().and_then(|t| t.chars().next()).filter(|c| c.is_ascii_alphabetic() || "@[\\]^_ ".contains(*c)) {
                if let Some(p) = self.phone.as_mut() {
                    p.ctrl = false;
                }
                self.phone_send(&[(c.to_ascii_uppercase() as u8) & 0x1f]);
                self.full = true;
                self.redraw();
                return true;
            }
        }
        false
    }

    /// The header and the key row, over a terminal (in the title bar's
    /// place, which a phone has none of).
    pub(super) fn draw_phone(&mut self, full: bool) {
        if !full {
            return;
        }
        if let Some(p) = self.phone.as_mut() {
            p.keys.clear();
            p.back = None;
        }
        if !self.phone_lane() {
            return;
        }
        let c = self.cur_theme.chrome();
        let w = self.canvas.width;
        // The header: back, the terminal's name and folder, its lanes.
        let h = self.phone_bar_h();
        // Under the title bar when tried on the desktop; a phone has none.
        let top = self.title_h();
        let bar = Rect { x: 0, y: top, w, h };
        self.canvas.fill(bar, c.side);
        let back = Rect { x: self.px(4.0), y: top + (h - self.px(40.0)) / 2, w: self.px(40.0), h: self.px(40.0) };
        self.canvas.icon_in(crate::canvas::icons::CHEVRON_LEFT, back, self.px(20.0), c.text);
        let focus = self.focused();
        let (name, folder) = focus
            .and_then(|id| {
                let p = self.panes.get(&id)?;
                let (k, sid) = crate::mux::split_id(id);
                let name = self.given_name(k, sid).unwrap_or_else(|| p.caption.clone());
                let home = pty::home();
                let folder = p.pty.cwd().map(|d| match d.strip_prefix(&home) {
                    Ok(rest) if rest.as_os_str().is_empty() => "~".to_string(),
                    Ok(rest) => format!("~/{}", rest.display()),
                    Err(_) => d.display().to_string(),
                });
                Some((name, folder.unwrap_or_default()))
            })
            .unwrap_or_default();
        let mut ids = Vec::new();
        self.ws().root.panes(&mut ids);
        let (n, at) = (ids.len(), focus.and_then(|f| ids.iter().position(|i| *i == f)).unwrap_or(0));
        let dot = self.px(7.0);
        let gap = self.px(6.0);
        let dots_w = if n > 1 { n as i32 * dot + (n as i32 - 1) * gap } else { 0 };
        let ty = top + (h - self.fonts.ui.height) / 2;
        let x0 = back.x + back.w + self.px(6.0);
        let room = (w - x0 - dots_w - self.px(20.0)).max(0);
        let used = self.canvas.text_fit(&mut self.fonts.ui, &name, x0, ty, room, c.text, bar);
        let space = self.px(10.0);
        if room - used > self.px(40.0) && !folder.is_empty() {
            self.canvas.text_fit(&mut self.fonts.ui, &folder, x0 + used + space, ty, room - used - space, c.dim, bar);
        }
        if n > 1 {
            let mut dx = w - self.px(14.0) - dots_w;
            for i in 0..n {
                let r = Rect { x: dx, y: top + (h - dot) / 2, w: dot, h: dot };
                if i == at {
                    self.canvas.round_fill(r, dot / 2, c.text, 255);
                } else {
                    self.canvas.round_fill(r, dot / 2, c.faint, 255);
                }
                dx += dot + gap;
            }
        }
        self.damage.push(bar);
        // The key row, under the terminal.
        let kh = self.phone_keys_h();
        let ky = self.canvas.height - self.bottom_h() - kh;
        let row = Rect { x: 0, y: ky, w, h: kh };
        self.canvas.fill(row, c.side);
        let (ctrl, keyboard) = self.phone.as_ref().map_or((false, false), |p| (p.ctrl, p.keyboard));
        let pad = self.px(5.0);
        let each = (w - pad) / KEYS.len() as i32;
        let mut keys = Vec::new();
        for (i, k) in KEYS.iter().enumerate() {
            let r = Rect { x: pad + i as i32 * each, y: ky + pad, w: each - pad, h: kh - 2 * pad };
            let lit = (*k == Key::Ctrl && ctrl) || (*k == Key::Keyboard && keyboard);
            self.canvas.round_fill(r, self.px(6.0), if lit { c.text } else { c.field }, 255);
            let ink = if lit { c.side } else { c.text };
            let icon = match k {
                Key::Up => Some(crate::canvas::icons::CHEVRON_UP),
                Key::Down => Some(crate::canvas::icons::CHEVRON_DOWN),
                Key::Left => Some(crate::canvas::icons::CHEVRON_LEFT),
                Key::Right => Some(crate::canvas::icons::CHEVRON_RIGHT),
                Key::Keyboard => Some(crate::canvas::icons::KEYBOARD),
                _ => None,
            };
            match icon {
                Some(i) => self.canvas.icon_in(i, r, self.px(16.0), ink),
                None => {
                    let word = match k {
                        Key::Esc => "Esc",
                        Key::Tab => "Tab",
                        _ => "Ctrl",
                    };
                    let tw = self.fonts.ui.width(word);
                    let wy = r.y + (r.h - self.fonts.ui.height) / 2;
                    self.canvas.text(&mut self.fonts.ui, word, (r.x + (r.w - tw) / 2) as f32, wy, ink, r);
                }
            }
            keys.push((r, *k));
        }
        self.damage.push(row);
        if let Some(p) = self.phone.as_mut() {
            p.keys = keys;
            p.back = Some(back);
        }
    }
}
