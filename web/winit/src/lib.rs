//! winit, as much of it as jot uss.events.retain(|e| !matches!(e.1, s, for jot in a browser: one window, the
//! page's canvas, its keys and pointer as the page says them (web/page).
//! The loop waits on its own thread, as winit's does on a desktop: the
//! page draws and listens on another.

pub mod application {
    use crate::{event::WindowEvent, event_loop::ActiveEventLoop, window::WindowId};

    pub trait ApplicationHandler<T: 'static = ()> {
        fn resumed(&mut self, event_loop: &ActiveEventLoop);
        fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent);
        fn user_event(&mut self, _: &ActiveEventLoop, _: T) {}
        fn about_to_wait(&mut self, _: &ActiveEventLoop) {}
        fn exiting(&mut self, _: &ActiveEventLoop) {}
    }
}

pub mod dpi {
    macro_rules! pair {
        ($n:ident, $a:ident, $b:ident) => {
            #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
            pub struct $n<P> {
                pub $a: P,
                pub $b: P,
            }
            impl<P> $n<P> {
                pub const fn new($a: P, $b: P) -> Self {
                    $n { $a, $b }
                }
            }
        };
    }
    pair!(PhysicalSize, width, height);
    pair!(LogicalSize, width, height);
    pair!(PhysicalPosition, x, y);
    pair!(LogicalPosition, x, y);

    /// What a window is asked to be, in the screen's dots or not: used for a
    /// second one; the first is as large as the page.
    #[derive(Clone, Copy, Debug)]
    pub struct Size(pub(crate) f64, pub(crate) f64, pub(crate) bool);
    impl<P: Into<f64>> From<PhysicalSize<P>> for Size {
        fn from(s: PhysicalSize<P>) -> Size {
            Size(s.width.into(), s.height.into(), true)
        }
    }
    impl<P: Into<f64>> From<LogicalSize<P>> for Size {
        fn from(s: LogicalSize<P>) -> Size {
            Size(s.width.into(), s.height.into(), false)
        }
    }
}

pub mod error {
    #[derive(Debug)]
    pub struct Unsupported;
    impl std::fmt::Display for Unsupported {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("not in a browser")
        }
    }
    impl std::error::Error for Unsupported {}
}

pub mod keyboard {
    macro_rules! codes {
        ($($c:ident),* $(,)?) => {
            #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
            #[non_exhaustive]
            pub enum KeyCode { $($c),* }
            /// By the browser's name for it (KeyboardEvent.code), which is
            /// winit's, but for the logo keys.
            pub(crate) fn code(s: &str) -> Option<KeyCode> {
                match s {
                    "MetaLeft" | "OSLeft" => Some(KeyCode::SuperLeft),
                    "MetaRight" | "OSRight" => Some(KeyCode::SuperRight),
                    $(stringify!($c) => Some(KeyCode::$c),)*
                    _ => None,
                }
            }
        };
    }
    codes! {
        Backquote, Backslash, BracketLeft, BracketRight, Comma, Digit0, Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8, Digit9, Equal,
        IntlBackslash, IntlRo, IntlYen, KeyA, KeyB, KeyC, KeyD, KeyE, KeyF, KeyG, KeyH, KeyI, KeyJ, KeyK, KeyL, KeyM, KeyN, KeyO, KeyP, KeyQ, KeyR, KeyS,
        KeyT, KeyU, KeyV, KeyW, KeyX, KeyY, KeyZ, Minus, Period, Quote, Semicolon, Slash, AltLeft, AltRight, Backspace, CapsLock, ContextMenu, ControlLeft,
        ControlRight, Enter, SuperLeft, SuperRight, ShiftLeft, ShiftRight, Space, Tab, Convert, KanaMode, Lang1, Lang2, Lang3, Lang4, Lang5, NonConvert,
        Delete, End, Help, Home, Insert, PageDown, PageUp, ArrowDown, ArrowLeft, ArrowRight, ArrowUp, NumLock, Numpad0, Numpad1, Numpad2, Numpad3, Numpad4,
        Numpad5, Numpad6, Numpad7, Numpad8, Numpad9, NumpadAdd, NumpadBackspace, NumpadClear, NumpadClearEntry, NumpadComma, NumpadDecimal, NumpadDivide,
        NumpadEnter, NumpadEqual, NumpadHash, NumpadMemoryAdd, NumpadMemoryClear, NumpadMemoryRecall, NumpadMemoryStore, NumpadMemorySubtract,
        NumpadMultiply, NumpadParenLeft, NumpadParenRight, NumpadStar, NumpadSubtract, Escape, Fn, FnLock, PrintScreen, ScrollLock, Pause, BrowserBack,
        BrowserFavorites, BrowserForward, BrowserHome, BrowserRefresh, BrowserSearch, BrowserStop, Eject, LaunchApp1, LaunchApp2, LaunchMail, MediaPlayPause,
        MediaSelect, MediaStop, MediaTrackNext, MediaTrackPrevious, Power, Sleep, AudioVolumeDown, AudioVolumeMute, AudioVolumeUp, WakeUp, Meta, Hyper,
        Turbo, Abort, Resume, Suspend, Again, Copy, Cut, Find, Open, Paste, Props, Select, Undo, Hiragana, Katakana, F1, F2, F3, F4, F5, F6, F7, F8, F9, F10,
        F11, F12, F13, F14, F15, F16, F17, F18, F19, F20, F21, F22, F23, F24, F25, F26, F27, F28, F29, F30, F31, F32, F33, F34, F35
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub enum PhysicalKey {
        Code(KeyCode),
        Unidentified(NativeKeyCode),
    }
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub enum NativeKeyCode {
        Unidentified,
    }

    /// The key as its layout has it: a character; any other by its name.
    #[derive(Clone, Debug, PartialEq, Eq, Hash)]
    pub enum Key {
        Character(String),
        Named(String),
    }

    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct ModifiersState(u8);
    impl ModifiersState {
        pub const SHIFT: Self = Self(1);
        pub const CONTROL: Self = Self(2);
        pub const ALT: Self = Self(4);
        pub const SUPER: Self = Self(8);
        pub const fn empty() -> Self {
            Self(0)
        }
        pub(crate) const fn of(bits: u8) -> Self {
            Self(bits)
        }
        pub const fn is_empty(&self) -> bool {
            self.0 == 0
        }
        pub const fn contains(&self, o: Self) -> bool {
            self.0 & o.0 == o.0
        }
        pub const fn shift_key(&self) -> bool {
            self.contains(Self::SHIFT)
        }
        pub const fn control_key(&self) -> bool {
            self.contains(Self::CONTROL)
        }
        pub const fn alt_key(&self) -> bool {
            self.contains(Self::ALT)
        }
        pub const fn super_key(&self) -> bool {
            self.contains(Self::SUPER)
        }
    }
    impl std::ops::BitOr for ModifiersState {
        type Output = Self;
        fn bitor(self, o: Self) -> Self {
            Self(self.0 | o.0)
        }
    }
}

pub mod event {
    use crate::dpi::{PhysicalPosition, PhysicalSize};
    use crate::keyboard::{Key, ModifiersState, PhysicalKey};
    use std::path::PathBuf;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct DeviceId;
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub enum ElementState {
        Pressed,
        Released,
    }
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub enum MouseButton {
        Left,
        Right,
        Middle,
        Back,
        Forward,
        Other(u16),
    }
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub enum MouseScrollDelta {
        LineDelta(f32, f32),
        PixelDelta(PhysicalPosition<f64>),
    }
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Modifiers(pub(crate) ModifiersState);
    impl Modifiers {
        pub fn state(&self) -> ModifiersState {
            self.0
        }
    }
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct KeyEvent {
        pub physical_key: PhysicalKey,
        pub logical_key: Key,
        pub text: Option<String>,
        pub state: ElementState,
        pub repeat: bool,
        pub(crate) plain: Key,
    }

    /// A finger: none is told by the page, which says one as the pointer.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Touch {
        pub device_id: DeviceId,
        pub phase: TouchPhase,
        pub location: PhysicalPosition<f64>,
        pub id: u64,
    }
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub enum TouchPhase {
        Started,
        Moved,
        Ended,
        Cancelled,
    }

    #[derive(Clone, Debug, PartialEq)]
    #[non_exhaustive]
    pub enum WindowEvent {
        Resized(PhysicalSize<u32>),
        Moved(PhysicalPosition<i32>),
        CloseRequested,
        DroppedFile(PathBuf),
        HoveredFile(PathBuf),
        HoveredFileCancelled,
        Focused(bool),
        KeyboardInput { device_id: DeviceId, event: KeyEvent, is_synthetic: bool },
        ModifiersChanged(Modifiers),
        CursorMoved { device_id: DeviceId, position: PhysicalPosition<f64> },
        CursorLeft { device_id: DeviceId },
        MouseWheel { device_id: DeviceId, delta: MouseScrollDelta },
        MouseInput { device_id: DeviceId, state: ElementState, button: MouseButton },
        Touch(Touch),
        ScaleFactorChanged { scale_factor: f64 },
        RedrawRequested,
    }
}

pub mod platform {
    pub mod modifier_supplement {
        pub trait KeyEventExtModifierSupplement {
            fn key_without_modifiers(&self) -> crate::keyboard::Key;
        }
        impl KeyEventExtModifierSupplement for crate::event::KeyEvent {
            fn key_without_modifiers(&self) -> crate::keyboard::Key {
                self.plain.clone()
            }
        }
    }
    pub mod x11 {
        pub trait WindowAttributesExtX11 {
            fn with_name(self, general: &str, instance: &str) -> Self;
        }
        impl WindowAttributesExtX11 for crate::window::WindowAttributes {
            fn with_name(self, _: &str, _: &str) -> Self {
                self
            }
        }
    }
    pub mod wayland {
        pub trait WindowAttributesExtWayland {
            fn with_name(self, general: &str, instance: &str) -> Self;
        }
        impl WindowAttributesExtWayland for crate::window::WindowAttributes {
            fn with_name(self, _: &str, _: &str) -> Self {
                self
            }
        }
    }
}

pub mod monitor {
    use crate::dpi::{PhysicalPosition, PhysicalSize};

    /// The page is all there is.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct MonitorHandle;
    impl MonitorHandle {
        pub fn position(&self) -> PhysicalPosition<i32> {
            PhysicalPosition::new(0, 0)
        }
        pub fn size(&self) -> PhysicalSize<u32> {
            crate::event_loop::size(1)
        }
    }
}

pub mod window {
    use crate::dpi::{PhysicalPosition, PhysicalSize, Size};
    use crate::error::Unsupported;
    use crate::event_loop::{self, page};
    use crate::monitor::MonitorHandle;
    use jot_web_std::link::quoted;
    use std::cell::RefCell;

    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
    pub struct WindowId(pub(crate) u64);
    impl From<WindowId> for u64 {
        fn from(id: WindowId) -> u64 {
            id.0
        }
    }

    #[derive(Clone, Debug)]
    pub struct Icon;
    impl Icon {
        pub fn from_rgba(_: Vec<u8>, _: u32, _: u32) -> Result<Icon, Unsupported> {
            Ok(Icon)
        }
    }
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum WindowLevel {
        Normal,
        AlwaysOnTop,
        AlwaysOnBottom,
    }
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum ResizeDirection {
        East,
        North,
        NorthEast,
        NorthWest,
        South,
        SouthEast,
        SouthWest,
        West,
    }
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub enum Fullscreen {
        Borderless(Option<MonitorHandle>),
    }

    macro_rules! cursors {
        ($($c:ident $n:literal),* $(,)?) => {
            #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
            pub enum CursorIcon { $($c),* }
            impl CursorIcon {
                /// As CSS has it.
                pub fn name(&self) -> &'static str {
                    match self { $(CursorIcon::$c => $n),* }
                }
            }
        };
    }
    cursors! {
        Default "default", ContextMenu "context-menu", Help "help", Pointer "pointer", Progress "progress", Wait "wait", Cell "cell",
        Crosshair "crosshair", Text "text", VerticalText "vertical-text", Alias "alias", Copy "copy", Move "move", NoDrop "no-drop",
        NotAllowed "not-allowed", Grab "grab", Grabbing "grabbing", AllScroll "all-scroll", ColResize "col-resize", RowResize "row-resize",
        NResize "n-resize", EResize "e-resize", SResize "s-resize", WResize "w-resize", NeResize "ne-resize", NwResize "nw-resize",
        SeResize "se-resize", SwResize "sw-resize", EwResize "ew-resize", NsResize "ns-resize", NeswResize "nesw-resize", NwseResize "nwse-resize",
    }

    #[derive(Clone, Debug, Default)]
    pub struct WindowAttributes {
        pub(crate) title: String,
        decorated: bool,
        pub(crate) size: Option<Size>,
    }
    impl WindowAttributes {
        pub fn with_title(mut self, t: impl Into<String>) -> Self {
            self.title = t.into();
            self
        }
        pub fn with_decorations(mut self, on: bool) -> Self {
            self.decorated = on;
            self
        }
        pub fn with_inner_size(mut self, s: impl Into<Size>) -> Self {
            self.size = Some(s.into());
            self
        }
        pub fn with_position(self, _: PhysicalPosition<i32>) -> Self {
            self
        }
        pub fn with_window_icon(self, _: Option<Icon>) -> Self {
            self
        }
        pub fn with_maximized(self, _: bool) -> Self {
            self
        }
        pub fn with_visible(self, _: bool) -> Self {
            self
        }
    }

    impl AsRef<Window> for Window {
        fn as_ref(&self) -> &Window {
            self
        }
    }

    impl Drop for Window {
        fn drop(&mut self) {
            event_loop::closed(self.id);
            page(&format!("{{\"window\":{},\"close\":1}}", self.id));
        }
    }

    pub struct Window {
        id: u64,
        decorated: bool,
        cursor: RefCell<&'static str>,
        title: RefCell<String>,
    }

    impl Window {
        pub fn default_attributes() -> WindowAttributes {
            WindowAttributes { title: String::new(), decorated: true, size: None }
        }
        pub(crate) fn new(id: u64, a: WindowAttributes) -> Window {
            let w = Window { id, decorated: a.decorated, cursor: RefCell::new("default"), title: RefCell::new(String::new()) };
            w.set_title(&a.title);
            w
        }
        /// A phone's keyboard, up or away: the browser's own to say.
        pub fn set_ime_allowed(&self, _: bool) {}
        pub fn id(&self) -> WindowId {
            WindowId(self.id)
        }
        pub fn inner_size(&self) -> PhysicalSize<u32> {
            event_loop::size(self.id)
        }
        pub fn outer_size(&self) -> PhysicalSize<u32> {
            event_loop::size(self.id)
        }
        pub fn scale_factor(&self) -> f64 {
            event_loop::scale(self.id)
        }
        pub fn request_redraw(&self) {
            event_loop::redraw(self.id);
        }
        pub fn pre_present_notify(&self) {}
        pub fn set_title(&self, t: &str) {
            if *self.title.borrow() != t {
                *self.title.borrow_mut() = t.to_string();
                page(&format!("{{\"window\":{},\"title\":{}}}", self.id, quoted(t)));
            }
        }
        pub fn set_cursor(&self, c: impl Into<CursorIcon>) {
            let n = c.into().name();
            if *self.cursor.borrow() != n {
                *self.cursor.borrow_mut() = n;
                page(&format!("{{\"window\":{},\"cursor\":\"{n}\"}}", self.id));
            }
        }
        pub fn request_inner_size(&self, _: impl Into<Size>) -> Option<PhysicalSize<u32>> {
            None
        }
        pub fn outer_position(&self) -> Result<PhysicalPosition<i32>, Unsupported> {
            Err(Unsupported)
        }
        pub fn inner_position(&self) -> Result<PhysicalPosition<i32>, Unsupported> {
            Err(Unsupported)
        }
        pub fn set_outer_position(&self, _: PhysicalPosition<i32>) {}
        pub fn set_visible(&self, _: bool) {}
        pub fn set_window_level(&self, _: WindowLevel) {}
        pub fn focus_window(&self) {}
        pub fn is_decorated(&self) -> bool {
            self.decorated
        }
        /// As large as the page, its edges the browser's.
        pub fn is_maximized(&self) -> bool {
            true
        }
        /// The page over the whole screen, or no longer: there the browser
        /// leaves jot the keys it keeps for itself (Ctrl W, Ctrl T, Ctrl N).
        pub fn set_maximized(&self, _: bool) {
            page("{\"fullscreen\":1}");
        }
        pub fn set_minimized(&self, _: bool) {}
        pub fn fullscreen(&self) -> Option<Fullscreen> {
            None
        }
        pub fn drag_window(&self) -> Result<(), Unsupported> {
            Err(Unsupported)
        }
        pub fn drag_resize_window(&self, _: ResizeDirection) -> Result<(), Unsupported> {
            Err(Unsupported)
        }
        pub fn primary_monitor(&self) -> Option<MonitorHandle> {
            Some(MonitorHandle)
        }
        pub fn available_monitors(&self) -> std::iter::Once<MonitorHandle> {
            std::iter::once(MonitorHandle)
        }
    }
}

pub mod event_loop {
    use crate::application::ApplicationHandler;
    use crate::dpi::{PhysicalPosition, PhysicalSize};
    use crate::error::Unsupported;
    use crate::event::{DeviceId, ElementState, KeyEvent, Modifiers, MouseButton, MouseScrollDelta, WindowEvent};
    use crate::keyboard::{code, Key, ModifiersState, NativeKeyCode, PhysicalKey};
    use crate::monitor::MonitorHandle;
    use crate::window::{Window, WindowAttributes, WindowId};
    use jot_web_std::link;
    pub(crate) use jot_web_std::link::page;
    use jot_web_wire::In;
    use std::cell::Cell;
    use std::collections::{BTreeMap, VecDeque};
    use std::marker::PhantomData;
    use std::sync::{Arc, Condvar, Mutex};
    use std::time::{Duration, Instant};

    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub enum ControlFlow {
        Poll,
        #[default]
        Wait,
        WaitUntil(Instant),
    }

    /// What the page last said, and what waits to be handled.
    struct State {
        events: VecDeque<(u64, WindowEvent)>,
        user: bool,
        mods: u8,
        windows: BTreeMap<u64, Win>,
    }

    #[derive(Clone, Copy, Default)]
    struct Win {
        size: PhysicalSize<u32>,
        scale: f64,
        redraw: bool,
        /// A frame given to the page and not drawn yet: the next waits, so
        /// that jot draws at the screen's pace.
        drawing: Option<Instant>,
    }

    impl Win {
        /// Whether to be drawn now; or, by a frame not drawn yet, when.
        fn due(&self) -> Option<Option<Instant>> {
            self.redraw.then(|| self.drawing.map(|t| t + LATE).filter(|t| *t > Instant::now()))
        }
    }

    static STATE: Mutex<State> = Mutex::new(State { events: VecDeque::new(), user: false, mods: 0, windows: BTreeMap::new() });
    static WOKEN: Condvar = Condvar::new();
    /// A frame not said to be drawn in this time (a tab not shown) holds
    /// the next no longer.
    const LATE: Duration = Duration::from_millis(250);

    fn win<T>(id: u64, f: impl FnOnce(&mut Win) -> T) -> Option<T> {
        STATE.lock().unwrap().windows.get_mut(&id).map(f)
    }
    pub(crate) fn size(id: u64) -> PhysicalSize<u32> {
        win(id, |w| w.size).unwrap_or(PhysicalSize::new(1, 1))
    }
    pub(crate) fn scale(id: u64) -> f64 {
        win(id, |w| w.scale).unwrap_or(1.0)
    }
    pub(crate) fn redraw(id: u64) {
        win(id, |w| w.redraw = true);
    }
    pub(crate) fn closed(id: u64) {
        STATE.lock().unwrap().windows.remove(&id);
    }
    /// A frame is on its way to the page (softbuffer's present).
    pub fn presented(id: WindowId) {
        win(id.0, |w| w.drawing = Some(Instant::now()));
    }

    /// One thing the page said: see web/page/page.js, which writes it.
    fn said(m: &[u8]) -> Option<()> {
        let mut i = In(m);
        let (what, id) = (i.u8()?, i.u32()? as u64);
        let mut s = STATE.lock().unwrap();
        let state = |on: u8| if on != 0 { ElementState::Pressed } else { ElementState::Released };
        let device_id = DeviceId;
        // Keys and the pointer say which modifiers are held.
        if matches!(what, 1 | 2 | 3 | 5) {
            let mods = i.u8()?;
            if mods != s.mods {
                s.mods = mods;
                s.events.push_back((id, WindowEvent::ModifiersChanged(Modifiers(ModifiersState::of(mods)))));
            }
        }
        match what {
            0 => {
                let (size, scale) = (PhysicalSize::new(i.u32()?, i.u32()?), i.u32()? as f64 / 1000.0);
                let w = s.windows.entry(id).or_default();
                let was = std::mem::replace(w, Win { size, scale, ..*w });
                if scale != was.scale && was.size.width != 0 {
                    s.events.push_back((id, WindowEvent::ScaleFactorChanged { scale_factor: scale }));
                }
                if size != was.size {
                    s.events.push_back((id, WindowEvent::Resized(size)));
                }
            }
            1 => {
                let (on, repeat) = (i.u8()?, i.u8()? != 0);
                let (c, key, plain) = (i.str()?, i.str()?, i.str()?);
                let one = |k: &str| k.chars().count() == 1;
                let name = |k: String| if one(&k) { Key::Character(k) } else { Key::Named(k) };
                let text = match key.as_str() {
                    "Enter" => Some("\r".to_string()),
                    "Tab" => Some("\t".to_string()),
                    "Backspace" => Some("\u{8}".to_string()),
                    "Escape" => Some("\u{1b}".to_string()),
                    "Delete" => Some("\u{7f}".to_string()),
                    k if one(k) => Some(key.clone()),
                    _ => None,
                };
                let event = KeyEvent {
                    physical_key: code(&c).map_or(PhysicalKey::Unidentified(NativeKeyCode::Unidentified), PhysicalKey::Code),
                    logical_key: name(key),
                    text: text.filter(|_| on != 0),
                    state: state(on),
                    repeat,
                    plain: name(plain),
                };
                s.events.push_back((id, WindowEvent::KeyboardInput { device_id, event, is_synthetic: false }));
            }
            2 => {
                let position = PhysicalPosition::new(i.i32()? as f64, i.i32()? as f64);
                // The last place only, as many come in a frame.
                if let Some((_, WindowEvent::CursorMoved { position: p, .. })) = s.events.back_mut().filter(|e| e.0 == id) {
                    *p = position;
                } else {
                    s.events.push_back((id, WindowEvent::CursorMoved { device_id, position }));
                }
            }
            3 => {
                let (on, b) = (i.u8()?, i.u8()?);
                let button = match b {
                    0 => MouseButton::Left,
                    1 => MouseButton::Middle,
                    2 => MouseButton::Right,
                    3 => MouseButton::Back,
                    4 => MouseButton::Forward,
                    b => MouseButton::Other(b as u16),
                };
                s.events.push_back((id, WindowEvent::MouseInput { device_id, state: state(on), button }));
            }
            4 => s.events.push_back((id, WindowEvent::CursorLeft { device_id })),
            5 => {
                let lines = i.u8()? != 0;
                let (x, y) = (i.i32()? as f64 / 100.0, i.i32()? as f64 / 100.0);
                let delta = if lines { MouseScrollDelta::LineDelta(x as f32, y as f32) } else { MouseScrollDelta::PixelDelta(PhysicalPosition::new(x, y)) };
                s.events.push_back((id, WindowEvent::MouseWheel { device_id, delta }));
            }
            6 => {
                let on = i.u8()? != 0;
                if !on && s.mods != 0 {
                    s.mods = 0;
                    s.events.push_back((id, WindowEvent::ModifiersChanged(Modifiers::default())));
                }
                s.events.push_back((id, WindowEvent::Focused(on)));
            }
            8 => {
                if let Some(w) = s.windows.get_mut(&id) {
                    w.drawing = None;
                }
            }
            9 => s.events.push_back((id, WindowEvent::CloseRequested)),
            _ => {}
        }
        WOKEN.notify_all();
        Some(())
    }

    pub struct EventLoop<T: 'static>(PhantomData<T>);
    pub struct EventLoopBuilder<T: 'static>(PhantomData<T>);
    impl<T> EventLoop<T> {
        pub fn with_user_event() -> EventLoopBuilder<T> {
            EventLoopBuilder(PhantomData)
        }
    }
    impl<T> EventLoopBuilder<T> {
        pub fn build(&mut self) -> Result<EventLoop<T>, Unsupported> {
            link::on_page(|m| {
                said(m);
            });
            Ok(EventLoop(PhantomData))
        }
    }

    /// Wakes the loop, from any thread. (jot's events say nothing but that
    /// there is something to look at: many are one.)
    #[derive(Clone)]
    pub struct EventLoopProxy<T: 'static>(PhantomData<Arc<Mutex<T>>>);
    impl<T> EventLoopProxy<T> {
        pub fn send_event(&self, _: T) -> Result<(), Unsupported> {
            STATE.lock().unwrap().user = true;
            WOKEN.notify_all();
            Ok(())
        }
    }

    #[derive(Clone, Debug)]
    pub struct OwnedDisplayHandle;

    #[derive(Default)]
    pub struct ActiveEventLoop {
        flow: Cell<ControlFlow>,
        ending: Cell<bool>,
        last: Cell<u64>,
    }
    impl ActiveEventLoop {
        pub fn exit(&self) {
            self.ending.set(true);
        }
        pub fn exiting(&self) -> bool {
            self.ending.get()
        }
        pub fn set_control_flow(&self, f: ControlFlow) {
            self.flow.set(f);
        }
        /// The first is the page; any other a window the page opens, which
        /// the browser may refuse: it lets one be only just after a key or
        /// a click.
        pub fn create_window(&self, a: WindowAttributes) -> Result<Window, Unsupported> {
            let id = self.last.get() + 1;
            if id > 1 {
                let crate::dpi::Size(w, h, dots) = a.size.unwrap_or(crate::dpi::Size(800.0, 600.0, false));
                let by = if dots { scale(1) } else { 1.0 };
                let ask = format!("{{\"open\":{id},\"title\":{},\"w\":{},\"h\":{}}}", link::quoted(&a.title), (w / by).ceil(), (h / by).ceil());
                if link::ask_page(&ask, Duration::from_secs(5)).is_none_or(|a| a.first() != Some(&1)) {
                    return Err(Unsupported);
                }
            }
            self.last.set(id);
            Ok(Window::new(id, a))
        }
        pub fn available_monitors(&self) -> std::iter::Once<MonitorHandle> {
            std::iter::once(MonitorHandle)
        }
        pub fn owned_display_handle(&self) -> OwnedDisplayHandle {
            OwnedDisplayHandle
        }
    }

    impl EventLoop<()> {
        pub fn create_proxy(&self) -> EventLoopProxy<()> {
            EventLoopProxy(PhantomData)
        }

        pub fn run_app<A: ApplicationHandler<()>>(self, app: &mut A) -> Result<(), Unsupported> {
            jot_web_std::draws_here();
            let at = ActiveEventLoop::default();
            // Its size first: a window is as large as the page.
            {
                let mut s = STATE.lock().unwrap();
                while s.windows.get(&1).is_none_or(|w| w.size.width == 0) {
                    s = WOKEN.wait(s).unwrap();
                }
                s.events.retain(|e| !matches!(e.1, WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. }));
            }
            app.resumed(&at);
            while !at.exiting() {
                let (events, user) = {
                    let mut s = STATE.lock().unwrap();
                    (std::mem::take(&mut s.events), std::mem::take(&mut s.user))
                };
                if user {
                    app.user_event(&at, ());
                }
                for (id, e) in events {
                    if at.exiting() {
                        break;
                    }
                    app.window_event(&at, WindowId(id), e);
                }
                let draw: Vec<u64> = {
                    let mut s = STATE.lock().unwrap();
                    let due = s.windows.iter_mut().filter(|(_, w)| w.due() == Some(None));
                    due.map(|(id, w)| {
                        w.redraw = false;
                        *id
                    })
                    .collect()
                };
                for id in draw {
                    if !at.exiting() {
                        app.window_event(&at, WindowId(id), WindowEvent::RedrawRequested);
                    }
                }
                if at.exiting() {
                    break;
                }
                app.about_to_wait(&at);
                let until = match at.flow.get() {
                    ControlFlow::Poll => Some(Instant::now()),
                    ControlFlow::Wait => None,
                    ControlFlow::WaitUntil(t) => Some(t),
                };
                let mut s = STATE.lock().unwrap();
                while s.events.is_empty() && !s.user {
                    let now = Instant::now();
                    // A window to be drawn now, or when its last frame is late.
                    let due: Vec<_> = s.windows.values().filter_map(Win::due).collect();
                    if due.contains(&None) {
                        break;
                    }
                    let late = due.into_iter().flatten().min();
                    let end = match (until, late) {
                        (Some(a), Some(b)) => Some(a.min(b)),
                        (a, b) => a.or(b),
                    };
                    match end {
                        Some(t) if t <= now => break,
                        Some(t) => s = WOKEN.wait_timeout(s, t - now).unwrap().0,
                        None => s = WOKEN.wait(s).unwrap(),
                    }
                }
            }
            app.exiting(&at);
            Ok(())
        }
    }
}
