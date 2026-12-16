//! The mobile client's input: fingers (a tap, a drag that scrolls and
//! flings, a swipe to the next terminal, the drawer pulled from the left
//! edge and pushed back, the sheet pulled down), the key row, the sheet's
//! actions, and keys typed.

use super::*;
use crate::canvas::icons;
use winit::event::{ElementState, KeyEvent, TouchPhase};
use winit::keyboard::{Key as WKey, NamedKey, PhysicalKey};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Key {
    Esc,
    Tab,
    Ctrl,
    Up,
    Down,
    Left,
    Right,
    Keyboard,
}

pub(super) const KEYS: [Key; 8] = [Key::Esc, Key::Tab, Key::Ctrl, Key::Up, Key::Down, Key::Left, Key::Right, Key::Keyboard];

impl Key {
    pub fn icon(self) -> Option<char> {
        match self {
            Key::Up => Some(icons::CHEVRON_UP),
            Key::Down => Some(icons::CHEVRON_DOWN),
            Key::Left => Some(icons::CHEVRON_LEFT),
            Key::Right => Some(icons::CHEVRON_RIGHT),
            Key::Keyboard => Some(icons::KEYBOARD),
            _ => None,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Key::Esc => "Esc",
            Key::Tab => "Tab",
            _ => "Ctrl",
        }
    }
}

/// What the bottom sheet offers.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Act {
    Larger,
    Smaller,
    ToEnd,
    Keyboard,
}

pub(super) const ACTS: [Act; 4] = [Act::Larger, Act::Smaller, Act::ToEnd, Act::Keyboard];

impl Act {
    pub fn icon(self) -> char {
        match self {
            Act::Larger => icons::PLUS,
            Act::Smaller => icons::MINUS,
            Act::ToEnd => icons::ARROW_DOWN,
            Act::Keyboard => icons::KEYBOARD,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Act::Larger => "Larger text",
            Act::Smaller => "Smaller text",
            Act::ToEnd => "Jump to the end",
            Act::Keyboard => "Keyboard",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Gesture {
    /// Not told apart yet: a tap if it ends so.
    Undecided,
    /// The terminal scrolled with the finger.
    Scroll,
    /// Sideways over the terminal: the next one of its workspace.
    Swipe,
    /// The drawer, held: from where it was.
    Drawer(f32),
    /// The drawer's list scrolled.
    List,
    /// The sheet, held.
    Sheet,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Finger {
    id: u64,
    from: (f32, f32),
    last: (f32, f32),
    at: Instant,
    /// Rows a second, as the finger last moved (for the flick).
    speed: f32,
    carry: f32,
    gesture: Gesture,
}

impl Mobile {
    pub(super) fn finger_event(&mut self, phase: TouchPhase, id: u64, x: f32, y: f32) {
        let slop = dp(self.scale, 8.0) as f32;
        match phase {
            TouchPhase::Started => {
                self.finger = Some(Finger { id, from: (x, y), last: (x, y), at: Instant::now(), speed: 0.0, carry: 0.0, gesture: Gesture::Undecided });
                // A touch stops a flick.
                if let Some(t) = self.current.and_then(|c| self.terms.get_mut(&c)) {
                    t.fling = 0.0;
                }
            }
            TouchPhase::Moved => {
                let Some(mut f) = self.finger.filter(|f| f.id == id) else { return };
                let (dx, dy) = (x - f.from.0, y - f.from.1);
                if f.gesture == Gesture::Undecided && (dx.abs() > slop || dy.abs() > slop) {
                    let sideways = dx.abs() > dy.abs();
                    f.gesture = if self.sheet.open() {
                        Gesture::Sheet
                    } else if self.drawer.open() {
                        if sideways { Gesture::Drawer(self.drawer.shown()) } else { Gesture::List }
                    } else if sideways && f.from.0 < dp(self.scale, 28.0) as f32 && dx > 0.0 {
                        Gesture::Drawer(0.0)
                    } else if sideways {
                        Gesture::Swipe
                    } else {
                        Gesture::Scroll
                    };
                }
                let dt = f.at.elapsed().as_secs_f32().max(0.001);
                match f.gesture {
                    Gesture::Drawer(start) => {
                        self.drawer.held = Some(start + dx / self.drawer_w().max(1) as f32);
                        self.dirty = true;
                    }
                    Gesture::Sheet => {
                        self.sheet.held = Some(1.0 - (dy.max(0.0) / dp(self.scale, 320.0) as f32));
                        self.dirty = true;
                    }
                    Gesture::List => {
                        self.list_y -= y - f.last.1;
                        self.dirty = true;
                    }
                    Gesture::Scroll => {
                        // The content follows the finger: down shows what is above.
                        let line = self.tfont.cell_h.max(1) as f32;
                        f.carry += (y - f.last.1) / line;
                        f.speed = 0.6 * f.speed + 0.4 * (-(y - f.last.1) / line / dt);
                        let n = f.carry.trunc();
                        if n != 0.0 {
                            f.carry -= n;
                            if let Some(t) = self.current.and_then(|c| self.terms.get_mut(&c)) {
                                t.vt.scroll(-(n as isize));
                            }
                            self.dirty = true;
                        }
                    }
                    _ => {}
                }
                f.last = (x, y);
                f.at = Instant::now();
                self.finger = Some(f);
            }
            TouchPhase::Ended | TouchPhase::Cancelled => {
                let Some(f) = self.finger.take().filter(|f| f.id == id) else { return };
                if phase == TouchPhase::Cancelled {
                    self.drawer.go(self.drawer.shown() > 0.5);
                    return;
                }
                let dx = x - f.from.0;
                match f.gesture {
                    Gesture::Undecided => self.tap(x, y),
                    Gesture::Drawer(_) => {
                        let open = self.drawer.shown() > 0.5;
                        self.drawer.go(open);
                    }
                    Gesture::Sheet => {
                        let keep = self.sheet.shown() > 0.6;
                        self.sheet.go(keep);
                    }
                    Gesture::Scroll => {
                        // A flick goes on, rows a frame.
                        if f.at.elapsed() < Duration::from_millis(80) && f.speed.abs() > 4.0 {
                            if let Some(t) = self.current.and_then(|c| self.terms.get_mut(&c)) {
                                t.fling = f.speed / 60.0 * 1.6;
                            }
                        }
                    }
                    Gesture::Swipe if dx.abs() > self.canvas.width as f32 / 5.0 => self.next(if dx < 0.0 { 1 } else { -1 }),
                    _ => {}
                }
                self.dirty = true;
            }
        }
    }

    /// The desktop's pointer, as a finger, to try it there.
    pub(super) fn pointer_moved(&mut self, x: f32, y: f32) {
        self.pointer = (x, y);
        if self.finger.is_some_and(|f| f.id == u64::MAX) {
            self.finger_event(TouchPhase::Moved, u64::MAX, x, y);
        }
    }

    pub(super) fn pointer_button(&mut self, state: ElementState) {
        let (x, y) = self.pointer;
        let phase = if state == ElementState::Pressed { TouchPhase::Started } else { TouchPhase::Ended };
        self.finger_event(phase, u64::MAX, x, y);
    }

    fn tap(&mut self, x: f32, y: f32) {
        let (x, y) = (x as i32, y as i32);
        let hit = self.hits.iter().rev().find(|(r, _)| r.contains(x, y)).map(|(_, h)| *h);
        match hit {
            Some(Hit::Menu) => self.drawer.go(true),
            Some(Hit::More) => self.sheet.go(true),
            Some(Hit::Scrim) => {
                // Over the drawer or the sheet themselves: nothing.
                let on_drawer = self.drawer.open() && x < (self.drawer.shown() * self.drawer_w() as f32) as i32;
                if self.sheet.open() {
                    let top = self.canvas.height - dp(self.scale, 340.0);
                    if y < top {
                        self.sheet.go(false);
                    }
                } else if !on_drawer {
                    self.drawer.go(false);
                }
            }
            Some(Hit::Row(id)) => {
                self.show(id);
                self.drawer.go(false);
            }
            Some(Hit::Key(k)) => self.key_row(k),
            Some(Hit::Sheet(a)) => {
                self.act(a);
                self.sheet.go(false);
            }
            None => {
                // On the terminal: the keyboard, to type into it.
                if self.term_area().contains(x, y) {
                    self.set_keyboard(true);
                }
            }
        }
        self.dirty = true;
    }

    /// The next terminal of its workspace (1), or the one before (-1).
    fn next(&mut self, by: i32) {
        let Some(id) = self.current else { return };
        let Some(ws) = self.workspaces.iter().find(|w| w.panes.contains(&id)) else { return };
        let panes: Vec<u64> = ws.panes.iter().copied().filter(|p| self.terms.contains_key(p)).collect();
        let Some(i) = panes.iter().position(|p| *p == id) else { return };
        let j = i as i32 + by;
        if j >= 0 && (j as usize) < panes.len() {
            self.show(panes[j as usize]);
        }
    }

    pub(super) fn set_keyboard(&mut self, on: bool) {
        self.keyboard = on;
        if let Some(w) = &self.window {
            w.set_ime_allowed(on);
        }
        self.dirty = true;
    }

    fn key_row(&mut self, k: Key) {
        let bytes: &[u8] = match k {
            Key::Esc => b"\x1b",
            Key::Tab => b"\t",
            Key::Up => b"\x1b[A",
            Key::Down => b"\x1b[B",
            Key::Right => b"\x1b[C",
            Key::Left => b"\x1b[D",
            Key::Ctrl => {
                self.ctrl = !self.ctrl;
                return;
            }
            Key::Keyboard => {
                let on = !self.keyboard;
                self.set_keyboard(on);
                return;
            }
        };
        self.send(bytes);
    }

    fn act(&mut self, a: Act) {
        match a {
            Act::Larger | Act::Smaller => {
                self.step = (self.step + if a == Act::Larger { 1 } else { -1 }).clamp(-4, 10);
                self.tfont = Self::terminal_font(&self.config, self.scale, self.step);
                self.fit();
            }
            Act::ToEnd => {
                if let Some(t) = self.current.and_then(|c| self.terms.get_mut(&c)) {
                    t.vt.scroll_to_bottom();
                    t.fling = 0.0;
                }
            }
            Act::Keyboard => {
                let on = !self.keyboard;
                self.set_keyboard(on);
            }
        }
    }

    /// Bytes to the terminal shown, which goes to its end to show them.
    fn send(&mut self, bytes: &[u8]) {
        let Some(id) = self.current else { return };
        if let Some(t) = self.terms.get_mut(&id) {
            t.vt.scroll_to_bottom();
            t.fling = 0.0;
        }
        if let Some(c) = &self.client {
            c.input(id, bytes);
        }
        self.dirty = true;
    }

    /// Text from the keyboard (Android's, as a whole): with the key row's
    /// Ctrl held, its first letter as that control character.
    pub(super) fn type_text(&mut self, text: &str) {
        if self.ctrl {
            if let Some(c) = text.chars().next().filter(|c| c.is_ascii_alphabetic() || "@[\\]^_ ".contains(*c)) {
                self.ctrl = false;
                self.send(&[(c.to_ascii_uppercase() as u8) & 0x1f]);
                return;
            }
        }
        self.send(text.as_bytes());
    }

    pub(super) fn scroll_lines(&mut self, lines: f32) {
        if self.drawer.open() {
            self.list_y += lines * dp(self.scale, 20.0) as f32;
        } else if let Some(t) = self.current.and_then(|c| self.terms.get_mut(&c)) {
            t.vt.scroll(lines.round() as isize);
        }
        self.dirty = true;
    }

    pub(super) fn key(&mut self, event: KeyEvent) {
        if event.state != ElementState::Pressed {
            return;
        }
        // Android's back: what is over the terminal goes; else the drawer.
        let back = matches!(event.logical_key, WKey::Named(NamedKey::GoBack | NamedKey::BrowserBack)) || matches!(event.physical_key, PhysicalKey::Code(winit::keyboard::KeyCode::BrowserBack));
        if back {
            if self.sheet.open() {
                self.sheet.go(false);
            } else if self.drawer.open() {
                self.drawer.go(false);
            } else {
                self.drawer.go(true);
            }
            self.dirty = true;
            return;
        }
        let text = event.text.as_deref().unwrap_or("");
        if self.ctrl && !text.is_empty() {
            return self.type_text(text);
        }
        let Some(id) = self.current else { return };
        let PhysicalKey::Code(code) = event.physical_key else {
            if !text.is_empty() {
                self.type_text(text);
            }
            return;
        };
        let m = self.mods;
        let mut mods = 0u16;
        for (on, bit) in [(m.shift_key(), crate::vt::sys::GHOSTTY_MODS_SHIFT), (m.control_key(), crate::vt::sys::GHOSTTY_MODS_CTRL), (m.alt_key(), crate::vt::sys::GHOSTTY_MODS_ALT)] {
            if on {
                mods |= bit as u16;
            }
        }
        let unshifted = match &event.logical_key {
            WKey::Character(s) => s.chars().next().map_or(0, |c| c.to_ascii_lowercase() as u32),
            _ => 0,
        };
        let action = if event.repeat { crate::vt::sys::GHOSTTY_KEY_ACTION_REPEAT } else { crate::vt::sys::GHOSTTY_KEY_ACTION_PRESS };
        let Some(t) = self.terms.get_mut(&id) else { return };
        let bytes = t.vt.encode_key(crate::keys::ghostty(code), mods, action, text, unshifted);
        if !bytes.is_empty() {
            self.send(&bytes);
        } else if !text.is_empty() {
            self.type_text(text);
        }
    }
}
