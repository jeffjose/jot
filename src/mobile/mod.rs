//! jot's mobile client: a thin client of its own, mobile first, not the
//! desktop window made small. The session runs on the machine at home
//! (woodwind); this shows one of its terminals at a time, full screen,
//! under an app bar, with a drawer of all of them behind the menu button
//! (or a swipe from the left edge), a bottom sheet of what to do, and a row
//! of the keys a phone's keyboard lacks. It shares with the desktop only
//! what is not its look: the session's protocol (mux), the terminals
//! (libghostty), drawing text and pictures (canvas, font) and the GPU.
//!
//! On Android it is the app (main.rs, android_main); on the desktop,
//! `jot mobile [HOST]` opens it in a phone-sized window, to try it.

mod draw;
mod input;
pub(crate) mod platform;
mod settings;
mod finder;
mod home;
mod term_page;
mod answers;
mod fullscreen;
mod menu;
mod fling;
mod trans;

use std::collections::HashMap;
use std::num::NonZeroU32;
use std::rc::Rc;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy};
use winit::window::{Window, WindowId};

use crate::canvas::Canvas;
use crate::font::{Fonts, UiFont};
use crate::layout::Rect;
use crate::mux::{Client, Heard, Held};
use crate::persist::{Config, Spec, WorkspaceSpec};
use crate::theme::Theme;
use crate::vt::Terminal;

/// One of the session's terminals, as this client holds it.
pub(super) struct Term {
    pub vt: Terminal,
    pub cols: u16,
    pub rows: u16,
    pub cwd: String,
    /// What is in the foreground: the shell, or a program.
    pub fg: String,
    pub busy: bool,
    /// Rows scrolled up from the bottom, moving (a flick goes on).
    pub fling: f32,
    /// The commands run in it, as its shell marked them: the right panel's
    /// list, to go back to.
    pub commands: Vec<Cmd>,
    /// What an agent in it waits for you about (its program status).
    pub waits: Option<String>,
}

/// A command run in a terminal: its line, where it started (the row, from
/// the scrollback's top) and how it ended, when it has.
pub(super) struct Cmd {
    pub line: String,
    pub row: u64,
    pub ended: Option<Option<i32>>,
}

/// The terminal as drawn to the phone's width: its screen's lines (rows
/// it wrapped, joined), and, for each row on the phone, which line and
/// from which character of it; the first of them shown.
#[derive(Default)]
pub(super) struct Wrapped {
    pub lines: Vec<Vec<char>>,
    pub rows: Vec<(usize, usize)>,
    pub first: usize,
}

/// Cached wrapped terminal cell layout for static frames (zero `rows_smart`,
/// `fit_stretch`, or `Vec<Vec<char>>` rebuild when terminal content didn't change).
#[derive(Default)]
pub(super) struct TermLayoutCache {
    pub valid: bool,
    pub id: u64,
    pub pcols: usize,
    pub prows: usize,
    pub at_bottom: bool,
    pub cursor: (bool, u16, u16),
    pub scrollbar: (u64, u64, u64),
    pub lines: Vec<Vec<crate::vt::Cell>>,
    pub rows: Vec<(usize, usize)>,
    pub at: Option<(usize, usize)>,
    pub scroll_cache: crate::vt::ScrollCache,
    pub row_scratch: Vec<crate::vt::Cell>,
}

/// What a bottom sheet shows: the ⋮ menu's actions, or a word, a path, a
/// link or a line from the terminal, tapped.
#[derive(Clone, PartialEq, Debug)]
pub(super) enum SheetOf {
    Actions,
    Pick(Pick),
    /// The machines, to go to another.
    Machines,
    /// Every workspace, two to a row: the landing page's "+N ⌄".
    Workspaces,
    /// What a long press opens (menu.rs).
    Menu(Rc<menu::Menu>),
}

#[derive(Clone, PartialEq, Debug)]
pub(super) struct Pick {
    pub text: String,
    pub kind: PickKind,
    /// Where the finger was: the bubble shows by it.
    pub at: (i32, i32),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum PickKind {
    Link,
    Path,
    Word,
    Line,
}

/// What the mobile client keeps between runs, on the phone.
#[derive(serde::Serialize, serde::Deserialize, Clone)]
#[serde(default)]
pub(super) struct Prefs {
    pub text_step: i32,
    pub key_row: bool,
    /// The key row in two rows (Alt, Enter, the hidden characters).
    pub two_rows: bool,
    pub keyboard_on_tap: bool,
    /// The terminal last shown, shown again on opening.
    pub last: Option<u64>,
    /// The terminals shown, the latest first: the switcher's Recent.
    pub recent: Vec<u64>,
    /// The machines it can reach, and the port each is given at on the
    /// phone (pnpm apk:bridge), as `pnpm apk:run` says them; the one shown.
    pub machines: Vec<(String, u16)>,
    pub host: Option<String>,
    /// What it saw of each machine last: when (ms) and how many terminals.
    pub seen: Vec<(String, u64, u32)>,
    /// Each machine's color and icon by name, as the desktop's config has them.
    pub looks: Vec<(String, String, String)>,
}

impl Default for Prefs {
    fn default() -> Prefs {
        Prefs { text_step: 0, key_row: true, two_rows: true, keyboard_on_tap: true, last: None, recent: Vec::new(), machines: Vec::new(), host: None, seen: Vec::new(), looks: Vec::new() }
    }
}

impl Prefs {
    fn path() -> std::path::PathBuf {
        crate::persist::state_dir().join("mobile.toml")
    }

    fn load() -> Prefs {
        std::fs::read_to_string(Self::path()).ok().and_then(|t| toml::from_str(&t).ok()).unwrap_or_default()
    }

    pub fn save(&self) {
        let _ = std::fs::create_dir_all(crate::persist::state_dir());
        if let Ok(t) = toml::to_string(self) {
            let _ = std::fs::write(Self::path(), t);
        }
    }
}

/// A workspace of the session's, as the drawer lists it.
pub(super) struct Ws {
    pub name: String,
    pub tint: u32,
    /// Its glyph (one of icons::WORKSPACE), as the desktop's tabs draw it.
    pub mark: char,
    pub panes: Vec<u64>,
}

/// Where the session is.
#[derive(Clone, PartialEq)]
pub(super) enum Link {
    Reaching,
    Up,
    Down(String),
}

/// A panel that slides: the drawer, the bottom sheet. `shown` 0 to 1,
/// eased toward `want` (ease::SNAP over ease::QUICK), or held by a finger.
#[derive(Clone, Copy)]
pub(super) struct Slide {
    pub want: bool,
    pub from: f32,
    pub at: Instant,
    pub held: Option<f32>,
}

impl Slide {
    fn new() -> Slide {
        Slide { want: false, from: 0.0, at: Instant::now() - Duration::from_secs(1), held: None }
    }

    /// How far out it is now, 0 to 1.
    pub fn shown(&self) -> f32 {
        if let Some(h) = self.held {
            return h.clamp(0.0, 1.0);
        }
        let t = crate::app::ease::SNAP.at(crate::app::ease::through(self.at.elapsed()));
        let to = if self.want { 1.0 } else { 0.0 };
        self.from + (to - self.from) * t
    }

    pub fn moving(&self) -> bool {
        self.held.is_none() && self.at.elapsed() < crate::app::ease::QUICK + Duration::from_millis(20)
    }

    pub fn go(&mut self, want: bool) {
        self.from = self.shown();
        self.held = None;
        self.want = want;
        self.at = Instant::now();
    }

    pub fn open(&self) -> bool {
        self.want || self.held.is_some() || self.shown() > 0.001
    }
}

/// Things on the screen a tap does something to.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Hit {
    /// Back to the list (home).
    Back,
    /// The machine at the top of the list: the others, to pick.
    Machines,
    More,
    Info,
    /// Over a panel, or the dark behind one: closes what is open, unless
    /// on the panel itself.
    Scrim,
    /// On a panel, where nothing is: nothing.
    Panel,
    Row(u64),
    Key(input::Key),
    Act(input::Act),

    /// This terminal's page: a tab, a command (lit, or in the outline gone
    /// to), a lit command's action, Find's field and a line it found,
    /// Run next….
    Tab(term_page::Tab),
    TCmd(usize),
    TCmdAct(term_page::CmdAct),
    TFind,
    TLine(usize),
    RunNext,
    /// A choice of Claude's, its number sent.
    Answer(u8),
    Set(settings::SetHit),
    /// The app bar's title: the switcher.
    Title,
    /// The switcher's field, and a terminal it lists.
    Search,
    /// A row of Ctrl K (finder::Pick, kept as drawn).
    Pick(usize),
    /// A workspace chip on the landing page (None: All), and "+N ⌄".
    Chip(Option<usize>),
    MoreWs,
    /// The landing page's filter field, and its ×.
    HomeFilter,
    HomeClear,
    /// A row of the long press menu, and the header's folder.
    Menu(usize),
    Folder,
    /// A machine of the machines sheet: gone to.
    Machine(usize),
}

/// The interface's type at its sizes (density-independent, times the
/// screen's scale).
pub(super) struct Type {
    pub title: UiFont,
    pub title_lg: UiFont,
    pub title_md: UiFont,
    pub body: UiFont,
    pub sub: UiFont,
    pub label: UiFont,
    /// The terminal's font, for commands and output in lists.
    pub mono: UiFont,
    /// The same, small: the header's folder.
    pub mono_s: UiFont,
}

pub struct Mobile {
    host: Option<String>,
    config: Config,
    theme: &'static Theme,
    tx: Sender<Heard>,
    rx: Receiver<Heard>,
    proxy: Option<EventLoopProxy<()>>,
    client: Option<Arc<Client>>,
    link: Link,
    window: Option<Rc<Window>>,
    gpu: Option<crate::gpu::Gpu>,
    surface: Option<softbuffer::Surface<Rc<Window>, Rc<Window>>>,
    canvas: Canvas,
    scale: f32,
    /// The terminals' text, and the interface's.
    tfont: Fonts,
    ty: Type,
    /// The text size, steps over the usual (the sheet's Larger, Smaller).
    prefs: Prefs,
    /// The right panel (this terminal), the settings page, and what the
    /// sheet shows.
    right: Slide,
    page: Slide,
    sheet_of: SheetOf,
    /// A word copied, said for a moment.
    told: Option<(String, Instant)>,
    /// The switcher, and what is typed in it.
    finder: Slide,
    query: String,
    /// Ctrl K's scope, its rows as last drawn (a tap is an index into
    /// them), Close asked once, and its output search kept per query.
    scope: finder::Scope,
    picks: Vec<finder::Pick>,
    asked_close: bool,
    /// The long press menu's Close, tapped once.
    menu_armed: Option<usize>,
    /// A connection being made on its thread (connect), its answer to come.
    attaching: Option<Receiver<Result<crate::mux::Attached, String>>>,
    /// The landing page narrowed to one workspace (its chip).
    ws_filter: Option<usize>,
    /// The landing page's filter: typed, and the keyboard its.
    home_q: String,
    home_q_on: bool,
    /// This terminal's page: its tab, the command lit, Find's field (typed,
    /// its keyboard, its lines kept per query).
    tab: term_page::Tab,
    lit_cmd: Option<usize>,
    tfind: String,
    tfind_on: bool,
    tfind_cache: (String, Vec<String>),
    /// The choices of a menu at the foot of the terminal shown (answers.rs).
    answers: Vec<(u8, String)>,
    /// A full-screen program's view (fullscreen.rs): its zoom past fit, where
    /// it is panned to, two fingers on it, its font at that size, the last
    /// tap (a double tap fits it again).
    zoom: f32,
    pan: (f32, f32),
    pinch: Option<fullscreen::Pinch>,
    zfont: Option<(i32, Fonts)>,
    last_tap: Option<Instant>,
    /// Settings' page shown, and its search: typed, and the keyboard its.
    set_page: settings::SetPage,
    set_query: String,
    set_searching: bool,
    out_cache: (String, Vec<(u64, String)>),
    /// The terminal shown, as last drawn to the phone's width: its lines,
    /// and where each row on screen comes from in them (a tap is traced
    /// back by it).
    pub(super) wrapped: Wrapped,
    pub(super) term_cache: TermLayoutCache,
    /// Recycled page-transition snapshot buffer (avoids 10 MB alloc/free).
    pub(super) trans_buf: Vec<u32>,
    /// Last size passed to `surface.resize` (avoids redundant calls).
    surf_size: (u32, u32),
    terms: HashMap<u64, Term>,
    workspaces: Vec<Ws>,
    current: Option<u64>,
    /// Asked of the session already: not asked again.
    asked: Vec<u64>,
    /// On the list (home), not in a terminal.
    pub(super) home: bool,
    sheet: Slide,
    /// The list, scrolled.
    list_y: f32,
    /// Flicks going on: the list's speed (pixels a second), when they last
    /// moved, the terminal's part of a row not yet scrolled, how far the
    /// list can go.
    list_v: f32,
    flick: Option<fling::Flick>,
    samples: Vec<(Instant, f32)>,
    fling_carry: f32,
    list_most: f32,
    /// A swipe to the next terminal: how far the finger has the terminal
    /// sideways, and its slide in (begun, from where) once let go.
    swipe_dx: f32,
    /// The open overlay's list (Ctrl K, This terminal, Settings): scrolled,
    /// a flick on it, how far it may go.
    over_y: f32,
    over_v: f32,
    over_most: f32,
    /// The list giving way to a terminal, or back (trans.rs).
    trans: Option<trans::Trans>,
    /// What the finger is on, lit as pressed; when it let go (it fades).
    pressed: Option<(Rect, Option<Instant>)>,
    slide: Option<(Instant, f32)>,
    keyboard: bool,
    ctrl: bool,
    /// The key row's Alt, held for the next key.
    alt: bool,
    finger: Option<input::Finger>,
    hits: Vec<(Rect, Hit)>,
    dirty: bool,
    mods: winit::keyboard::ModifiersState,
    /// The desktop's pointer, where it is (a finger when pressed).
    pointer: (f32, f32),
    /// The text of the key last typed, and when: an input method saying it
    /// again is not typed twice.
    keyed: Option<(String, Instant)>,
    /// The frame last sent to the screen, to send only what changed.
    shown: Vec<u32>,
    /// The status bar's and the navigation bar's (or the keyboard's) heights,
    /// and when they were last asked.
    insets: (i32, i32),
    insets_at: Instant,
    /// What reaching machines by key says now (dial::says), and the
    /// machines known to be reachable so, to try one when it is found.
    reach_says: String,
    reach_known: Vec<String>,
}

/// The app bar's height, every screen's (dp): close under the status bar.
pub(super) const BAR: f32 = 48.0;

/// dp: density-independent pixels, the phone's own measure.
pub(super) fn dp(scale: f32, v: f32) -> i32 {
    (v * scale).round() as i32
}

impl Mobile {
    fn new(proxy: Option<EventLoopProxy<()>>, host: Option<String>) -> Mobile {
        let config = crate::persist::load_config();
        let theme = Theme::by_name(&config.theme);
        let (tx, rx) = channel();
        let scale = 1.0;
        let mut prefs = Prefs::load();
        // The machines, as `pnpm apk:run` starts it with them (name=port,
        // the first this one); on the desktop, this one and its config's.
        // Each name=port:color:icon, the color and icon the desktop's
        // config.toml gives it (none: picked as the desktop picks them).
        if let Some(list) = platform::intent_extra("jot.machines") {
            prefs.machines.clear();
            prefs.looks.clear();
            for m in list.split(',') {
                let Some((name, rest)) = m.split_once('=') else { continue };
                let mut parts = rest.split(':');
                let Some(port) = parts.next().and_then(|p| p.trim().parse().ok()) else { continue };
                let (color, icon) = (parts.next().unwrap_or("").trim().to_string(), parts.next().unwrap_or("").trim().to_string());
                prefs.machines.push((name.trim().to_string(), port));
                prefs.looks.push((name.trim().to_string(), color, icon));
            }
            prefs.save();
        } else if !cfg!(target_os = "android") {
            prefs.machines = std::iter::once(crate::mux::hostname().to_string()).chain(config.machine.iter().map(|m| m.host.clone())).map(|h| (h, 0)).collect();
            prefs.looks = config.machine.iter().map(|m| (m.host.clone(), m.color.clone().unwrap_or_default(), m.icon.clone().unwrap_or_default())).collect();
        }
        // The machine shown last, if it is still one of them.
        let host = prefs.host.clone().filter(|h| prefs.machines.iter().any(|m| &m.0 == h)).or(host);
        Mobile {
            tfont: Self::terminal_font(&config, scale, 0),
            ty: Self::interface(&config, scale),
            host,
            theme,
            config,
            tx,
            rx,
            proxy,
            client: None,
            link: Link::Reaching,
            window: None,
            gpu: None,
            surface: None,
            canvas: Canvas::new(),
            scale,
            prefs,
            right: Slide::new(),
            page: Slide::new(),
            sheet_of: SheetOf::Actions,
            told: None,
            finder: Slide::new(),
            query: String::new(),
            scope: finder::Scope::All,
            picks: Vec::new(),
            asked_close: false,
            menu_armed: None,
            attaching: None,
            ws_filter: None,
            home_q: String::new(),
            home_q_on: false,
            tab: term_page::Tab::Overview,
            lit_cmd: None,
            tfind: String::new(),
            tfind_on: false,
            tfind_cache: (String::new(), Vec::new()),
            answers: Vec::new(),
            zoom: 1.0,
            pan: (0.0, 0.0),
            pinch: None,
            zfont: None,
            last_tap: None,
            set_page: settings::SetPage::Top,
            set_query: String::new(),
            set_searching: false,
            out_cache: (String::from("\u{0}"), Vec::new()),
            wrapped: Wrapped::default(),
            term_cache: TermLayoutCache::default(),
            trans_buf: Vec::new(),
            surf_size: (0, 0),
            terms: HashMap::new(),
            workspaces: Vec::new(),
            current: None,
            asked: Vec::new(),
            home: true,
            sheet: Slide::new(),
            list_y: 0.0,
            list_v: 0.0,
            flick: None,
            samples: Vec::new(),
            fling_carry: 0.0,
            list_most: 0.0,
            swipe_dx: 0.0,
            over_y: 0.0,
            over_v: 0.0,
            over_most: 0.0,
            trans: None,
            pressed: None,
            slide: None,
            keyboard: false,
            ctrl: false,
            alt: false,
            finger: None,
            hits: Vec::new(),
            dirty: true,
            mods: Default::default(),
            pointer: (0.0, 0.0),
            keyed: None,
            shown: Vec::new(),
            insets: (0, 0),
            insets_at: Instant::now(),
            reach_says: String::new(),
            reach_known: Vec::new(),
        }
    }

    fn terminal_font(config: &Config, scale: f32, step: i32) -> Fonts {
        // 12.5 dp: about 46 columns on a phone held upright.
        Self::font_at(config, scale, (12.5 + step as f32).clamp(8.0, 24.0))
    }

    fn font_at(config: &Config, scale: f32, size: f32) -> Fonts {
        Fonts::new(&crate::font::Choice { family: config.font_family.clone(), size, ui_family: config.ui_font_family.clone(), ui_size: 14.0, line_height: config.line_height, ligatures: config.ligatures, bold: config.bold_text, lcd: None }, scale)
    }

    fn interface(config: &Config, scale: f32) -> Type {
        let f = |px: f32| crate::font::ui_font(&config.ui_font_family, px * scale);
        Type {
            title: f(18.0),
            title_lg: f(28.0),
            title_md: f(24.0),
            body: f(16.0),
            sub: f(13.5),
            label: f(12.5),
            mono: crate::font::mono_font(&config.font_family, 15.0 * scale),
            mono_s: crate::font::mono_font(&config.font_family, 12.5 * scale),
        }
    }

    /// What wakes the app from another thread (a machine found, signed in).
    fn waker(&self) -> impl Fn() + Send + Sync + 'static {
        let p = Mutex::new(self.proxy.clone());
        move || {
            if let Some(p) = p.lock().ok().and_then(|p| p.clone()) {
                let _ = p.send_event(());
            }
        }
    }

    /// Reaching machines by their keys (reach/): looked for on this
    /// network, and in the Google account's record if signed in.
    fn start_reach(&mut self) {
        static STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if STARTED.swap(true, std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        platform::hear_multicast();
        crate::reach::dial::watch_home(self.waker());
        crate::reach::dial::look_up(self.waker());
        self.reach_heard();
    }

    /// Machines found (by mDNS, the account's record, reached before) put
    /// in the list; the first one reached when none is yet.
    pub(super) fn reach_heard(&mut self) {
        let found = crate::reach::dial::machines();
        let mut added = false;
        for (name, _, _) in &found {
            if !self.prefs.machines.iter().any(|m| &m.0 == name) {
                self.prefs.machines.push((name.clone(), 0));
                added = true;
            }
        }
        if added {
            self.prefs.save();
        }
        // Machines reachable by key that were not before (one listed already,
        // from adb, may only now have a way to it).
        let fresh: Vec<String> = found.iter().map(|f| f.0.clone()).filter(|n| !self.reach_known.contains(n)).collect();
        self.reach_known.extend(fresh.iter().cloned());
        let added = !fresh.is_empty();
        let says = crate::reach::dial::says();
        // Just signed in: a machine that turned the phone away (not on its
        // network, not signed in) is tried again with the token.
        let signed_in = self.reach_says != says && says.starts_with("Signed in as");
        if self.reach_says != says {
            self.reach_says = says;
            self.dirty = true;
        }
        // Nothing reached yet, or the one tried was not reachable: one
        // just found is tried.
        let stuck = self.client.is_none() && self.attaching.is_none() && !matches!(self.link, Link::Up);
        if signed_in && !matches!(self.link, Link::Up) {
            match &self.client {
                Some(c) => c.try_now(),
                None if stuck && self.host.is_some() => self.connect(),
                None => {}
            }
        }
        if added && stuck {
            if self.host.is_none() || !found.iter().any(|f| Some(&f.0) == self.host.as_ref()) {
                self.host = found.first().map(|f| f.0.clone());
            }
            self.connect();
        }
        if added {
            self.dirty = true;
        }
    }

    /// Signing in with Google (or out), from Settings or the machines sheet.
    pub(super) fn google(&mut self) {
        if crate::reach::State::load().google.is_some() {
            crate::reach::dial::sign_out();
        } else {
            // The page at the end has a way back to the app.
            let back = "intent://signed-in#Intent;scheme=dev.jot.android;package=dev.jot.android;end".to_string();
            crate::reach::dial::sign_in(platform::open, Some(back), self.waker());
        }
        self.dirty = true;
    }

    /// The session reached, on a thread of its own: this machine's, or
    /// another's by `jot bridge` (on Android, through the port the machine
    /// gives it).
    fn connect(&mut self) {
        if self.attaching.is_some() {
            return;
        }
        // A phone has no session of its own: until a machine is found (on
        // this network, or by signing in with Google), there is none to reach.
        if cfg!(target_os = "android") && self.host.is_none() {
            self.link = Link::Down(if crate::reach::State::load().google.is_some() { "Looking for your machines…".into() } else { "Looking for machines on this network… or sign in with Google".into() });
            self.dirty = true;
            return;
        }
        let tx = Mutex::new(self.tx.clone());
        let proxy = self.proxy.clone();
        let hear = move |h: Heard| {
            if let Ok(tx) = tx.lock() {
                let _ = tx.send(h);
            }
            if let Some(p) = &proxy {
                let _ = p.send_event(());
            }
        };
        // On a phone: the port its machine is given at (pnpm apk:bridge),
        // for Android's nc to reach its `jot bridge` (mux::reach).
        if let Some(port) = self.host.as_ref().and_then(|h| self.prefs.machines.iter().find(|m| &m.0 == h)).map(|m| m.1).filter(|p| *p > 0) {
            // SAFETY: the main thread, before the connection's threads.
            unsafe { std::env::set_var("JOT_BRIDGE_PORT", port.to_string()) };
        }
        // Reached on a thread of its own: waiting for a machine on the main
        // thread froze the app (and could have Android call it not
        // responding). Its answer comes back through `attaching`.
        let (done, rx) = std::sync::mpsc::channel();
        let wake = self.proxy.clone();
        let host = self.host.clone();
        std::thread::spawn(move || {
            let attached = match &host {
                Some(h) => Client::open_remote(h, hear),
                None => Client::open(hear),
            };
            let _ = done.send(attached.map_err(|e| e.to_string()));
            if let Some(w) = &wake {
                let _ = w.send_event(());
            }
        });
        self.attaching = Some(rx);
        self.link = Link::Reaching;
        self.dirty = true;
    }

    /// The connection begun by connect(), if it has an answer.
    fn attach_heard(&mut self) {
        let Some(rx) = &self.attaching else { return };
        let Ok(attached) = rx.try_recv() else { return };
        self.attaching = None;
        match attached {
            Ok(a) => {
                self.client = Some(a.client.clone());
                self.link = Link::Up;
                if let Ok(s) = toml::from_str::<crate::persist::Session>(&a.layout) {
                    self.take_workspaces(s.workspaces);
                }
                // It opens on its list (home), the terminals shown last first.
                self.hold(a.panes);
                a.client.list();
                self.want_terminals();
            }
            Err(e) => self.link = Link::Down(e.to_string()),
        }
        self.dirty = true;
    }

    /// The session's workspaces, as the drawer lists them: their names,
    /// colors and terminals, in order (the roamer's not).
    fn take_workspaces(&mut self, specs: Vec<WorkspaceSpec>) {
        fn panes(s: &Spec, out: &mut Vec<u64>) {
            match s {
                Spec::Pane { id: Some(id), .. } => {
                    // A terminal shown twice is one row.
                    let base = crate::mux::base_id(*id);
                    if !out.contains(&base) {
                        out.push(base);
                    }
                }
                Spec::Across { v, .. } => v.iter().for_each(|s| panes(s, out)),
                Spec::Down { h, .. } => h.iter().for_each(|s| panes(s, out)),
                _ => {}
            }
        }
        let specs: Vec<_> = specs.into_iter().filter(|s| s.roamer.is_none()).collect();
        // Each workspace's mark as the desktop draws it: its own, else the
        // one its name is given.
        let names: Vec<&str> = specs.iter().map(|s| s.name.as_str()).collect();
        let by_name = crate::app::workspace_marks(&names);
        let marks = crate::canvas::icons::WORKSPACE;
        self.workspaces = specs
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let mut ids = Vec::new();
                if let Some(l) = &s.layout {
                    panes(l, &mut ids);
                }
                let tint = s.tint.as_deref().filter(|t| *t != "default").map(crate::theme::accent).unwrap_or(0x8A8F98);
                let mark = s.mark.map(|m| marks[m as usize % marks.len()]).unwrap_or(by_name[i]);
                Ws { name: if s.name.is_empty() { "Workspace".into() } else { s.name.clone() }, tint, mark, panes: ids }
            })
            .collect();
    }

    /// Terminals the session gives this client: made, and what they printed
    /// replayed.
    fn hold(&mut self, held: Vec<Held>) {
        for h in held {
            let client = self.client.clone();
            let pane = h.pane;
            let reply: crate::vt::Reply = Box::new(move |b: &[u8]| {
                if let Some(c) = &client {
                    if !c.mute.load(std::sync::atomic::Ordering::Relaxed) {
                        c.input(pane, b);
                    }
                }
            });
            let mut vt = Terminal::new(80, 24, 10_000, self.theme, reply);
            let (mut cols, mut rows) = (80, 24);
            if let Some(c) = &self.client {
                c.mute.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            for e in crate::mux::log_entries(&h.log) {
                match e {
                    crate::mux::Entry::Size(c, r) => {
                        (cols, rows) = (c, r);
                        vt.resize(c, r, self.tfont.cell_w as u32, self.tfont.cell_h as u32);
                    }
                    crate::mux::Entry::Bytes(b) => vt.write(b),
                    crate::mux::Entry::Time(_) => {}
                }
            }
            if let Some(c) = &self.client {
                c.mute.store(false, std::sync::atomic::Ordering::Relaxed);
            }
            let first = h.cmd.split_whitespace().next().unwrap_or("").rsplit('/').next().unwrap_or("").to_string();
            self.terms.insert(pane, Term { vt, cols, rows, cwd: String::new(), fg: first, busy: false, fling: 0.0, commands: Vec::new(), waits: None });
            self.track(pane);
        }
        self.fit();
        self.dirty = true;
    }

    /// What its shell marked since: the commands run and how they ended,
    /// and what an agent waits for.
    fn track(&mut self, id: u64) {
        let Some(t) = self.terms.get_mut(&id) else { return };
        for (e, at) in t.vt.take_events_at() {
            match e {
                crate::vt::ShellEvent::Output(line) if !line.trim().is_empty() => {
                    let row = at.map_or_else(|| t.vt.cursor_now().1, |p| p.1);
                    // One before it that never said it ended: ended, how not said.
                    if let Some(c) = t.commands.last_mut().filter(|c| c.ended.is_none()) {
                        c.ended = Some(None);
                    }
                    t.commands.push(Cmd { line: line.trim().to_string(), row, ended: None });
                    if t.commands.len() > 200 {
                        t.commands.remove(0);
                    }
                }
                crate::vt::ShellEvent::End(code) => {
                    if let Some(c) = t.commands.last_mut().filter(|c| c.ended.is_none()) {
                        c.ended = Some(code);
                    }
                }
                crate::vt::ShellEvent::Status(3, what, _) => t.waits = Some(if what.is_empty() { "Waiting for you".into() } else { what }),
                crate::vt::ShellEvent::Status(..) => t.waits = None,
                _ => {}
            }
        }
    }

    /// Every workspace's terminals asked of the session, those it has not
    /// given yet.
    fn want_terminals(&mut self) {
        let want: Vec<u64> = self.workspaces.iter().flat_map(|w| w.panes.iter().copied()).filter(|p| !self.terms.contains_key(p) && !self.asked.contains(p)).collect();
        if want.is_empty() {
            return;
        }
        self.asked.extend(&want);
        if let Some(c) = &self.client {
            c.take(want);
        }
    }

    /// What the session said, since last asked.
    fn heard(&mut self) {
        while let Ok(h) = self.rx.try_recv() {
            match h {
                Heard::Output(p, bytes) => {
                    if let Some(t) = self.terms.get_mut(&p) {
                        t.vt.write(&bytes);
                        let marked = t.vt.has_events();
                        if Some(p) == self.current {
                            self.dirty = true;
                        }
                        if marked {
                            self.track(p);
                            self.dirty = true;
                        }
                    }
                }
                Heard::Exit(p) => {
                    self.terms.remove(&p);
                    for w in &mut self.workspaces {
                        w.panes.retain(|x| *x != p);
                    }
                    if self.current == Some(p) {
                        self.current = self.workspaces.iter().flat_map(|w| w.panes.iter()).find(|x| self.terms.contains_key(x)).copied();
                        self.fit();
                    }
                    self.dirty = true;
                }
                Heard::Proc(p, pr) => {
                    if let Some(t) = self.terms.get_mut(&p) {
                        if t.cwd != pr.cwd || t.fg != pr.fg || t.busy != pr.busy {
                            (t.cwd, t.fg, t.busy) = (pr.cwd, pr.fg, pr.busy);
                            self.dirty = true;
                        }
                    }
                }
                Heard::Size(p, cols, rows) => {
                    if let Some(t) = self.terms.get_mut(&p) {
                        if (t.cols, t.rows) != (cols, rows) {
                            (t.cols, t.rows) = (cols, rows);
                            t.vt.resize(cols, rows, self.tfont.cell_w as u32, self.tfont.cell_h as u32);
                            self.dirty = true;
                        }
                    }
                }
                Heard::Workspaces(specs, held) => {
                    let specs: Vec<WorkspaceSpec> = specs.iter().filter_map(|t| toml::from_str(t).ok()).collect();
                    self.take_workspaces(specs);
                    self.hold(held);
                    self.want_terminals();
                }
                Heard::Taken(held) | Heard::Back(held) => {
                    self.link = Link::Up;
                    self.hold(held);
                }
                Heard::Failed(why) => {
                    self.link = Link::Down(why);
                    self.dirty = true;
                }
                Heard::Gone => {
                    self.link = Link::Down("The session ended".into());
                    if let Some(c) = &self.client {
                        if c.host.is_some() {
                            c.reconnect();
                            self.link = Link::Reaching;
                        }
                    }
                    self.dirty = true;
                }
                _ => {}
            }
        }
    }

    /// The terminal's room on the screen: under the app bar, over the key
    /// row, the side margins off.
    pub(super) fn term_area(&self) -> Rect {
        let (w, h) = (self.canvas.width, self.canvas.height);
        let top = self.top_inset() + dp(self.scale, BAR) + self.strip_h();
        let bottom = if self.prefs.key_row { self.keys_h() } else { dp(self.scale, 8.0) } + self.bottom_inset() + self.answers_h();
        let side = dp(self.scale, 10.0);
        Rect { x: side, y: top + dp(self.scale, 4.0), w: (w - 2 * side).max(1), h: (h - top - bottom - dp(self.scale, 8.0)).max(1) }
    }

    /// The key row's height: one row of 52, or two of 44 under a 6 margin.
    pub(super) fn keys_h(&self) -> i32 {
        if self.prefs.two_rows {
            dp(self.scale, 6.0 + 2.0 * 44.0)
        } else {
            dp(self.scale, 52.0)
        }
    }

    pub(super) fn top_inset(&self) -> i32 {
        self.insets.0
    }

    pub(super) fn bottom_inset(&self) -> i32 {
        self.insets.1
    }

    /// What the system draws over the window, asked again: laid out anew
    /// when it changed (the keyboard up or down, turned sideways).
    fn read_insets(&mut self) {
        self.insets_at = Instant::now();
        let Some((top, bottom, keyboard)) = platform::insets() else { return };
        if (top, bottom) != self.insets {
            self.insets = (top, bottom);
            self.keyboard = keyboard || self.keyboard && bottom > 0;
            self.fit();
            self.dirty = true;
        }
    }

    /// A window onto the session's terminal, not its owner: the phone
    /// never sizes it (nor so reshapes it under the desktop's window, or
    /// anyone's). It keeps the size the session gives it, and is drawn to
    /// the phone's width by wrapping its lines again (draw.rs). Laid out
    /// again here when the phone's room changes.
    fn fit(&mut self) {
        self.dirty = true;
    }

    /// Terminal `id` shown.
    pub(super) fn show(&mut self, id: u64) {
        // From the list: the terminal comes in from the right over it.
        if self.home {
            self.page_move(true);
        }
        self.home_q_on = false;
        if self.current != Some(id) {
            self.zoom = 1.0;
            self.pan = (0.0, 0.0);
        }
        if self.prefs.last != Some(id) || self.prefs.recent.first() != Some(&id) {
            self.prefs.last = Some(id);
            self.prefs.recent.retain(|r| *r != id);
            self.prefs.recent.insert(0, id);
            self.prefs.recent.truncate(12);
            self.prefs.save();
        }
        self.current = Some(id);
        self.home = false;
        if let Some(t) = self.terms.get_mut(&id) {
            t.vt.scroll_to_bottom();
            t.fling = 0.0;
        }
        self.fit();
        self.dirty = true;
    }

    /// The terminal's name, as the drawer and the app bar say it: the
    /// program running, else its folder's name.
    pub(super) fn name_of(&self, id: u64) -> String {
        let Some(t) = self.terms.get(&id) else { return "Terminal".into() };
        let shells = ["bash", "zsh", "fish", "sh", "tcsh", "csh", "nu", "dash"];
        let fg = t.fg.trim_start_matches('-');
        if !fg.is_empty() && !shells.contains(&fg) {
            return fg.to_string();
        }
        let title = t.vt.title();
        if !title.trim().is_empty() && title.len() < 40 {
            return title.trim().to_string();
        }
        self.folder_of(id).rsplit('/').next().filter(|s| !s.is_empty()).unwrap_or("~").to_string()
    }

    /// Where it is, home as ~.
    pub(super) fn folder_of(&self, id: u64) -> String {
        let Some(t) = self.terms.get(&id) else { return String::new() };
        let cwd = if t.cwd.is_empty() { t.vt.pwd() } else { t.cwd.clone() };
        let cwd = cwd.strip_prefix("file://").map(|s| s.find('/').map_or(s, |i| &s[i..])).unwrap_or(&cwd);
        static REMOTE_HOME: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
        let remote_home = REMOTE_HOME.get_or_init(|| std::env::var("JOT_REMOTE_HOME").ok());
        if let Some(home) = remote_home.as_deref() {
            if let Some(rest) = cwd.strip_prefix(home) {
                return format!("~{rest}");
            }
        } else if let Some(home) = home_of(cwd) {
            if let Some(rest) = cwd.strip_prefix(&home) {
                return format!("~{rest}");
            }
        }
        cwd.to_string()
    }

    pub(super) fn machine(&self) -> String {
        self.host.clone().unwrap_or_else(|| crate::mux::hostname().to_string())
    }

    fn redraw(&mut self) {
        if let Some(w) = &self.window {
            w.request_redraw();
        }
    }

    fn present(&mut self) {
        let whole = Rect { x: 0, y: 0, w: self.canvas.width, h: self.canvas.height };
        // Only the rows that changed since the frame before go to the GPU:
        // the whole of a phone's screen is 10 MB a frame.
        let (w, h) = (self.canvas.width.max(1) as usize, self.canvas.height.max(1) as usize);
        let mut damage = Vec::new();
        if self.shown.len() != self.canvas.pixels.len() {
            damage.push(whole);
        } else {
            let mut run: Option<usize> = None;
            for y in 0..=h {
                let changed = y < h && self.shown[y * w..(y + 1) * w] != self.canvas.pixels[y * w..(y + 1) * w];
                match (changed, run) {
                    (true, None) => run = Some(y),
                    (false, Some(from)) => {
                        damage.push(Rect { x: 0, y: from as i32, w: w as i32, h: (y - from) as i32 });
                        run = None;
                    }
                    _ => {}
                }
            }
        }
        if damage.is_empty() {
            return;
        }
        // Copy only the damaged rows into `self.shown` (4 KB for a 1-row change vs 10.4 MB full clone).
        if self.shown.len() != self.canvas.pixels.len() {
            self.shown.clone_from(&self.canvas.pixels);
        } else {
            for r in &damage {
                let y0 = (r.y.max(0) as usize).min(h);
                let y1 = ((r.y + r.h).max(0) as usize).min(h);
                let start = y0 * w;
                let end = y1 * w;
                self.shown[start..end].copy_from_slice(&self.canvas.pixels[start..end]);
            }
        }
        if let Some(g) = self.gpu.as_mut() {
            if g.present(&self.canvas, &damage, &[]) {
                return;
            }
            // Not shown this time: all of it next time.
            self.shown.clear();
        }
        let Some(surface) = self.surface.as_mut() else { return };
        let (sw, sh) = (self.canvas.width.max(1) as u32, self.canvas.height.max(1) as u32);
        if self.surf_size != (sw, sh) {
            let _ = surface.resize(NonZeroU32::new(sw).unwrap(), NonZeroU32::new(sh).unwrap());
            self.surf_size = (sw, sh);
        }
        if let Ok(mut buf) = surface.buffer_mut() {
            if buf.len() == self.canvas.pixels.len() {
                buf.copy_from_slice(&self.canvas.pixels);
                let _ = buf.present();
            }
        }
    }
}

/// /home/NAME or /Users/NAME at the start of a path: its home, for ~.
fn home_of(path: &str) -> Option<String> {
    let mut parts = path.splitn(4, '/');
    let (_, top, name) = (parts.next()?, parts.next()?, parts.next()?);
    matches!(top, "home" | "Users").then(|| format!("/{top}/{name}")).filter(|_| !name.is_empty())
}

impl ApplicationHandler for Mobile {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_none() {
            let attrs = Window::default_attributes().with_title("jot").with_inner_size(winit::dpi::LogicalSize::new(400.0, 860.0));
            let Ok(window) = event_loop.create_window(attrs) else { return };
            let window = Rc::new(window);
            self.scale = window.scale_factor() as f32;
            self.tfont = Self::terminal_font(&self.config, self.scale, self.prefs.text_step);
            self.ty = Self::interface(&self.config, self.scale);
            let size = window.inner_size();
            self.canvas.resize(size.width.max(1) as i32, size.height.max(1) as i32);
            // The Android emulator's GPU loses part of what is uploaded to
            // it (rows of the last frame left on screen): there, the CPU's
            // way. JOT_CPU=1 asks for it anywhere.
            let cpu = std::env::var_os("JOT_CPU").is_some() || (cfg!(target_os = "android") && emulator());
            self.gpu = if cpu { None } else { unsafe { crate::gpu::Gpu::new(&window, event_loop.owned_display_handle(), size.width.max(1), size.height.max(1)) } };
            self.shown.clear();
            if self.gpu.is_none() {
                if let Ok(ctx) = softbuffer::Context::new(window.clone()) {
                    self.surface = softbuffer::Surface::new(&ctx, window.clone()).ok();
                }
            }
            crate::debuglog::log(format!("mobile: drawn with {}", self.gpu.as_ref().map_or("the CPU", |g| g.name.as_str())));
            self.window = Some(window);
            self.start_reach();
        }
        if self.client.is_none() {
            self.connect();
        }
        self.read_insets();
        self.fit();
        self.redraw();
    }

    fn suspended(&mut self, _: &ActiveEventLoop) {
        // Android takes the window's surface away: the GPU's goes with it,
        // made again on resuming.
        if cfg!(target_os = "android") {
            self.gpu = None;
            self.surface = None;
            self.window = None;
        }
    }

    fn user_event(&mut self, _: &ActiveEventLoop, _: ()) {
        self.reach_heard();
        self.attach_heard();
        self.heard();
        if self.dirty {
            self.redraw();
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(s) => {
                self.canvas.resize(s.width.max(1) as i32, s.height.max(1) as i32);
                if let Some(g) = self.gpu.as_mut() {
                    g.resize(s.width.max(1), s.height.max(1));
                }
                self.shown.clear();
                self.fit();
                self.redraw();
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.scale = scale_factor as f32;
                self.tfont = Self::terminal_font(&self.config, self.scale, self.prefs.text_step);
                self.ty = Self::interface(&self.config, self.scale);
                self.fit();
            }
            WindowEvent::RedrawRequested => {
                self.heard();
                self.draw();
                self.present();
                self.dirty = false;
                if self.animating() {
                    self.redraw();
                }
            }
            WindowEvent::ModifiersChanged(m) => self.mods = m.state(),
            WindowEvent::Touch(t) => self.finger_event(t.phase, t.id, t.location.x as f32, t.location.y as f32),
            WindowEvent::CursorMoved { position, .. } => self.pointer_moved(position.x as f32, position.y as f32),
            WindowEvent::MouseInput { state, button: winit::event::MouseButton::Left, .. } => self.pointer_button(state),
            WindowEvent::MouseWheel { delta, .. } => {
                let lines = match delta {
                    winit::event::MouseScrollDelta::LineDelta(_, y) => -y * 3.0,
                    winit::event::MouseScrollDelta::PixelDelta(p) => -(p.y as f32) / self.tfont.cell_h.max(1) as f32,
                };
                self.scroll_lines(lines);
            }
            WindowEvent::KeyboardInput { event, .. } => self.key(event),


            WindowEvent::Ime(winit::event::Ime::Commit(text)) => {
                // The key just typed, said again by an input method: once.
                let again = self.keyed.take().is_some_and(|(k, at)| k == text && at.elapsed() < Duration::from_millis(80));
                if !again {
                    self.type_text(&text);
                }
            }
            _ => {}
        }
        if self.dirty {
            self.redraw();
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.attach_heard();
        self.heard();
        // The system's bars and keyboard: asked again now and then (the
        // keyboard coming says nothing to the window), more often while
        // it may be up.
        let every = if self.keyboard { Duration::from_millis(250) } else { Duration::from_millis(1000) };
        if cfg!(target_os = "android") && self.insets_at.elapsed() >= every {
            self.read_insets();
        }
        // A finger held: the long press, or a key's repeat, when it is due.
        let held = self.held_tick();
        // Wake once when a static toast enters its 1300..1600 ms fade window.
        let toast_wake = self.told.as_ref().and_then(|(_, at)| {
            let fade_at = *at + Duration::from_millis(1300);
            (Instant::now() < fade_at).then_some(fade_at)
        });
        let wake = match (held, toast_wake) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        if self.dirty || self.animating() {
            self.redraw();
        }
        let flow = match wake {
            Some(at) => winit::event_loop::ControlFlow::WaitUntil(at.max(Instant::now() + Duration::from_millis(4))),
            None if cfg!(target_os = "android") => winit::event_loop::ControlFlow::WaitUntil(Instant::now() + every),
            None => winit::event_loop::ControlFlow::Wait,
        };
        event_loop.set_control_flow(flow);
    }
}

impl Mobile {
    fn animating(&self) -> bool {
        let toast_fading = self.told.as_ref().is_some_and(|t| {
            let e = t.1.elapsed();
            e >= Duration::from_millis(1300) && e < Duration::from_millis(1650)
        });
        let press_fading = self.pressed.is_some_and(|(_, up)| up.is_some());
        self.sheet.moving() || self.right.moving() || self.page.moving() || self.finder.moving() || toast_fading || self.flick.is_some() || self.page_moving() || press_fading || self.slide.is_some_and(|s| s.0.elapsed() < SLIDE)
    }
}

/// The mobile client, until its window closes. `host`: the machine whose
/// session it shows; none for this one's.
pub fn run(event_loop: EventLoop<()>, host: Option<String>) {
    let mut m = Mobile::new(Some(event_loop.create_proxy()), host);
    let _ = event_loop.run_app(&mut m);
}

/// Whether this is the Android emulator (its hardware is "ranchu").
fn emulator() -> bool {
    #[cfg(target_os = "android")]
    {
        platform::android_prop(c"ro.hardware").is_some_and(|s| s.trim() == "ranchu")
    }
    #[cfg(not(target_os = "android"))]
    {
        std::process::Command::new("getprop").arg("ro.hardware").output().is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == "ranchu")
    }
}

impl Mobile {
    /// Machine `i` of the list shown: its session reached in place of this
    /// one's, and kept as the one to open on.
    pub(super) fn switch_machine(&mut self, i: usize) {
        let Some(name) = self.prefs.machines.get(i).map(|m| m.0.clone()) else { return };
        if self.host.as_deref() == Some(name.as_str()) && self.client.is_some() {
            return;
        }
        // The terminals hold the connection (their answers go by it): they
        // go first, so that it ends.
        self.terms.clear();
        self.workspaces.clear();
        self.asked.clear();
        self.current = None;
        self.client = None;
        self.attaching = None;
        while self.rx.try_recv().is_ok() {}
        self.home = true;
        self.list_y = 0.0;
        self.ws_filter = None;
        let here = crate::mux::hostname();
        self.host = (!cfg!(not(target_os = "android")) || name != here).then(|| name.clone());
        self.prefs.host = Some(name);
        self.prefs.save();
        self.link = Link::Reaching;
        self.connect();
        self.dirty = true;
    }
}

/// How long a terminal takes to slide in after a swipe.
const SLIDE: Duration = Duration::from_millis(240);

impl Mobile {
    /// How far sideways the terminal is drawn: with the finger while it
    /// swipes, then sliding to its place, quick then slow (ease out).
    pub(super) fn term_offset(&self) -> i32 {
        if self.swipe_dx != 0.0 {
            return self.swipe_dx as i32;
        }
        match self.slide {
            Some((at, from)) if at.elapsed() < SLIDE => {
                let t = at.elapsed().as_secs_f32() / SLIDE.as_secs_f32();
                let left = (1.0 - t).powi(3);
                (from * left) as i32
            }
            _ => 0,
        }
    }
}

#[cfg(test)]
pub(crate) mod bench_hooks {
    use super::*;
    use crate::canvas::icons;
    use crate::vt::Cell;

    pub fn new_phone(w: i32, h: i32, scale: f32) -> Mobile {
        let mut m = Mobile::new(None, Some("woodwind".into()));
        m.scale = scale;
        m.tfont = Mobile::terminal_font(&m.config, scale, 0);
        m.ty = Mobile::interface(&m.config, scale);
        m.canvas.resize(w, h);
        m.canvas.fill(Rect { x: 0, y: 0, w, h }, m.theme.bg);
        m.link = Link::Up;
        m.insets = (dp(scale, 36.0), dp(scale, 24.0));
        m
    }

    pub fn seed_fleet(m: &mut Mobile, sample_ansi: &[u8], sb_lines: usize) {
        let ws_defs = [
            ("jot", 0x3E63DD, icons::WORKSPACE[0]),
            ("kernel", 0x30A46C, icons::WORKSPACE[1]),
            ("infra", 0xE5484D, icons::WORKSPACE[2]),
            ("ml-train", 0xF5A623, icons::WORKSPACE[3]),
            ("docs", 0x8E4EC6, icons::WORKSPACE[4]),
            ("ops", 0x00A2C7, icons::WORKSPACE[5]),
        ];
        m.workspaces.clear();
        m.terms.clear();
        m.prefs.recent.clear();
        let mut id = 1u64;
        for (wi, &(wname, tint, mark)) in ws_defs.iter().enumerate() {
            let mut panes = Vec::new();
            for j in 0..4 {
                let mut vt = Terminal::new(120, 40, 10000, m.theme, Box::new(|_| {}));
                if id == 1 {
                    for line_i in 0..sb_lines {
                        let s = if line_i % 97 == 0 {
                            format!("\x1b[33mWARN\x1b[0m frame={line_i} gpu_upload latency=1.42ms pane=alpha src/gpu.rs:{line_i}\r\n")
                        } else {
                            format!("line {line_i:05}: worker processed chunk ok bytes=4096 status=200\r\n")
                        };
                        vt.write(s.as_bytes());
                    }
                    vt.write(sample_ansi);
                } else {
                    vt.write(b"user@woodwind:~/scripts/jot$ cargo test --release\r\n");
                }
                let commands = if id == 1 {
                    vec![
                        Cmd { line: "cargo build --release".into(), row: 10, ended: Some(Some(0)) },
                        Cmd { line: "cargo test --release --bin jot".into(), row: 100, ended: Some(Some(0)) },
                    ]
                } else {
                    Vec::new()
                };
                m.terms.insert(
                    id,
                    Term {
                        vt,
                        cols: 120,
                        rows: 40,
                        cwd: format!("/home/jeffjose/scripts/{wname}/pkg-{j}"),
                        fg: if j == 0 { "claude".into() } else if j == 1 { "cargo".into() } else { "zsh".into() },
                        busy: j <= 1,
                        fling: 0.0,
                        commands,
                        waits: (wi == 0 && j == 0).then(|| "Approve tool call?".into()),
                    },
                );
                panes.push(id);
                if m.prefs.recent.len() < 3 {
                    m.prefs.recent.push(id);
                }
                id += 1;
            }
            m.workspaces.push(Ws { name: wname.into(), tint, mark, panes });
        }
        m.current = Some(1);
    }

    pub fn bench_page_blend(m: &mut Mobile, into: bool) -> u32 {
        let n = m.canvas.pixels.len();
        let before = vec![0xFF18_1C24u32; n];
        m.canvas.pixels.fill(0xFF22_2834u32);
        m.trans = Some(trans::Trans {
            at: Some(Instant::now() - Duration::from_millis(120)),
            into,
            before,
        });
        m.page_blend();
        m.canvas.pixels[n / 2]
    }

    pub fn bench_draw_terminal(m: &mut Mobile, feed: Option<&[u8]>) -> u32 {
        m.home = false;
        m.hits.clear();
        if let Some(bytes) = feed {
            if let Some(t) = m.terms.get_mut(&1) {
                t.vt.write(bytes);
            }
        }
        m.draw_terminal();
        m.canvas.pixels[m.canvas.pixels.len() / 2]
    }

    pub fn bench_fit_stretch(lines: &[Vec<Cell>], width: usize) -> usize {
        let mut total = 0usize;
        for src in lines {
            let mut l = src.clone();
            let cuts = draw::fit_stretch(&mut l, width);
            total += l.len() + cuts.len();
        }
        total
    }

    pub fn bench_draw_home(m: &mut Mobile, query: &str) -> u32 {
        m.home = true;
        m.home_q.clear();
        m.home_q.push_str(query);
        m.hits.clear();
        let whole = Rect { x: 0, y: 0, w: m.canvas.width, h: m.canvas.height };
        m.canvas.fill(whole, m.theme.bg);
        m.draw_home();
        m.canvas.pixels[m.canvas.pixels.len() / 3]
    }

    pub fn bench_draw_settings(m: &mut Mobile) -> u32 {
        m.hits.clear();
        m.page.want = true;
        m.page.from = 1.0;
        m.page.held = Some(1.0);
        m.set_page = settings::SetPage::Top;
        m.draw_settings();
        m.canvas.pixels[m.canvas.pixels.len() / 3]
    }

    pub fn bench_pane_menu_and_draw(m: &mut Mobile) -> u32 {
        m.hits.clear();
        let menu = m.pane_menu(1, "error[E0382]: borrow of moved value".into());
        m.sheet_of = SheetOf::Menu(Rc::new(menu));
        m.sheet.held = Some(1.0);
        m.draw_menu(1.0);
        m.canvas.pixels[m.canvas.pixels.len() - 1080 * 200]
    }

    pub fn bench_answers(menu_lines: &[Vec<char>], plain_lines: &[Vec<char>]) -> usize {
        let a = answers::choices(menu_lines).len();
        let b = answers::choices(plain_lines).len();
        a + b
    }

    pub fn bench_fling(m: &mut Mobile) -> f32 {
        let now = Instant::now();
        m.samples.clear();
        for i in 0..8 {
            m.samples.push((now - Duration::from_millis(80 - i * 10), 1200.0 - i as f32 * 45.0));
        }
        let v = m.release_speed();
        let mut total = v;
        if let Some(mut f) = fling::Flick::new(v.abs().max(2400.0), 3.0) {
            f.at = Instant::now() - Duration::from_millis(100);
            for _ in 0..20 {
                if let Some(d) = f.step() {
                    total += d;
                }
            }
        }
        total
    }

    pub fn bench_tfind(m: &mut Mobile, query: &str) -> usize {
        m.tfind.clear();
        m.tfind.push_str(query);
        m.tfind_cache.0.clear();
        m.tfind_hits().len()
    }

    pub fn bench_present_damage_diff(m: &mut Mobile) -> usize {
        let w = m.canvas.width as usize;
        let h = m.canvas.height as usize;
        if m.shown.len() != m.canvas.pixels.len() {
            m.shown = m.canvas.pixels.clone();
        }
        // Mutate 1 row near the bottom (like a cursor blink or single prompt line).
        let row = (h - 200) * w;
        for px in &mut m.canvas.pixels[row..row + w] {
            *px ^= 0x0001_0101;
        }
        m.present();
        m.shown[row] as usize
    }
}
