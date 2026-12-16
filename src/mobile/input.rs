//! The mobile client's input: fingers (a tap, a long press, a drag that
//! scrolls and flings, a swipe to the next terminal, the drawer pulled
//! from the left edge and this terminal's panel from the right, the sheet
//! pulled down), the key row, the actions, and keys typed.

use super::*;
use crate::canvas::icons;
use winit::event::{ElementState, KeyEvent, TouchPhase};
use winit::keyboard::{Key as WKey, NamedKey, PhysicalKey};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Key {
    Esc,
    Tab,
    Ctrl,
    Alt,
    Up,
    Down,
    Left,
    Right,
    Keyboard,
    Enter,
    Home,
    End,
    /// A character the phone's keyboard keeps a page away.
    Char(char),
}

/// The key row of one row (Settings › Terminal › Two rows off).
pub(super) const KEYS: [Key; 8] = [Key::Esc, Key::Tab, Key::Ctrl, Key::Up, Key::Down, Key::Left, Key::Right, Key::Keyboard];

/// The key row of two rows (K1 on the "jot: Android" canvas, the user's
/// pick 2026-12-16, as Termux's): the keys a shell and Claude Code want,
/// then the characters a phone's keyboard hides, the keyboard and Enter.
pub(super) const KEYS2: [[Key; 8]; 2] = [
    [Key::Esc, Key::Tab, Key::Ctrl, Key::Alt, Key::Left, Key::Up, Key::Down, Key::Right],
    [Key::Char('/'), Key::Char('|'), Key::Char('-'), Key::Char('~'), Key::Home, Key::End, Key::Keyboard, Key::Enter],
];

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
            Key::Alt => "Alt",
            Key::Enter => "Enter",
            Key::Home => "Home",
            Key::End => "End",
            Key::Char('/') => "/",
            Key::Char('|') => "|",
            Key::Char('-') => "-",
            Key::Char('~') => "~",
            Key::Char(_) => "?",
            _ => "Ctrl",
        }
    }
}

/// What can be done, from a sheet, a panel or a button.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Act {
    NewTerminal,
    Paste,
    CtrlC,
    Larger,
    Smaller,
    ToEnd,
    Keyboard,
    Settings,
    CopyScreen,
    /// What a sheet shows, tapped in the terminal.
    Copy,
    Insert,
    Open,
    /// Ctrl K with its name to type.
    Rename,
    /// Ctrl K's Output scope.
    Find,
    Machines,
    /// Claude asking: its first choice (1), or Esc.
    Allow,
    Deny,
}

/// The ⋮ sheet (H2 on the "jot: Android" canvas, the user's pick
/// 2026-12-16): four tiles for what is done most, then rounded groups,
/// the text size a stepper in its row, › where a page follows.
pub(super) const TILES: [Act; 4] = [Act::CopyScreen, Act::Paste, Act::Rename, Act::NewTerminal];
/// The tiles when Claude is asking for an answer.
pub(super) const TILES_ASKED: [Act; 4] = [Act::Allow, Act::Deny, Act::CopyScreen, Act::Keyboard];
pub(super) const THIS_TERMINAL: [Act; 4] = [Act::Larger, Act::Find, Act::CtrlC, Act::ToEnd];
pub(super) const ELSEWHERE: [Act; 2] = [Act::Machines, Act::Settings];

impl Act {
    pub fn icon(self) -> char {
        match self {
            Act::Rename => icons::PENCIL,
            Act::Find => icons::SEARCH,
            Act::Machines => icons::MONITOR,
            Act::Allow => icons::CHECK,
            Act::Deny => icons::CLOSE,
            Act::NewTerminal => icons::PLUS,
            Act::Paste => icons::CLIPBOARD,
            Act::CtrlC => icons::STOP,
            Act::Larger => icons::PLUS,
            Act::Smaller => icons::MINUS,
            Act::ToEnd => icons::ARROW_DOWN,
            Act::Keyboard => icons::KEYBOARD,
            Act::Settings => icons::SETTINGS,
            Act::CopyScreen | Act::Copy => icons::COPY,
            Act::Insert => icons::TERMINAL,
            Act::Open => icons::OPEN,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Act::NewTerminal => "New terminal",
            Act::Paste => "Paste",
            Act::CtrlC => "Stop (Ctrl C)",
            Act::Larger => "Larger text",
            Act::Smaller => "Smaller text",
            Act::ToEnd => "Jump to the end",
            Act::Keyboard => "Keyboard",
            Act::Settings => "Settings",
            Act::CopyScreen => "Copy the screen",
            Act::Copy => "Copy",
            Act::Insert => "Type it in the terminal",
            Act::Open => "Open",
            Act::Rename => "Rename",
            Act::Find => "Find in output",
            Act::Machines => "Machines",
            Act::Allow => "Allow",
            Act::Deny => "Deny",
        }
    }

    /// Under a button's icon.
    pub fn short(self) -> &'static str {
        match self {
            Act::CopyScreen => "Copy",
            Act::CtrlC => "Stop",
            Act::NewTerminal => "New",
            Act::Insert => "Type",
            other => other.word(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Gesture {
    /// Not told apart yet: a tap, or a long press, if it ends so.
    Undecided,
    /// The terminal scrolled with the finger.
    Scroll,
    /// Sideways over the terminal: the next one of its workspace.
    Swipe,
    /// A side panel, held: from where it was.
    /// In from the left edge over a terminal: back to the list.
    Back,
    Right(f32),
    /// A panel's list scrolled.
    List,
    /// The sheet, held.
    Sheet,
    /// A full-screen program zoomed in: the view follows the finger.
    Pan,
    /// Held long enough: the long press took while the finger was down;
    /// letting go does nothing more.
    Held,
    /// A key of the key row held: it repeats.
    Repeat(Key),
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Finger {
    id: u64,
    from: (f32, f32),
    last: (f32, f32),
    began: Instant,
    at: Instant,
    carry: f32,
    gesture: Gesture,
}

/// Held this long without moving: a long press.
const LONG: Duration = Duration::from_millis(450);

impl Mobile {
    pub(super) fn finger_event(&mut self, phase: TouchPhase, id: u64, x: f32, y: f32) {
        let slop = dp(self.scale, 8.0) as f32;
        let edge = dp(self.scale, 28.0) as f32;
        match phase {
            // A second finger on a full-screen program: a pinch.
            TouchPhase::Started if self.full_screen() && self.finger.is_some_and(|f| f.id != id) => {
                if let Some(f) = self.finger.take() {
                    self.pinch_start((f.id, f.last), (id, (x, y)));
                }
            }
            TouchPhase::Moved if self.pinch.is_some() => self.pinch_move(id, (x, y)),
            TouchPhase::Ended | TouchPhase::Cancelled if self.pinch.is_some() => self.pinch_end(),
            TouchPhase::Started => {
                let now = Instant::now();
                self.finger = Some(Finger { id, from: (x, y), last: (x, y), began: now, at: now, carry: 0.0, gesture: Gesture::Undecided });
                // What is under the finger lights, as a button pressed.
                self.pressed = self.hits.iter().rev().find(|(r, _)| r.contains(x as i32, y as i32)).filter(|(_, h)| !matches!(h, Hit::Panel | Hit::Scrim)).map(|(r, _)| (*r, None));
                self.dirty = true;
                // A touch stops a flick.
                if let Some(t) = self.current.and_then(|c| self.terms.get_mut(&c)) {
                    t.fling = 0.0;
                }
                self.list_v = 0.0;
                self.flick = None;
                self.over_v = 0.0;
                self.samples.clear();
                self.track_y(y);
            }
            TouchPhase::Moved => {
                let Some(mut f) = self.finger.filter(|f| f.id == id) else { return };
                let (dx, dy) = (x - f.from.0, y - f.from.1);
                if f.gesture == Gesture::Undecided && (dx.abs() > slop || dy.abs() > slop) {
                    // Moved: no press, a scroll or a swipe.
                    self.pressed = None;
                    let sideways = dx.abs() > dy.abs();
                    let w = self.canvas.width as f32;
                    f.gesture = if self.page.open() || self.finder.open() {
                        Gesture::List
                    } else if self.sheet.open() {
                        Gesture::Sheet
                    } else if self.right.open() {
                        if sideways { Gesture::Right(self.right.shown()) } else { Gesture::List }
                    } else if self.home {
                        Gesture::List
                    } else if self.full_screen() && self.zoom > 1.0 && f.from.0 >= edge {
                        Gesture::Pan
                    } else if sideways && f.from.0 < edge && dx > 0.0 {
                        Gesture::Back
                    } else if sideways && f.from.0 > w - edge && dx < 0.0 && self.current.is_some() {
                        Gesture::Right(0.0)
                    } else if sideways {
                        Gesture::Swipe
                    } else {
                        Gesture::Scroll
                    };
                }
                let side = self.drawer_w().max(1) as f32;
                match f.gesture {
                    Gesture::Pan => self.pan_by(x - f.last.0, y - f.last.1),
                    // The terminal follows the finger sideways.
                    Gesture::Swipe => {
                        self.swipe_dx = dx;
                        self.slide = None;
                        self.dirty = true;
                    }
                    Gesture::Right(start) => {
                        self.right.held = Some(start - dx / side);
                        self.dirty = true;
                    }
                    Gesture::Sheet => {
                        self.sheet.held = Some(1.0 - (dy.max(0.0) / dp(self.scale, 320.0) as f32));
                        self.dirty = true;
                    }
                    Gesture::List => {
                        if self.overlay_open() {
                            // Ctrl K, This terminal, Settings: their own lists.
                            self.over_y -= y - f.last.1;
                            self.track_y(y);
                        } else if self.home && !self.sheet.open() {
                            self.list_y -= y - f.last.1;
                            // Its speed, pixels a second, for the flick at the end.
                            self.track_y(y);
                        }
                        self.dirty = true;
                    }
                    Gesture::Scroll => {
                        // The content follows the finger: down shows what is above.
                        let line = self.tfont.cell_h.max(1) as f32;
                        f.carry += (y - f.last.1) / line;
                        self.track_y(y);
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
                // Let go: the press fades.
                if let Some(p) = &mut self.pressed {
                    p.1 = Some(Instant::now());
                }
                if phase == TouchPhase::Cancelled {
                    // Whatever the finger held settles where it was going.
                    self.right.go(self.right.shown() > 0.5);
                    if self.sheet.held.is_some() {
                        self.sheet.go(self.sheet.shown() > 0.6);
                    }
                    if self.swipe_dx != 0.0 {
                        self.slide = Some((Instant::now(), self.swipe_dx));
                        self.swipe_dx = 0.0;
                    }
                    self.dirty = true;
                    return;
                }
                let dx = x - f.from.0;
                match f.gesture {
                    Gesture::Undecided if f.began.elapsed() >= LONG => self.long_press(x, y),
                    // Two taps on a full-screen program: back to fit.
                    Gesture::Undecided if self.full_screen() && self.term_area().contains(x as i32, y as i32) && self.last_tap.is_some_and(|t| t.elapsed() < Duration::from_millis(320)) => {
                        self.last_tap = None;
                        self.unzoom();
                    }
                    Gesture::Undecided => {
                        self.last_tap = Some(Instant::now());
                        self.tap(x, y);
                    }
                    // In from the left edge, far enough: back to the list.
                    Gesture::Back => {
                        if dx > self.canvas.width as f32 / 5.0 {
                            self.go_home();
                        }
                    }
                    Gesture::Right(_) => {
                        let open = self.right.shown() > 0.5;
                        self.right.go(open);
                    }
                    Gesture::Sheet => {
                        let keep = self.sheet.shown() > 0.6;
                        self.sheet.go(keep);
                    }
                    // A flick goes on, as Android's (fling.rs).
                    Gesture::Scroll => self.fling_start(),
                    Gesture::List if self.home || self.overlay_open() => self.fling_start(),
                    // Sideways: the next terminal of the workspace (or the one
                    // before, round), sliding in from the side the finger left
                    // (the user: instant was confusing); not far enough, the
                    // terminal springs back.
                    Gesture::Swipe => {
                        let w = self.canvas.width as f32;
                        let fast = f.at.elapsed() < Duration::from_millis(80) && (dx / f.began.elapsed().as_secs_f32().max(0.01)).abs() > w * 1.5;
                        let was = self.current;
                        if dx.abs() > w / 4.0 || (fast && dx.abs() > w / 10.0) {
                            self.next_round(if dx < 0.0 { 1 } else { -1 });
                        }
                        let from = if self.current != was {
                            // The new one comes in from where the old one went.
                            if dx < 0.0 { w + dx } else { -(w - dx) }
                        } else {
                            dx
                        };
                        self.swipe_dx = 0.0;
                        self.slide = Some((Instant::now(), from));
                    }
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

    pub(super) fn hit_at(&self, x: i32, y: i32) -> Option<Hit> {
        self.hits.iter().rev().find(|(r, _)| r.contains(x, y)).map(|(_, h)| *h)
    }

    fn close_over(&mut self) {
        if self.finder.open() {
            self.close_finder();
        } else if self.sheet.open() {
            self.sheet.go(false);
        } else if self.right.open() {
            self.right.go(false);
        }
    }

    /// Back to the list (home), from a terminal.
    pub(super) fn go_home(&mut self) {
        // Back: the terminal goes off to the right, the list under it.
        if !self.home {
            self.page_move(false);
        }
        self.home = true;
        self.set_keyboard(false);
        self.right.go(false);
        self.dirty = true;
    }

    pub(super) fn tap(&mut self, x: f32, y: f32) {
        let (x, y) = (x as i32, y as i32);
        match self.hit_at(x, y) {
            Some(Hit::Back) => {
                if self.right.open() {
                    self.close_term_page();
                } else {
                    self.go_home();
                }
            }
            Some(Hit::Machines) => {
                self.note_seen();
                self.sheet_of = SheetOf::Machines;
                self.sheet.go(true);
            }
            // From a terminal (its workspace under its name): another
            // workspace's terminal shown last, else its first.
            Some(Hit::Chip(Some(wi))) if !self.home => {
                self.sheet.go(false);
                let found = self.workspaces.get(wi).map(|ws| (ws.name.clone(), self.prefs.recent.iter().copied().find(|r| ws.panes.contains(r)).or_else(|| ws.panes.iter().copied().find(|p| self.terms.contains_key(p)))));
                match found {
                    Some((name, Some(id))) => {
                        self.show(id);
                        self.say(&name);
                    }
                    Some((_, None)) => self.say("No terminals there"),
                    None => {}
                }
            }
            Some(Hit::Chip(w)) => {
                // A chip narrows the list to its workspace; again, or All,
                // shows everything.
                self.ws_filter = if w == self.ws_filter { None } else { w };
                self.list_y = 0.0;
                if self.sheet.open() {
                    self.sheet.go(false);
                }
            }
            Some(Hit::HomeFilter) => {
                self.home_q_on = true;
                self.set_keyboard(true);
            }
            Some(Hit::HomeClear) => {
                self.home_q.clear();
                self.home_q_on = false;
                self.set_keyboard(false);
            }
            Some(Hit::MoreWs) => {
                self.sheet_of = SheetOf::Workspaces;
                self.sheet.go(true);
            }
            Some(Hit::Machine(i)) => {
                self.note_seen();
                self.sheet.go(false);
                self.switch_machine(i);
            }
            Some(Hit::More) => {
                self.sheet_of = SheetOf::Actions;
                self.sheet.go(true);
            }
            Some(Hit::Info) => self.open_term_page(),
            Some(Hit::Scrim) => self.close_over(),
            Some(Hit::Panel) => {}
            Some(Hit::Row(id)) => {
                self.show(id);
            }
            Some(Hit::Key(k)) => self.key_row(k),
            Some(Hit::Act(a)) => {
                let from_sheet = self.sheet.open();
                self.act(a);
                // The text size's stepper stays to be stepped again; Machines
                // turns the sheet into its own.
                if from_sheet && !matches!(a, Act::Larger | Act::Smaller | Act::Machines) {
                    self.sheet.go(false);
                }
            }
            Some(Hit::Tab(t)) => {
                self.tab = t;
                self.over_reset();
                self.lit_cmd = None;
                self.tfind_on = t == super::term_page::Tab::Find;
                self.set_keyboard(self.tfind_on);
            }
            Some(Hit::TCmd(i)) => {
                if self.tab == super::term_page::Tab::Outline {
                    // The outline: there.
                    if let Some(t) = self.current.and_then(|c| self.terms.get_mut(&c)) {
                        if let Some(row) = t.commands.get(i).map(|c| c.row) {
                            t.vt.scroll_to(row);
                            t.fling = 0.0;
                        }
                    }
                    self.close_term_page();
                } else {
                    self.lit_cmd = if self.lit_cmd == Some(i) { None } else { Some(i) };
                }
            }
            Some(Hit::TCmdAct(a)) => self.cmd_act(a),
            Some(Hit::Answer(n)) => self.send(n.to_string().as_bytes()),
            Some(Hit::Menu(i)) => self.menu_do(i),
            // The header's folder: its menu (copy, a terminal there).
            Some(Hit::Folder) => self.long_press(x as f32, y as f32),
            Some(Hit::TFind) => {
                self.tfind_on = true;
                self.set_keyboard(true);
            }
            Some(Hit::TLine(i)) => self.tfind_pick(i),
            Some(Hit::RunNext) => {
                self.close_term_page();
                self.open_finder();
                self.pick(super::finder::Pick::Scope(super::finder::Scope::Run));
            }
            Some(Hit::Set(h)) => self.set_do(h),
            Some(Hit::Title) => self.open_finder(),
            Some(Hit::Search) => self.set_keyboard(true),
            Some(Hit::Pick(i)) => {
                if let Some(p) = self.picks.get(i).cloned() {
                    self.pick(p);
                }
            }
            None => {
                // On the terminal: a link, a path or a word there is picked, in
                // its sheet; else the keyboard, to type.
                if self.term_area().contains(x, y) {
                    if let Some(pick) = self.pick_at(x, y, false) {
                        self.sheet_of = SheetOf::Pick(pick);
                        self.sheet.go(true);
                    } else if self.prefs.keyboard_on_tap {
                        self.set_keyboard(true);
                    }
                }
            }
        }
        self.dirty = true;
    }

    /// What is at a point of the terminal: the run of text without spaces
    /// there (a link, a path or a word, as it looks), or its whole line.
    pub(super) fn pick_at(&self, x: i32, y: i32, line: bool) -> Option<Pick> {
        self.current?;
        // Traced back through the lines as drawn to the phone's width: the
        // whole line, though the phone shows it on several rows.
        let a = self.term_area();
        let (cw, ch) = (self.tfont.cell_w.max(1), self.tfont.cell_h.max(1));
        let w = &self.wrapped;
        let k = w.first + ((y - a.y) / ch).max(0) as usize;
        let &(li, start) = w.rows.get(k)?;
        let text: &Vec<char> = w.lines.get(li)?;
        let col = start + ((x - a.x) / cw).max(0) as usize;
        if line {
            let s: String = text.iter().collect::<String>().trim().to_string();
            return (!s.is_empty()).then_some(Pick { text: s, kind: PickKind::Line, at: (x, y) });
        }
        if text.get(col).is_none_or(|c| c.is_whitespace()) {
            return None;
        }
        let (mut i, mut j) = (col, col);
        while i > 0 && !text[i - 1].is_whitespace() {
            i -= 1;
        }
        while j + 1 < text.len() && !text[j + 1].is_whitespace() {
            j += 1;
        }
        let raw: String = text[i..=j].iter().collect();
        let s = raw.trim_matches(|c: char| "\"'`()[]{}<>,;:.".contains(c)).to_string();
        if s.is_empty() {
            return None;
        }
        let kind = if s.starts_with("http://") || s.starts_with("https://") {
            PickKind::Link
        } else if s.contains('/') || s.starts_with('~') {
            PickKind::Path
        } else {
            PickKind::Word
        };
        Some(Pick { text: s, kind, at: (x, y) })
    }

    /// The next terminal of its workspace (1), or the one before (-1).
    /// A key while the landing page's filter is up: Enter opens the first
    /// terminal it leaves, Esc leaves the field.
    pub(super) fn home_key(&mut self, named: Option<&winit::keyboard::NamedKey>, text: &str) {
        use winit::keyboard::NamedKey;
        match named {
            Some(NamedKey::Backspace) => {
                self.home_q.pop();
            }
            Some(NamedKey::Enter) => {
                let q = self.home_q.trim().to_lowercase();
                let first = self.workspaces.iter().flat_map(|w| w.panes.iter().copied()).chain(self.terms.keys().copied()).find(|id| self.terms.contains_key(id) && (self.name_of(*id).to_lowercase().contains(&q) || self.folder_of(*id).to_lowercase().contains(&q)));
                if let Some(id) = first {
                    self.home_q_on = false;
                    self.set_keyboard(false);
                    self.show(id);
                }
            }
            Some(NamedKey::Escape) => {
                self.home_q_on = false;
                self.set_keyboard(false);
            }
            _ => {
                if !text.is_empty() && !text.chars().any(|c| c.is_control()) {
                    self.home_q.push_str(text);
                    self.list_y = 0.0;
                }
            }
        }
        self.dirty = true;
    }

    /// The next terminal (`by` 1) or the one before (-1) of the shown one's
    /// workspace, from the last round to the first; one in no workspace
    /// goes along those in none. Its name said, as it changes.
    pub(super) fn next_round(&mut self, by: i32) {
        let Some(id) = self.current else { return };
        let panes: Vec<u64> = match self.workspaces.iter().find(|w| w.panes.contains(&id)) {
            Some(ws) => ws.panes.iter().copied().filter(|p| self.terms.contains_key(p)).collect(),
            None => {
                let listed: Vec<u64> = self.workspaces.iter().flat_map(|w| w.panes.iter().copied()).collect();
                let mut loose: Vec<u64> = self.terms.keys().copied().filter(|p| !listed.contains(p)).collect();
                loose.sort();
                loose
            }
        };
        let Some(i) = panes.iter().position(|p| *p == id) else { return };
        if panes.len() < 2 {
            self.say("The only terminal here");
            return;
        }
        let j = (i as i32 + by).rem_euclid(panes.len() as i32) as usize;
        self.show(panes[j]);
        let name = self.name_of(panes[j]);
        self.say(&format!("{} · {} of {}", name, j + 1, panes.len()));
    }

    pub(super) fn set_keyboard(&mut self, on: bool) {
        self.keyboard = on;
        if let Some(w) = &self.window {
            w.set_ime_allowed(on);
        }
        self.dirty = true;
    }

    fn key_row(&mut self, k: Key) {
        platform::buzz(platform::Buzz::Key);
        let bytes: &[u8] = match k {
            Key::Esc => b"\x1b",
            Key::Tab => b"\t",
            Key::Up => b"\x1b[A",
            Key::Down => b"\x1b[B",
            Key::Right => b"\x1b[C",
            Key::Left => b"\x1b[D",
            Key::Enter => b"\r",
            Key::Home => b"\x1b[H",
            Key::End => b"\x1b[F",
            Key::Char(ch) => {
                let mut buf = [0u8; 4];
                let s = ch.encode_utf8(&mut buf).to_string();
                return self.type_text(&s);
            }
            Key::Ctrl => {
                self.ctrl = !self.ctrl;
                self.dirty = true;
                return;
            }
            Key::Alt => {
                self.alt = !self.alt;
                self.dirty = true;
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

    pub(super) fn say(&mut self, word: &str) {
        // Android 13 and on say a copy themselves; once is enough.
        if word.starts_with("Copied") && platform::says_copied() {
            return;
        }
        self.told = Some((word.to_string(), Instant::now()));
    }

    pub(super) fn act(&mut self, a: Act) {
        let picked = match &self.sheet_of {
            SheetOf::Pick(p) => Some(p.text.clone()),
            _ => None,
        };
        match a {
            Act::NewTerminal => self.new_terminal(),
            Act::Paste => {
                if let Some(text) = platform::paste() {
                    let bytes = self.current.and_then(|c| self.terms.get(&c)).map(|t| t.vt.encode_paste(&text)).unwrap_or_else(|| text.into_bytes());
                    self.send(&bytes);
                } else {
                    self.say("Nothing to paste");
                }
            }
            Act::CtrlC => self.send(&[0x03]),
            Act::Larger => self.text_size(1),
            Act::Smaller => self.text_size(-1),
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
            Act::Settings => {
                self.set_page = super::settings::SetPage::Top;
                self.over_reset();
                self.set_query.clear();
                self.set_searching = false;
                self.page.go(true);
            }
            Act::CopyScreen => {
                let text = self.screen_text();
                let ok = platform::copy(&text);
                self.say(if ok { "Copied the screen" } else { "Could not copy" });
                self.right.go(false);
            }
            Act::Copy => {
                if let Some(t) = picked {
                    let ok = platform::copy(&t);
                    self.say(if ok { "Copied" } else { "Could not copy" });
                }
            }
            Act::Insert => {
                if let Some(t) = picked {
                    self.send(format!("{t} ").as_bytes());
                }
            }
            Act::Open => {
                if let Some(t) = picked {
                    if !platform::open(&t) {
                        self.say("Could not open it");
                    }
                }
            }
            Act::Rename => {
                self.sheet.go(false);
                self.open_finder();
                self.pick(super::finder::Pick::Rename);
            }
            Act::Find => {
                self.sheet.go(false);
                self.open_finder();
                self.pick(super::finder::Pick::Scope(super::finder::Scope::Output));
            }
            Act::Machines => {
                self.sheet_of = SheetOf::Machines;
                self.sheet.go(true);
                return;
            }
            // Claude Code's choices are its numbers; Esc says no.
            Act::Allow => self.send(b"1"),
            Act::Deny => self.send(b"\x1b"),
        }
        self.dirty = true;
    }

    /// The terminal's screen, as text.
    fn screen_text(&self) -> String {
        let Some(t) = self.current.and_then(|c| self.terms.get(&c)) else { return String::new() };
        let (_, offset, len) = t.vt.scrollbar();
        let mut out = String::new();
        let mut chars = Vec::new();
        for r in offset..offset + len {
            t.vt.screen_row_chars(r, t.cols, &mut chars);
            let line: String = chars.iter().map(|c| if *c == '\0' { ' ' } else { *c }).collect();
            out.push_str(line.trim_end());
            out.push('\n');
        }
        out.trim_end().to_string()
    }

    /// A new terminal on the machine, in the folder of the one shown (else
    /// home), shown at once.
    fn new_terminal(&mut self) {
        let cwd = self.current.and_then(|c| self.terms.get(&c)).map(|t| t.cwd.clone()).unwrap_or_default();
        self.start("", &cwd);
    }

    /// A new terminal running `cmd` (a shell when empty) in `cwd` (home
    /// when empty, ~ as home), shown at once.
    pub(super) fn start(&mut self, cmd: &str, cwd: &str) {
        let Some(client) = self.client.clone() else { return };
        let cwd = match cwd.strip_prefix('~') {
            Some(rest) => std::env::var("JOT_REMOTE_HOME").ok().or_else(|| home_of(&self.current.and_then(|c| self.terms.get(&c)).map(|t| t.cwd.clone()).unwrap_or_default())).map(|h| format!("{h}{rest}")).unwrap_or_default(),
            None => cwd.to_string(),
        };
        let a = self.term_area();
        let (cw, ch) = (self.tfont.cell_w.max(1), self.tfont.cell_h.max(1));
        let (cols, rows) = ((a.w / cw).max(10) as u16, (a.h / ch).max(4) as u16);
        let key = format!("m{:x}", crate::mux::now_ms());
        match client.spawn(cmd, std::path::Path::new(&cwd), cols, rows, ((cols as i32 * cw) as u32, (rows as i32 * ch) as u32), &key) {
            Ok((pane, _)) => {
                self.hold(vec![Held { pane, pid: 0, cmd: String::new(), log: Vec::new(), tee: None, queue: Default::default() }]);
                self.show(pane);
            }
            Err(e) => self.say(&format!("Could not start one: {e}")),
        }
    }

    /// Bytes to the terminal shown, which goes to its end to show them.
    pub(super) fn send(&mut self, bytes: &[u8]) {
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
        if self.page.want && self.set_searching {
            return self.settings_key(None, text);
        }
        if self.right.want && self.tfind_on {
            return self.tfind_key(None, text);
        }
        if self.home && self.home_q_on && !self.finder.want && !self.page.want {
            return self.home_key(None, text);
        }
        if self.finder.want {
            return self.finder_key(None, text);
        }
        // Alt held: the text after Esc, as a terminal's Meta sends it.
        let alt = std::mem::take(&mut self.alt);
        if self.ctrl {
            if let Some(c) = text.chars().next().filter(|c| c.is_ascii_alphabetic() || "@[\\]^_ ".contains(*c)) {
                self.ctrl = false;
                let ctl = (c.to_ascii_uppercase() as u8) & 0x1f;
                if alt {
                    self.send(&[0x1b, ctl]);
                } else {
                    self.send(&[ctl]);
                }
                return;
            }
        }
        if alt {
            let mut bytes = vec![0x1b];
            bytes.extend_from_slice(text.as_bytes());
            self.send(&bytes);
        } else {
            self.send(text.as_bytes());
        }
    }

    pub(super) fn scroll_lines(&mut self, lines: f32) {
        if self.home {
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
        // Android's back: what is over the terminal goes; else back to the list.
        let back = matches!(event.logical_key, WKey::Named(NamedKey::GoBack | NamedKey::BrowserBack)) || matches!(event.physical_key, PhysicalKey::Code(winit::keyboard::KeyCode::BrowserBack));
        if back {
            if self.page.open() {
                self.settings_back();
            } else if self.finder.open() || self.sheet.open() || self.right.open() {
                self.close_over();
            } else if !self.home {
                self.go_home();
            } else if self.home_q_on || !self.home_q.is_empty() {
                // On the list: its filter first.
                self.home_q.clear();
                self.home_q_on = false;
                self.set_keyboard(false);
            } else if self.ws_filter.is_some() {
                self.ws_filter = None;
            } else {
                // Nothing left to close: the app to the background, as
                // Android's own do (it did nothing).
                platform::to_background();
            }
            self.dirty = true;
            return;
        }
        let text = event.text.as_deref().unwrap_or("");
        // Its text, kept a moment: an input method may say it again.
        if !text.is_empty() {
            self.keyed = Some((text.to_string(), Instant::now()));
        }
        // Settings' search up: the keys are its field's.
        if self.page.want && self.set_searching {
            let named = match &event.logical_key {
                WKey::Named(n) => Some(*n),
                _ => None,
            };
            return self.settings_key(named.as_ref(), text);
        }
        // The landing page's filter: the keys are its field's.
        if self.home && self.home_q_on && !self.finder.want && !self.page.want {
            let named = match &event.logical_key {
                WKey::Named(n) => Some(*n),
                _ => None,
            };
            return self.home_key(named.as_ref(), text);
        }
        // This terminal's Find up: the keys are its field's.
        if self.right.want && self.tfind_on {
            let named = match &event.logical_key {
                WKey::Named(n) => Some(*n),
                _ => None,
            };
            return self.tfind_key(named.as_ref(), text);
        }
        // The switcher up: the keys are its field's.
        if self.finder.want {
            let named = match &event.logical_key {
                WKey::Named(n) => Some(*n),
                _ => None,
            };
            return self.finder_key(named.as_ref(), text);
        }
        if (self.ctrl || self.alt) && !text.is_empty() {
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

impl Mobile {
    /// A finger held still: a long press takes at LONG, while it is down
    /// (a heavy click, then its menu); on an arrow of the key row, the
    /// key repeats after 400 ms, every 50. When to look again, if a finger
    /// is down.
    pub(super) fn held_tick(&mut self) -> Option<Instant> {
        let mut f = self.finger?;
        let now = Instant::now();
        match f.gesture {
            Gesture::Undecided => {
                let held = f.began.elapsed();
                let key = match self.hit_at(f.from.0 as i32, f.from.1 as i32) {
                    Some(Hit::Key(k)) if matches!(k, Key::Up | Key::Down | Key::Left | Key::Right) => Some(k),
                    _ => None,
                };
                if let Some(k) = key {
                    if held >= Duration::from_millis(400) {
                        self.key_row(k);
                        f.gesture = Gesture::Repeat(k);
                        f.at = now;
                    }
                } else if held >= LONG {
                    f.gesture = Gesture::Held;
                    self.finger = Some(f);
                    platform::buzz(platform::Buzz::Hold);
                    self.long_press(f.from.0, f.from.1);
                    self.dirty = true;
                    return None;
                }
                self.finger = Some(f);
                Some(f.began + if key.is_some() { Duration::from_millis(400) } else { LONG })
            }
            Gesture::Repeat(k) => {
                if f.at.elapsed() >= Duration::from_millis(50) {
                    self.key_row(k);
                    f.at = now;
                    self.finger = Some(f);
                }
                Some(f.at + Duration::from_millis(50))
            }
            _ => None,
        }
    }
}
