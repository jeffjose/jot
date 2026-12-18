//! The mobile client's settings, nested (Proposal 4 on the "jot: Android"
//! canvas, the user's pick 2026-12-16): a page of topics with a search,
//! each topic its own page with "‹ Settings" to go back, in from the right
//! as Android's are.
//!
//! This phone: Typing (the key row, its two rows, the keyboard on a tap),
//! Display (the terminal's text size), Connection (where, how it is,
//! connect again). On the machine: its workspaces (a tap goes to one on
//! the list) and the machines. About.
//!
//! Not yet: the desktop's own pages (Appearance, Terminal, General) as the
//! canvas has them; the session has no message yet to change a machine's
//! config.toml from afar.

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
    Open(SetPage),
    Search,
    /// A workspace of Settings › Workspaces: the list narrowed to it.
    Workspace(usize),
    /// Sign in with Google (or out): machines reached from anywhere.
    Google,
}

/// A page of Settings.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) enum SetPage {
    #[default]
    Top,
    Typing,
    Display,
    Connection,
    Workspaces,
    Machines,
    About,
}

impl SetPage {
    fn title(self) -> &'static str {
        match self {
            SetPage::Top => "Settings",
            SetPage::Typing => "Typing",
            SetPage::Display => "Display",
            SetPage::Connection => "Connection",
            SetPage::Workspaces => "Workspaces",
            SetPage::Machines => "Machines",
            SetPage::About => "About",
        }
    }

    fn icon(self) -> char {
        match self {
            SetPage::Top => icons::SETTINGS,
            SetPage::Typing => icons::KEYBOARD,
            SetPage::Display => icons::TEXT_SIZE,
            SetPage::Connection => icons::MONITOR,
            SetPage::Workspaces => icons::LAYERS,
            SetPage::Machines => icons::MONITOR,
            SetPage::About => icons::SETTINGS,
        }
    }
}

/// Every setting by name, for the search: its page, its name.
const LINES: [(SetPage, &str); 10] = [
    (SetPage::Typing, "Key row"),
    (SetPage::Typing, "Two rows"),
    (SetPage::Typing, "Keyboard on a tap"),
    (SetPage::Display, "Text size"),
    (SetPage::Connection, "Machine"),
    (SetPage::Connection, "Status"),
    (SetPage::Connection, "Connect again"),
    (SetPage::Workspaces, "Workspaces"),
    (SetPage::Machines, "Machines"),
    (SetPage::About, "Version"),
];

/// What a row shows at its end.
enum End {
    Text(String),
    Switch(bool),
    Stepper(String),
    /// What it is set to, and ›: a page follows.
    Next(String),
    None,
}

/// A row of a card.
struct Line {
    /// An icon, in a color (0: dim).
    glyph: Option<(char, u32)>,
    /// A workspace's mark in its color, in place of an icon.
    mark: Option<(char, u32)>,
    title: String,
    under: String,
    end: End,
    hit: Option<SetHit>,
}

impl Line {
    fn new(title: &str) -> Line {
        Line { glyph: None, mark: None, title: title.to_string(), under: String::new(), end: End::None, hit: None }
    }
}

impl Mobile {
    pub(super) fn set_do(&mut self, h: SetHit) {
        match h {
            SetHit::Back => self.settings_back(),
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
            SetHit::Open(p) => {
                self.set_page = p;
                self.over_reset();
                self.set_query.clear();
                self.set_searching = false;
                self.set_keyboard(false);
            }
            SetHit::Search => {
                self.set_searching = true;
                self.set_keyboard(true);
            }
            SetHit::Google => self.google(),
            SetHit::Workspace(i) => {
                self.ws_filter = Some(i);
                self.list_y = 0.0;
                self.page.go(false);
                self.set_page = SetPage::Top;
                self.go_home();
            }
        }
        self.dirty = true;
    }

    /// Back: a topic to the top page; the search off; else Settings shut.
    pub(super) fn settings_back(&mut self) {
        if self.set_page != SetPage::Top {
            self.set_page = SetPage::Top;
        } else if self.set_searching || !self.set_query.is_empty() {
            self.set_searching = false;
            self.set_query.clear();
            self.set_keyboard(false);
        } else {
            self.page.go(false);
        }
        self.dirty = true;
    }

    /// A key while Settings' search is up.
    pub(super) fn settings_key(&mut self, named: Option<&winit::keyboard::NamedKey>, text: &str) {
        use winit::keyboard::NamedKey;
        match named {
            Some(NamedKey::Backspace) => {
                self.set_query.pop();
            }
            Some(NamedKey::Enter) => {
                if let Some((p, _)) = self.settings_found().first().copied() {
                    self.set_do(SetHit::Open(p));
                }
            }
            Some(NamedKey::Escape) => self.settings_back(),
            _ => {
                if !text.is_empty() && !text.chars().any(|c| c.is_control()) {
                    self.set_query.push_str(text);
                }
            }
        }
        self.dirty = true;
    }

    /// The settings that have what is typed.
    fn settings_found(&self) -> Vec<(SetPage, &'static str)> {
        let q = self.set_query.trim();
        LINES
            .iter()
            .copied()
            .filter(|(p, name)| crate::app::finder::find_in(name, q).is_some() || crate::app::finder::find_in(p.title(), q).is_some())
            .collect()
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

    /// Google, as a row: who is signed in (or how to), and what reaching
    /// by key is doing now (waiting for Google, an error).
    fn google_line(&self) -> Line {
        let g = crate::reach::State::load().google;
        let shield = crate::app::solar_icon("shield-check").unwrap_or(icons::INFO);
        let (title, end, under) = match &g {
            Some(g) => (g.email.clone(), "Sign out", "Machines linked to it reached from anywhere"),
            None => ("Google".to_string(), "Sign in", "Sign in to reach your machines from anywhere"),
        };
        let under = if self.reach_says.is_empty() || self.reach_says.starts_with("Signed in as") { under.to_string() } else { self.reach_says.clone() };
        Line { glyph: Some((shield, 0)), mark: None, title, under, end: End::Next(end.into()), hit: Some(SetHit::Google) }
    }

    fn status_words(&self) -> String {
        match &self.link {
            Link::Up => "Connected".to_string(),
            Link::Reaching => "Connecting".to_string(),
            Link::Down(why) => why.clone(),
        }
    }

    /// What the page shown has: cards, each a head and its rows.
    fn settings_cards(&self) -> Vec<(String, Vec<Line>)> {
        let nav = |p: SetPage, value: String, under: String| Line { glyph: Some((p.icon(), 0)), mark: None, title: p.title().into(), under, end: End::Next(value), hit: Some(SetHit::Open(p)) };
        let machine = self.machine();
        match self.set_page {
            SetPage::Top if !self.set_query.trim().is_empty() => {
                let lines = self
                    .settings_found()
                    .into_iter()
                    .map(|(p, name)| Line { glyph: Some((p.icon(), 0)), mark: None, title: name.into(), under: p.title().into(), end: End::Next(String::new()), hit: Some(SetHit::Open(p)) })
                    .collect();
                vec![(String::new(), lines)]
            }
            SetPage::Top => {
                let rows = if self.prefs.two_rows { "two rows" } else { "one row" };
                let size = format!("{:+}", self.prefs.text_step).replace("+0", "0");
                vec![
                    (
                        "This phone".into(),
                        vec![
                            nav(SetPage::Typing, String::new(), format!("key row in {rows}, keyboard on a tap")),
                            nav(SetPage::Display, String::new(), format!("text size {size}")),
                            nav(SetPage::Connection, String::new(), format!("{machine} · {}", self.status_words())),
                        ],
                    ),
                    (format!("On {machine}"), vec![nav(SetPage::Workspaces, self.workspaces.len().to_string(), String::new()), nav(SetPage::Machines, self.prefs.machines.len().max(1).to_string(), String::new())]),
                    (String::new(), vec![nav(SetPage::About, String::new(), crate::version())]),
                ]
            }
            SetPage::Typing => vec![(
                "Key row".into(),
                vec![
                    Line { end: End::Switch(self.prefs.key_row), hit: Some(SetHit::KeyRow), ..Line::new("Key row") },
                    Line { under: "Alt, Enter, / | - ~, Home, End".into(), end: End::Switch(self.prefs.two_rows), hit: Some(SetHit::TwoRows), ..Line::new("Two rows") },
                    Line { under: "a tap on the terminal brings it up".into(), end: End::Switch(self.prefs.keyboard_on_tap), hit: Some(SetHit::KeyboardOnTap), ..Line::new("Keyboard on a tap") },
                ],
            )],
            SetPage::Display => {
                let size = format!("{:+}", self.prefs.text_step).replace("+0", "0");
                vec![("Terminal".into(), vec![Line { under: "this phone's, not the desktop's".into(), end: End::Stepper(size), ..Line::new("Text size") }])]
            }
            SetPage::Connection => vec![
                (
                    String::new(),
                    vec![
                        Line { end: End::Text(machine.clone()), ..Line::new("Machine") },
                        Line { end: End::Text(self.status_words()), ..Line::new("Status") },
                        Line { hit: Some(SetHit::Reconnect), end: End::Next(String::new()), ..Line::new("Connect again") },
                    ],
                ),
                ("From anywhere".into(), vec![self.google_line()]),
            ],
            SetPage::Workspaces => {
                let lines = self
                    .workspaces
                    .iter()
                    .enumerate()
                    .map(|(i, w)| {
                        let n = w.panes.iter().filter(|p| self.terms.contains_key(p)).count();
                        let under = if n == 1 { "1 terminal".to_string() } else { format!("{n} terminals") };
                        Line { glyph: None, mark: Some((w.mark, w.tint)), title: w.name.clone(), under, end: End::Next(String::new()), hit: Some(SetHit::Workspace(i)) }
                    })
                    .collect();
                vec![(format!("On {machine}"), lines)]
            }
            SetPage::Machines => {
                let lines = self
                    .prefs
                    .machines
                    .iter()
                    .map(|(name, _)| {
                        let under = if *name == machine { self.status_words() } else { "change it in the desktop's Settings › Machines".into() };
                        Line { glyph: Some((self.machine_mark(name), self.machine_color(name))), mark: None, title: name.clone(), under, end: End::None, hit: None }
                    })
                    .collect();
                vec![(String::new(), lines)]
            }
            SetPage::About => vec![(String::new(), vec![Line { end: End::Text(crate::version()), ..Line::new("jot") }, Line { end: End::Text(machine), ..Line::new("Connected to") }])],
        }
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
        let top = self.top_inset() - self.over_y as i32;
        let bar_h = d(BAR);
        let mut y;
        let (body_h, sub_h, label_h) = (self.ty.body.height, self.ty.sub.height, self.ty.label.height);
        if self.set_page == SetPage::Top {
            // The top page: a big title, then the search (uses pre-built `ty.title_lg`).
            let ty = top + d(14.0);
            let title_h = self.ty.title_lg.height;
            self.canvas.text(&mut self.ty.title_lg, "Settings", (x + d(20.0)) as f32, ty, c.text, page);
            y = ty + title_h + d(12.0);
            let field = Rect { x: x + d(16.0), y, w: w - d(32.0), h: d(44.0) };
            self.canvas.round_fill(field, d(22.0), mix(ground, c.text, 22), 255);
            let ib = Rect { x: field.x + d(12.0), y: field.y, w: d(22.0), h: field.h };
            self.canvas.icon_in(icons::SEARCH, ib, d(17.0), c.dim);
            let tx = ib.x + ib.w + d(8.0);
            let fy = field.y + (field.h - body_h) / 2;
            if self.set_query.is_empty() {
                self.canvas.text(&mut self.ty.body, "Search settings", (tx + d(4.0)) as f32, fy, c.dim, field);
                if self.set_searching {
                    self.canvas.fill(Rect { x: tx, y: fy, w: d(2.0), h: body_h }, c.text);
                }
            } else {
                let q = self.set_query.clone();
                let used = self.canvas.text_fit(&mut self.ty.body, &q, tx, fy, field.w - (tx - field.x) - d(12.0), c.text, field);
                self.canvas.fill(Rect { x: used + d(1.0), y: fy, w: d(2.0), h: body_h }, c.text);
            }
            self.hits.push((field, Hit::Set(SetHit::Search)));
            y += field.h + d(4.0);
            // Back, in the corner, to leave.
            let b = d(44.0);
            let close = Rect { x: x + w - d(8.0) - b, y: ty + (title_h - b) / 2, w: b, h: b };
            self.canvas.icon_in(icons::CLOSE, close, d(20.0), c.dim);
            self.hits.push((close, Hit::Set(SetHit::Back)));
        } else {
            // A topic: ‹ Settings, then its title (uses pre-built `ty.title_md`).
            let b = d(40.0);
            let back = Rect { x: x + d(8.0), y: top + (bar_h - b) / 2, w: b, h: b };
            self.canvas.icon_in(icons::CHEVRON_LEFT, back, d(20.0), c.text);
            let bty = top + (bar_h - body_h) / 2;
            self.canvas.text(&mut self.ty.body, "Settings", (back.x + back.w) as f32, bty, c.dim, page);
            self.hits.push((Rect { x, y: top, w: d(170.0), h: bar_h }, Hit::Set(SetHit::Back)));
            y = top + bar_h + d(2.0);
            let big_h = self.ty.title_md.height;
            self.canvas.text(&mut self.ty.title_md, self.set_page.title(), (x + d(20.0)) as f32, y, c.text, page);
            y += big_h + d(8.0);
        }
        let card = mix(ground, c.text, 16);
        let pad = d(16.0);
        let line_c = mix(card, c.text, 26);
        for (head, lines) in self.settings_cards() {
            if lines.is_empty() {
                continue;
            }
            if head.is_empty() {
                y += d(12.0);
            } else {
                self.canvas.text(&mut self.ty.label, &head.to_uppercase(), (x + pad + d(8.0)) as f32, y + d(16.0), c.dim, page);
                y += d(16.0) + label_h + d(8.0);
            }
            let row_h = |l: &Line| if l.under.is_empty() { d(54.0) } else { d(64.0) };
            let total: i32 = lines.iter().map(row_h).sum();
            let r = Rect { x: x + pad, y, w: w - 2 * pad, h: total };
            self.canvas.round_fill(r, d(16.0), card, 255);
            let mut ry = r.y;
            for (i, l) in lines.iter().enumerate() {
                let lh = row_h(l);
                let rr = Rect { x: r.x, y: ry, w: r.w, h: lh };
                if i > 0 {
                    self.canvas.fill(Rect { x: rr.x + d(16.0), y: rr.y, w: rr.w - d(32.0), h: 1 }, line_c);
                }
                let mut tx = rr.x + d(16.0);
                if let Some((icon, color)) = l.glyph {
                    let ib = Rect { x: tx, y: rr.y, w: d(22.0), h: lh };
                    self.canvas.icon_in(icon, ib, d(19.0), if color == 0 { c.dim } else { color });
                    tx += d(22.0) + d(14.0);
                }
                if let Some((m, tint)) = l.mark {
                    let ms = d(20.0);
                    self.glass(m, tint, Rect { x: tx, y: rr.y + (lh - ms) / 2, w: ms, h: ms }, ms);
                    tx += ms + d(14.0);
                }
                let end_w = match &l.end {
                    End::Switch(_) => d(68.0),
                    End::Stepper(_) => d(150.0),
                    End::Text(t) | End::Next(t) => self.ty.sub.width(t) + d(40.0),
                    End::None => d(16.0),
                };
                let room = rr.x + rr.w - tx - end_w;
                let ty = rr.y + (lh - body_h - if l.under.is_empty() { 0 } else { sub_h }) / 2;
                self.canvas.text_fit(&mut self.ty.body, &l.title, tx, ty, room, c.text, rr);
                if !l.under.is_empty() {
                    self.canvas.text_fit(&mut self.ty.sub, &l.under, tx, ty + body_h, room, c.dim, rr);
                }
                match &l.end {
                    End::Switch(on) => {
                        let (sw, sh) = (d(52.0), d(32.0));
                        let s = Rect { x: rr.x + rr.w - d(16.0) - sw, y: rr.y + (lh - sh) / 2, w: sw, h: sh };
                        self.canvas.round_fill(s, sh / 2, if *on { c.text } else { mix(card, c.text, 40) }, 255);
                        let k = sh - d(8.0);
                        let kx = if *on { s.x + s.w - d(4.0) - k } else { s.x + d(4.0) };
                        self.canvas.round_fill(Rect { x: kx, y: s.y + d(4.0), w: k, h: k }, k / 2, if *on { ground } else { c.text }, 255);
                    }
                    End::Stepper(value) => {
                        let bw = d(40.0);
                        let plus = Rect { x: rr.x + rr.w - d(12.0) - bw, y: rr.y + (lh - bw) / 2, w: bw, h: bw };
                        let minus = Rect { x: plus.x - bw - d(44.0), ..plus };
                        self.canvas.round_fill(minus, bw / 2, mix(card, c.text, 30), 255);
                        self.canvas.round_fill(plus, bw / 2, mix(card, c.text, 30), 255);
                        self.canvas.icon_in(icons::MINUS, minus, d(17.0), c.text);
                        self.canvas.icon_in(icons::PLUS, plus, d(17.0), c.text);
                        let vw = self.ty.body.width(value);
                        let vy = rr.y + (lh - body_h) / 2;
                        self.canvas.text(&mut self.ty.body, value, (minus.x + minus.w + (plus.x - minus.x - minus.w - vw) / 2) as f32, vy, c.text, rr);
                        self.hits.push((minus, Hit::Set(SetHit::Smaller)));
                        self.hits.push((plus, Hit::Set(SetHit::Larger)));
                    }
                    End::Text(t) | End::Next(t) => {
                        let next = matches!(l.end, End::Next(_));
                        let cx = rr.x + rr.w - d(16.0) - if next { d(20.0) } else { 0 };
                        let tw = self.ty.sub.width(t);
                        self.canvas.text(&mut self.ty.sub, t, (cx - tw) as f32, rr.y + (lh - sub_h) / 2, c.dim, rr);
                        if next {
                            let cb = Rect { x: rr.x + rr.w - d(32.0), y: rr.y, w: d(16.0), h: lh };
                            self.canvas.icon_in(icons::CHEVRON_RIGHT, cb, d(14.0), c.dim);
                        }
                    }
                    End::None => {}
                }
                if let Some(hit) = l.hit {
                    // Hits on top go first: the row under the stepper's.
                    let at = self.hits.len().saturating_sub(if matches!(l.end, End::Stepper(_)) { 2 } else { 0 });
                    self.hits.insert(at, (rr, Hit::Set(hit)));
                }
                ry += lh;
            }
            y += total + d(4.0);
        }
        // The whole page scrolls (its title too, as Android's Settings); the
        // status bar's room kept clear over it.
        let inset = self.top_inset();
        self.over_fit(y + self.over_y as i32 - inset + d(24.0), h - inset - self.bottom_inset());
        self.canvas.fill(Rect { x, y: 0, w, h: inset }, ground);
    }
}
