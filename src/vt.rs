//! libghostty-vt, the terminal itself: what the program in a pane has
//! written, kept as a grid of cells with its scrollback, and keys turned
//! into what the program expects to read. A thin, safe face on its C API,
//! with only what jot uses.

use std::ffi::c_void;
use std::ptr::{null, null_mut};

#[allow(non_upper_case_globals, non_camel_case_types, non_snake_case, dead_code, clippy::all)]
pub mod sys {
    include!("ghostty_sys.rs");
}
use sys::*;

use crate::theme::Theme;

pub const BOLD: u16 = 1 << 0;
pub const FAINT: u16 = 1 << 2;
pub const ITALIC: u16 = 1 << 1;
pub const INVERSE: u16 = 1 << 4;
pub const INVISIBLE: u16 = 1 << 5;
pub const STRIKE: u16 = 1 << 6;

/// A cell's variation selector (Cell::vs): drawn as text, or as an emoji.
pub const TEXT: u8 = 1;
pub const EMOJI: u8 = 2;
const UNDERLINE_MASK: u16 = 0x7 << 8;

/// What the terminal writes back to the program, as the answer to a query
/// it made (where the cursor is, what the terminal is): handed to the pane,
/// which writes it to the program's PTY.
pub type Reply = Box<dyn FnMut(&[u8])>;

/// A color as 0x00RRGGBB.
pub type Rgb = u32;

fn rgb(c: GhosttyColorRgb) -> Rgb {
    (u32::from(c.r) << 16) | (u32::from(c.g) << 8) | u32::from(c.b)
}

fn to_ghostty(c: Rgb) -> GhosttyColorRgb {
    GhosttyColorRgb { r: (c >> 16) as u8, g: (c >> 8) as u8, b: c as u8 }
}

/// One cell as it is to be drawn: its text (empty for a blank or for the
/// second half of a wide character), colors resolved, and its attributes.
#[derive(Clone, Copy, Default)]
pub struct Cell {
    /// Its character, or NUL for none: a blank, or the second half of a
    /// wide one. Held as it is, not allocated, as it is read for every cell
    /// of every frame.
    pub ch: char,
    /// How a variation selector after it asks it to be drawn: TEXT
    /// (U+FE0E), EMOJI (U+FE0F), or 0 for neither.
    pub vs: u8,
    pub fg: Option<Rgb>,
    pub bg: Option<Rgb>,
    pub flags: u16,
    pub selected: bool,
}

impl Cell {
    pub fn underline(&self) -> bool {
        self.flags & UNDERLINE_MASK != 0
    }
}

pub struct Cursor {
    pub x: u16,
    pub y: u16,
    /// On screen and not hidden by the program.
    pub visible: bool,
    /// Bar, block, underline or hollow block, libghostty's numbering.
    pub style: u32,
    pub color: Option<Rgb>,
}

/// Event emitted by `Terminal::rows_smart`: either a vertical pixel scroll shift
/// (caller shifts pixels and pushes any screen-overlay rows to `invalidated`),
/// or a row whose cells must be painted.
pub enum RowEvent<'a> {
    Scroll(isize),
    Row { y: u16, cells: &'a [Cell], wraps: (bool, bool) },
}

/// Stable 128-bit identity of a terminal row across viewport scrolls.
pub type RowId = [u64; 2];

/// Per-pane row-identity and content cache enabling exact scroll-blitting
/// with reusable scratch buffers (zero heap allocations per scroll frame).
#[derive(Default)]
pub struct ScrollCache {
    valid: bool,
    dfg: Rgb,
    dbg: Rgb,
    palette_hash: u64,
    write_gen: u64,
    ids: Vec<RowId>,
    raw_hashes: Vec<u64>,
    style_hashes: Vec<u64>,
    sels: Vec<Option<(u16, u16)>>,
    wraps: Vec<(bool, bool)>,
    has_grapheme: Vec<bool>,
    // Reusable scratch vectors swapped into the primary buffers on scroll hit.
    cur_ids: Vec<RowId>,
    cur_raw_hashes: Vec<u64>,
    cur_style_hashes: Vec<u64>,
    cur_sels: Vec<Option<(u16, u16)>>,
    cur_wraps: Vec<(bool, bool)>,
    cur_has_grapheme: Vec<bool>,
    cur_has_style: Vec<bool>,
    reusable: Vec<bool>,
    invalidated: Vec<u16>,
}

pub struct Terminal {
    raw: GhosttyTerminal,
    render: GhosttyRenderState,
    rows: GhosttyRenderStateRowIterator,
    cells: GhosttyRenderStateRowCells,
    image_iter: GhosttyRenderStateImageIterator,
    encoder: GhosttyKeyEncoder,
    event: GhosttyKeyEvent,
    mouse_encoder: GhosttyMouseEncoder,
    mouse_event: GhosttyMouseEvent,
    /// Kept boxed so its address, handed to libghostty, holds still.
    hooks: Box<Hooks>,
    /// Bold text in the first eight colors drawn in their bright
    /// eight, as xterm and VS Code draw it.
    pub bold_bright: bool,
    /// Monotonic counter incremented on every VT write (0 change during pure viewport scroll).
    write_gen: u64,
    /// Per-page direct-mapped 64-entry style cache (keyed by Ghostty `page.serial`
    /// within a `RenderState` snapshot so styles are reused across all rows on a page!).
    scache: [StyleSlot; 64],
    scache_tag: u32,
}

#[derive(Clone, Copy)]
struct StyleSlot {
    tag: u32,
    sid: u16,
    flags: u16,
    fg: u32,
    bg: u32,
}

impl StyleSlot {
    const EMPTY: Self = Self { tag: 0, sid: 0, flags: 0, fg: u32::MAX, bg: u32::MAX };
}

/// What the terminal hands back through libghostty's callbacks: replies to
/// write to the program, and the shell's steps through each command.
pub struct Hooks {
    reply: Reply,
    events: Vec<ShellEvent>,
    /// Where the cursor was as each of the shell's marks came (the index
    /// of its event): a chunk of output can hold a mark and much after it.
    at: Vec<(usize, (u16, u64))>,
}

/// A step of a command, as the shell marks it (OSC 133).
#[derive(Clone, Debug, PartialEq)]
pub enum ShellEvent {
    Prompt,
    Input,
    /// The command started, with its line if the shell sent it.
    Output(String),
    /// It ended, with its exit status if the shell said.
    End(Option<i32>),
    /// The bell (BEL): a program asking to be looked at.
    Bell,
    /// A desktop notice the program asked for (OSC 9, OSC 777): its title
    /// and body.
    Notify(String, String),
    /// What the program says it is doing (OSC 7501, Rex's program status):
    /// 0 idle, 1 working, 2 done, 3 waiting on you, 4 failed, 5 cleared;
    /// one line saying what; and how far along, 0 to 100 (below 0: not said).
    Status(u32, String, i8),
}

unsafe extern "C" fn on_semantic_prompt(t: GhosttyTerminal, user: *mut c_void, ev: *const GhosttyTerminalSemanticPrompt) {
    if user.is_null() || ev.is_null() {
        return;
    }
    let ev = &*ev;
    let hooks = &mut *(user as *mut Hooks);
    let event = match ev.kind {
        GHOSTTY_SEMANTIC_PROMPT_PROMPT_START if ev.prompt_kind == GHOSTTY_SEMANTIC_PROMPT_PROMPT_PRIMARY => ShellEvent::Prompt,
        GHOSTTY_SEMANTIC_PROMPT_INPUT_START => ShellEvent::Input,
        GHOSTTY_SEMANTIC_PROMPT_OUTPUT_START => {
            let cmd = if ev.command.ptr.is_null() { String::new() } else { String::from_utf8_lossy(std::slice::from_raw_parts(ev.command.ptr, ev.command.len)).into_owned() };
            ShellEvent::Output(cmd)
        }
        GHOSTTY_SEMANTIC_PROMPT_COMMAND_END => ShellEvent::End(ev.has_exit_code.then_some(ev.exit_code)),
        _ => return,
    };
    let i = hooks.events.len();
    hooks.at.push((i, cursor_of(t)));
    hooks.events.push(event);
}


/// The cursor, counted from the top of the scrollback (as cursor_now), of
/// a terminal in the middle of its write: where a mark was.
unsafe fn cursor_of(t: GhosttyTerminal) -> (u16, u64) {
    let (mut x, mut y): (u16, u16) = (0, 0);
    let mut s = GhosttyTerminalScrollbar { total: 0, offset: 0, len: 0 };
    const KEYS: [GhosttyTerminalData; 3] = [
        GHOSTTY_TERMINAL_DATA_CURSOR_X,
        GHOSTTY_TERMINAL_DATA_CURSOR_Y,
        GHOSTTY_TERMINAL_DATA_SCROLLBAR,
    ];
    let mut vals: [*mut c_void; 3] = [
        &mut x as *mut u16 as *mut c_void,
        &mut y as *mut u16 as *mut c_void,
        &mut s as *mut _ as *mut c_void,
    ];
    ghostty_terminal_get_multi(t, 3, KEYS.as_ptr(), vals.as_mut_ptr(), null_mut());
    (x, s.total.saturating_sub(s.len) + y as u64)
}

unsafe fn ghostty_str(s: &GhosttyString) -> String {
    if s.ptr.is_null() || s.len == 0 {
        return String::new();
    }
    String::from_utf8_lossy(std::slice::from_raw_parts(s.ptr, s.len)).into_owned()
}

unsafe extern "C" fn on_bell(_t: GhosttyTerminal, user: *mut c_void) {
    if !user.is_null() {
        (*(user as *mut Hooks)).events.push(ShellEvent::Bell);
    }
}

unsafe extern "C" fn on_notification(_t: GhosttyTerminal, user: *mut c_void, n: *const GhosttyTerminalDesktopNotification) {
    if user.is_null() || n.is_null() {
        return;
    }
    let n = &*n;
    (*(user as *mut Hooks)).events.push(ShellEvent::Notify(ghostty_str(&n.title), ghostty_str(&n.body)));
}

unsafe extern "C" fn on_program_status(_t: GhosttyTerminal, user: *mut c_void, s: *const GhosttyTerminalProgramStatus) {
    if user.is_null() || s.is_null() {
        return;
    }
    let s = &*s;
    // Only the program's own record, not each of the parts it reports on.
    if s.id.len > 0 {
        return;
    }
    let state = match s.state {
        GHOSTTY_PROGRAM_STATUS_STATE_IDLE => 0,
        GHOSTTY_PROGRAM_STATUS_STATE_WORKING => 1,
        GHOSTTY_PROGRAM_STATUS_STATE_DONE => 2,
        GHOSTTY_PROGRAM_STATUS_STATE_BLOCKED => 3,
        GHOSTTY_PROGRAM_STATUS_STATE_ERROR => 4,
        _ => 5,
    };
    (*(user as *mut Hooks)).events.push(ShellEvent::Status(state, ghostty_str(&s.message), s.progress));
}
unsafe extern "C" fn on_write_pty(_t: GhosttyTerminal, user: *mut c_void, data: *const u8, len: usize) {
    if user.is_null() || data.is_null() {
        return;
    }
    let reply = &mut (*(user as *mut Hooks)).reply;
    reply(std::slice::from_raw_parts(data, len));
}

impl Terminal {
    pub fn new(cols: u16, rows: u16, scrollback: usize, theme: &Theme, reply: Reply) -> Terminal {
        unsafe {
            let mut raw = null_mut();
            assert_eq!(ghostty_terminal_new(null(), &mut raw, cols.max(1), rows.max(1)), GHOSTTY_SUCCESS, "libghostty: terminal_new");
            let mut render = null_mut();
            ghostty_render_state_new(null(), &mut render);
            let mut row_iter = null_mut();
            ghostty_render_state_row_iterator_new(null(), &mut row_iter);
            let mut cells = null_mut();
            ghostty_render_state_row_cells_new(null(), &mut cells);
            let mut image_iter = null_mut();
            ghostty_render_state_image_iterator_new(null(), &mut image_iter);
            let mut encoder = null_mut();
            ghostty_key_encoder_new(null(), &mut encoder);
            let mut event = null_mut();
            ghostty_key_event_new(null(), &mut event);
            let mut mouse_encoder = null_mut();
            ghostty_mouse_encoder_new(null(), &mut mouse_encoder);
            let mut mouse_event = null_mut();
            ghostty_mouse_event_new(null(), &mut mouse_event);
            let mut term = Terminal { raw, render, rows: row_iter, cells, image_iter, encoder, event, mouse_encoder, mouse_event, hooks: Box::new(Hooks { reply, events: Vec::new(), at: Vec::new() }), bold_bright: true, write_gen: 0, scache: [StyleSlot::EMPTY; 64], scache_tag: 0 };
            let user: *mut Hooks = &mut *term.hooks;
            ghostty_terminal_set(raw, GHOSTTY_TERMINAL_OPT_USERDATA, user as *const c_void);
            let sp: GhosttyTerminalSemanticPromptFn = Some(on_semantic_prompt);
            ghostty_terminal_set(raw, GHOSTTY_TERMINAL_OPT_SEMANTIC_PROMPT, sp.map_or(null(), |f| f as *const c_void));
            let f: GhosttyTerminalWritePtyFn = Some(on_write_pty);
            ghostty_terminal_set(raw, GHOSTTY_TERMINAL_OPT_WRITE_PTY, f.map_or(null(), |f| f as *const c_void));
            let bell: GhosttyTerminalBellFn = Some(on_bell);
            ghostty_terminal_set(raw, GHOSTTY_TERMINAL_OPT_BELL, bell.map_or(null(), |f| f as *const c_void));
            let note: GhosttyTerminalDesktopNotificationFn = Some(on_notification);
            ghostty_terminal_set(raw, GHOSTTY_TERMINAL_OPT_DESKTOP_NOTIFICATION, note.map_or(null(), |f| f as *const c_void));
            let status: GhosttyTerminalProgramStatusFn = Some(on_program_status);
            ghostty_terminal_set(raw, GHOSTTY_TERMINAL_OPT_PROGRAM_STATUS, status.map_or(null(), |f| f as *const c_void));
            ghostty_terminal_set(raw, GHOSTTY_TERMINAL_OPT_SCROLLBACK_MAX_LINES, &scrollback as *const usize as *const c_void);
            term.set_theme(theme);
            term
        }
    }

    /// The theme's colors: its ground, text and cursor, and its sixteen
    /// colors over the top of the usual 256.
    pub fn set_theme(&mut self, theme: &Theme) {
        unsafe {
            let (fg, bg, cursor) = (to_ghostty(theme.fg), to_ghostty(theme.bg), to_ghostty(theme.cursor));
            ghostty_terminal_set(self.raw, GHOSTTY_TERMINAL_OPT_COLOR_FOREGROUND, &fg as *const _ as *const c_void);
            ghostty_terminal_set(self.raw, GHOSTTY_TERMINAL_OPT_COLOR_BACKGROUND, &bg as *const _ as *const c_void);
            ghostty_terminal_set(self.raw, GHOSTTY_TERMINAL_OPT_COLOR_CURSOR, &cursor as *const _ as *const c_void);
            let mut palette = [GhosttyColorRgb { r: 0, g: 0, b: 0 }; 256];
            ghostty_terminal_get(self.raw, GHOSTTY_TERMINAL_DATA_COLOR_PALETTE_DEFAULT, palette.as_mut_ptr() as *mut c_void);
            for (i, c) in theme.ansi.iter().enumerate() {
                palette[i] = to_ghostty(*c);
            }
            ghostty_terminal_set(self.raw, GHOSTTY_TERMINAL_OPT_COLOR_PALETTE, palette.as_ptr() as *const c_void);
        }
    }

    /// What the program wrote, read in.
    pub fn write(&mut self, bytes: &[u8]) {
        self.write_gen = self.write_gen.wrapping_add(1);
        unsafe { ghostty_terminal_vt_write(self.raw, bytes.as_ptr(), bytes.len()) }
    }

    pub fn resize(&mut self, cols: u16, rows: u16, cell_w: u32, cell_h: u32) {
        unsafe {
            ghostty_terminal_resize(self.raw, cols.max(1), rows.max(1), cell_w, cell_h);
        }
    }

    /// Scrolls the view by `delta` rows, up when negative.
    pub fn scroll(&mut self, delta: isize) {
        let mut how = GhosttyTerminalScrollViewport { tag: GHOSTTY_TERMINAL_SCROLL_VIEWPORT_DELTA, value: unsafe { std::mem::zeroed() } };
        how.value.delta = delta;
        unsafe { ghostty_terminal_scroll_viewport(self.raw, how) };
    }

    /// Scrolls the view so that row `row` of the scrollback (as scrollbar
    /// counts them) is its first.
    pub fn scroll_to(&mut self, row: u64) {
        let mut how = GhosttyTerminalScrollViewport { tag: GHOSTTY_TERMINAL_SCROLL_VIEWPORT_ROW, value: unsafe { std::mem::zeroed() } };
        how.value.row = row as usize;
        unsafe { ghostty_terminal_scroll_viewport(self.raw, how) };
    }

    pub fn scroll_to_bottom(&mut self) {
        let how = GhosttyTerminalScrollViewport { tag: GHOSTTY_TERMINAL_SCROLL_VIEWPORT_BOTTOM, value: unsafe { std::mem::zeroed() } };
        unsafe { ghostty_terminal_scroll_viewport(self.raw, how) };
    }

    /// Whether the view is at the bottom, where the program writes.
    pub fn at_bottom(&self) -> bool {
        let mut active = true;
        unsafe { ghostty_terminal_get(self.raw, GHOSTTY_TERMINAL_DATA_VIEWPORT_ACTIVE, &mut active as *mut bool as *mut c_void) };
        active
    }

    /// Whether the program is on the alternate screen, as a pager or an
    /// editor is.
    pub fn alternate_screen(&self) -> bool {
        let mut screen: GhosttyTerminalScreen = 0;
        unsafe { ghostty_terminal_get(self.raw, GHOSTTY_TERMINAL_DATA_ACTIVE_SCREEN, &mut screen as *mut _ as *mut c_void) };
        screen != 0
    }

    fn string(&self, data: GhosttyTerminalData) -> String {
        let mut s = GhosttyString { ptr: null(), len: 0 };
        unsafe {
            if ghostty_terminal_get(self.raw, data, &mut s as *mut _ as *mut c_void) != GHOSTTY_SUCCESS || s.ptr.is_null() {
                return String::new();
            }
            String::from_utf8_lossy(std::slice::from_raw_parts(s.ptr, s.len)).into_owned()
        }
    }

    /// The title the program gave the window, if it gave one.
    pub fn title(&self) -> String {
        self.string(GHOSTTY_TERMINAL_DATA_TITLE)
    }

    /// The folder the program last reported (OSC 7's URI as sent, or a
    /// bare path); empty when none.
    pub fn pwd(&self) -> String {
        self.string(GHOSTTY_TERMINAL_DATA_PWD)
    }

    /// Clears the screen and the scrollback, the cursor to the top: Cmd-K.
    pub fn clear(&mut self) {
        self.write(b"\x1b[H\x1b[2J\x1b[3J");
    }

    /// A key, as the program expects to read it given the modes it has
    /// set (application cursor keys, the kitty keyboard protocol). Empty
    /// for a key that sends nothing.
    pub fn encode_key(&mut self, key: GhosttyKey, mods: u16, action: GhosttyKeyAction, text: &str, unshifted: u32) -> Vec<u8> {
        unsafe {
            ghostty_key_encoder_set_from_terminal(self.encoder, self.raw);
            ghostty_key_event_set_action(self.event, action);
            ghostty_key_event_set_key(self.event, key);
            ghostty_key_event_set_mods(self.event, mods);
            ghostty_key_event_set_unshifted_codepoint(self.event, unshifted);
            // Control characters are left out: the encoder works them out
            // from the key and the modifiers.
            let text = if text.bytes().any(|b| b < 0x20 || b == 0x7f) { "" } else { text };
            // Shift that made the key's text is spent on it: with the kitty
            // keyboard protocol on, Shift ; goes as ":", not CSI 59;2u
            // (nvim, which turns the protocol on, took that for <S-;>, and
            // :wq never began). Ctrl and Alt are never spent.
            let consumed = if text.is_empty() { 0 } else { mods & GHOSTTY_MODS_SHIFT as u16 };
            ghostty_key_event_set_consumed_mods(self.event, consumed);
            ghostty_key_event_set_utf8(self.event, GhosttyString { ptr: text.as_ptr(), len: text.len() });
            let mut buf = [0u8; 128];
            let mut n = 0usize;
            let r = ghostty_key_encoder_encode(self.encoder, self.event, buf.as_mut_ptr(), buf.len(), &mut n);
            // Clear the text before it goes out of scope.
            ghostty_key_event_set_utf8(self.event, GhosttyString { ptr: null(), len: 0 });
            if r == GHOSTTY_SUCCESS {
                buf[..n].to_vec()
            } else {
                Vec::new()
            }
        }
    }

    /// Text pasted, wrapped in bracketed paste when the program asked for
    /// it. Single-pass AVX2/raw-pointer byte copy with zero intermediate allocation.
    pub fn encode_paste(&self, text: &str) -> Vec<u8> {
        let bracketed = self.mode_on(2004);
        encode_paste_bytes(text.as_bytes(), bracketed)
    }

    /// Whether a DEC private mode is set (2004, bracketed paste).
    fn mode_on(&self, number: u16) -> bool {
        let mut q = GhosttyTerminalModeConfig { mode: number & 0x7fff, value: false };
        unsafe { ghostty_terminal_get(self.raw, GHOSTTY_TERMINAL_DATA_MODE, &mut q as *mut _ as *mut c_void) == GHOSTTY_SUCCESS && q.value }
    }

    /// Brings the snapshot to be drawn up to date. Returns 0 when nothing
    /// changed, 1 when some rows did, 2 when all of it should be drawn.
    pub fn update(&mut self) -> u32 {
        unsafe {
            ghostty_render_state_update(self.render, self.raw);
            let mut dirty: GhosttyRenderStateDirty = 0;
            ghostty_render_state_get(self.render, GHOSTTY_RENDER_STATE_DATA_DIRTY, &mut dirty as *mut _ as *mut c_void);
            dirty
        }
    }

    pub fn colors(&self) -> (Rgb, Rgb) {
        unsafe {
            let mut fg = GhosttyColorRgb { r: 0, g: 0, b: 0 };
            let mut bg = GhosttyColorRgb { r: 0, g: 0, b: 0 };
            const KEYS: [GhosttyRenderStateData; 2] = [
                GHOSTTY_RENDER_STATE_DATA_COLOR_FOREGROUND,
                GHOSTTY_RENDER_STATE_DATA_COLOR_BACKGROUND,
            ];
            let mut vals: [*mut c_void; 2] = [
                &mut fg as *mut _ as *mut c_void,
                &mut bg as *mut _ as *mut c_void,
            ];
            ghostty_render_state_get_multi(self.render, 2, KEYS.as_ptr(), vals.as_mut_ptr(), null_mut());
            (rgb(fg), rgb(bg))
        }
    }

    pub fn cursor(&self) -> Cursor {
        unsafe {
            let mut c: GhosttyRenderStateCursor = std::mem::zeroed();
            c.size = std::mem::size_of::<GhosttyRenderStateCursor>();
            let mut cur_rgb = GhosttyColorRgb { r: 0, g: 0, b: 0 };
            let mut cur_has = false;
            const KEYS: [GhosttyRenderStateData; 3] = [
                GHOSTTY_RENDER_STATE_DATA_CURSOR,
                GHOSTTY_RENDER_STATE_DATA_COLOR_CURSOR_HAS_VALUE,
                GHOSTTY_RENDER_STATE_DATA_COLOR_CURSOR,
            ];
            let mut vals: [*mut c_void; 3] = [
                &mut c as *mut _ as *mut c_void,
                &mut cur_has as *mut bool as *mut c_void,
                &mut cur_rgb as *mut _ as *mut c_void,
            ];
            ghostty_render_state_get_multi(self.render, 3, KEYS.as_ptr(), vals.as_mut_ptr(), null_mut());
            Cursor {
                x: c.viewport_x,
                y: c.viewport_y,
                visible: c.visible && c.viewport_has_value,
                style: c.visual_style,
                color: cur_has.then(|| rgb(cur_rgb)),
            }
        }
    }

    /// Calls `draw` with each row to be drawn: every row when `all`, else
    /// the rows that changed and `extra` (where the cursor was and is).
    /// The cells are filled into `row`, which is reused.
    /// Each row to draw (all, the dirty ones, or those in `extra`): its
    /// number, its cells, and whether it wraps onto the next row and goes on
    /// from the one before (one line the terminal wrapped).
    #[cfg(test)]
    pub fn rows(&mut self, all: bool, extra: &[u16], row: &mut Vec<Cell>, mut draw: impl FnMut(u16, &[Cell], (bool, bool))) {
        let mut dummy = ScrollCache::default();
        self.rows_smart(all, false, 0, extra, &mut dummy, row, |ev, _| {
            if let RowEvent::Row { y, cells, wraps } = ev {
                draw(y, cells, wraps);
            }
        });
    }

    /// Smart row extractor: uses direct `GHOSTTY_RENDER_STATE_ROW_DATA_CELLS_RAW`
    /// bitfield decoding with style-run caching, and when `can_scroll` is true
    /// on a full-dirty scroll frame (`dirty == 2`), detects row-ID shifts across
    /// updates so the caller can shift already-rendered pixels and only paint
    /// newly exposed / modified rows.
    #[allow(clippy::too_many_arguments)]
    pub fn rows_smart(
        &mut self,
        all: bool,
        can_scroll: bool,
        dirty_state: u32,
        extra: &[u16],
        cache: &mut ScrollCache,
        row: &mut Vec<Cell>,
        mut on_event: impl FnMut(RowEvent<'_>, &mut Vec<u16>),
    ) {
        unsafe {
            let mut colors: GhosttyRenderStateColors = std::mem::zeroed();
            colors.size = std::mem::size_of::<GhosttyRenderStateColors>();
            ghostty_render_state_get(self.render, GHOSTTY_RENDER_STATE_DATA_COLORS, &mut colors as *mut _ as *mut c_void);
            let palette = &colors.palette;
            let dfg = rgb(colors.foreground);
            let dbg = rgb(colors.background);
            let pal_hash = if can_scroll { hash_palette_raw(palette) } else { 0 };
            let bold_bright = self.bold_bright;
            let mut codepoints = [0u32; 16];

            let mut dummy_sel: GhosttySelection = std::mem::zeroed();
            let has_any_sel = ghostty_terminal_get(self.raw, GHOSTTY_TERMINAL_DATA_SELECTION, &mut dummy_sel as *mut _ as *mut c_void) == GHOSTTY_SUCCESS;

            // Fast scroll-blit path: only on full-dirty scroll frames when caller
            // permits scrolling and colors/palette are unchanged.
            if can_scroll && !all && dirty_state == 2 && cache.valid && cache.dfg == dfg && cache.dbg == dbg && cache.palette_hash == pal_hash && !cache.ids.is_empty() {
                ghostty_render_state_get(self.render, GHOSTTY_RENDER_STATE_DATA_ROW_ITERATOR, &mut self.rows as *mut _ as *mut c_void);
                let prev_n = cache.ids.len();
                cache.cur_ids.clear();
                cache.cur_raw_hashes.clear();
                cache.cur_sels.clear();
                cache.cur_wraps.clear();
                cache.cur_has_grapheme.clear();
                cache.cur_has_style.clear();

                while ghostty_render_state_row_iterator_next(self.rows) {
                    let mut rid = GhosttyRenderStateRowId { bits: [0, 0] };
                    let mut view = GhosttyCellsView { ptr: null(), len: 0 };
                    let mut raw_row: GhosttyRow = 0;
                    const KEYS: [GhosttyRenderStateRowData; 3] = [
                        GHOSTTY_RENDER_STATE_ROW_DATA_ID,
                        GHOSTTY_RENDER_STATE_ROW_DATA_CELLS_RAW,
                        GHOSTTY_RENDER_STATE_ROW_DATA_RAW,
                    ];
                    let mut vals: [*mut c_void; 3] = [
                        &mut rid as *mut _ as *mut c_void,
                        &mut view as *mut _ as *mut c_void,
                        &mut raw_row as *mut _ as *mut c_void,
                    ];
                    ghostty_render_state_row_get_multi(self.rows, 3, KEYS.as_ptr(), vals.as_mut_ptr(), null_mut());
                    // Direct packed-u64 bitfield decode of Ghostty `Row` (page.zig:2208):
                    // bits 0..32 = cells offset, bit 32 = wrap, bit 33 = wrap_continuation.
                    // Eliminates 2x FFI calls per row (120 calls/frame).
                    let wraps = (raw_row & (1u64 << 32)) != 0;
                    let goes_on = (raw_row & (1u64 << 33)) != 0;
                    let sel = if has_any_sel {
                        let mut rsel = GhosttyRenderStateRowSelection { size: std::mem::size_of::<GhosttyRenderStateRowSelection>(), start_x: 0, end_x: 0 };
                        (ghostty_render_state_row_get(self.rows, GHOSTTY_RENDER_STATE_ROW_DATA_SELECTION, &mut rsel as *mut _ as *mut c_void) == GHOSTTY_SUCCESS)
                            .then_some((rsel.start_x, rsel.end_x))
                    } else {
                        None
                    };
                    let raw_slice = if !view.ptr.is_null() && view.len > 0 { std::slice::from_raw_parts(view.ptr, view.len) } else { &[] };
                    let (rhash, has_g, has_s) = hash_raw_cells(raw_slice);
                    cache.cur_ids.push(rid.bits);
                    cache.cur_raw_hashes.push(rhash);
                    cache.cur_sels.push(sel);
                    cache.cur_wraps.push((wraps, goes_on));
                    cache.cur_has_grapheme.push(has_g);
                    cache.cur_has_style.push(has_s);
                }

                let nrows = cache.cur_ids.len();
                if nrows == prev_n && nrows >= 4 {
                    // Find uniform scroll delta (positive = content moved UP, negative = content moved DOWN).
                    let mut delta: isize = 0;
                    // Check scroll UP: cur_ids[0] == prev_ids[d]
                    for d in 1..nrows {
                        if cache.cur_ids[0] == cache.ids[d] {
                            delta = d as isize;
                            break;
                        }
                    }
                    // Check scroll DOWN: cur_ids[d] == prev_ids[0]
                    if delta == 0 {
                        for d in 1..nrows {
                            if cache.cur_ids[d] == cache.ids[0] {
                                delta = -(d as isize);
                                break;
                            }
                        }
                    }
                    if delta != 0 && (delta.unsigned_abs()) < nrows {
                        let writes_changed = self.write_gen != cache.write_gen;
                        cache.reusable.clear();
                        cache.reusable.resize(nrows, false);
                        let mut reusable_count = 0usize;
                        let mut any_styled_reusable = false;
                        for new_y in 0..nrows {
                            let old_yi = new_y as isize + delta;
                            if old_yi < 0 || old_yi >= nrows as isize {
                                continue;
                            }
                            let old_y = old_yi as usize;
                            if cache.cur_ids[new_y] == cache.ids[old_y]
                                && cache.cur_raw_hashes[new_y] == cache.raw_hashes[old_y]
                                && cache.cur_sels[new_y] == cache.sels[old_y]
                                && cache.cur_wraps[new_y] == cache.wraps[old_y]
                                && !cache.cur_has_grapheme[new_y]
                                && !cache.has_grapheme[old_y]
                            {
                                cache.reusable[new_y] = true;
                                reusable_count += 1;
                                any_styled_reusable |= cache.cur_has_style[new_y];
                            }
                        }

                        // Worth scroll-blitting if at least 1/3 of the rows (and >= 2) are preserved.
                        if reusable_count >= 2 && reusable_count * 3 >= nrows {
                            cache.cur_style_hashes.clear();
                            cache.cur_style_hashes.resize(nrows, 0);
                            let mut cur_page_serial: u64 = u64::MAX;
                            let mut page_tag: u32 = 0;
                            // If VT writes occurred since last frame, verify style hashes on styled reusable rows
                            // to guard against theoretical style_id ABA reuse within a page.
                            if writes_changed && any_styled_reusable {
                                ghostty_render_state_get(self.render, GHOSTTY_RENDER_STATE_DATA_ROW_ITERATOR, &mut self.rows as *mut _ as *mut c_void);
                                let mut y = 0usize;
                                while ghostty_render_state_row_iterator_next(self.rows) {
                                    if cache.reusable[y] {
                                        let old_y = (y as isize + delta) as usize;
                                        if cache.cur_has_style[y] {
                                            let pser = cache.cur_ids[y][0];
                                            if pser != cur_page_serial || page_tag == 0 {
                                                cur_page_serial = pser;
                                                page_tag = self.next_scache_tag();
                                            }
                                            let mut view = GhosttyCellsView { ptr: null(), len: 0 };
                                            ghostty_render_state_row_get(self.rows, GHOSTTY_RENDER_STATE_ROW_DATA_CELLS_RAW, &mut view as *mut _ as *mut c_void);
                                            let raw_slice = if !view.ptr.is_null() && view.len > 0 { std::slice::from_raw_parts(view.ptr, view.len) } else { &[] };
                                            let sh = self.compute_style_hash(raw_slice, palette, bold_bright, page_tag);
                                            cache.cur_style_hashes[y] = sh;
                                            if sh != cache.style_hashes[old_y] {
                                                cache.reusable[y] = false;
                                                reusable_count -= 1;
                                            }
                                        } else {
                                            cache.cur_style_hashes[y] = cache.style_hashes[old_y];
                                        }
                                    }
                                    y += 1;
                                }
                            } else {
                                for new_y in 0..nrows {
                                    if cache.reusable[new_y] {
                                        cache.cur_style_hashes[new_y] = cache.style_hashes[(new_y as isize + delta) as usize];
                                    }
                                }
                            }

                            if reusable_count >= 2 && reusable_count * 3 >= nrows {
                                // Shift pixels & cached line chars in caller, and collect rows that
                                // had screen-space overlays (old cursor, scrollbar, bottom corners).
                                cache.invalidated.clear();
                                on_event(RowEvent::Scroll(delta), &mut cache.invalidated);
                                for &iy in &cache.invalidated {
                                    if (iy as usize) < nrows {
                                        cache.reusable[iy as usize] = false;
                                    }
                                }
                                for &ey in extra {
                                    if (ey as usize) < nrows {
                                        cache.reusable[ey as usize] = false;
                                    }
                                }
                                // If any non-reusable row wraps into or continues from a reusable neighbor,
                                // mark the neighbor non-reusable too so wrapped color marks stay exact.
                                for y in 0..nrows {
                                    if !cache.reusable[y] {
                                        if cache.cur_wraps[y].0 && y + 1 < nrows {
                                            cache.reusable[y + 1] = false;
                                        }
                                        if cache.cur_wraps[y].1 && y > 0 {
                                            cache.reusable[y - 1] = false;
                                        }
                                    }
                                }

                                // Pass 2: decode and draw ONLY the non-reusable rows!
                                ghostty_render_state_get(self.render, GHOSTTY_RENDER_STATE_DATA_ROW_ITERATOR, &mut self.rows as *mut _ as *mut c_void);
                                let mut y: u16 = 0;
                                cache.invalidated.clear();
                                while ghostty_render_state_row_iterator_next(self.rows) {
                                    let yi = y as usize;
                                    if !cache.reusable[yi] {
                                        let pser = cache.cur_ids[yi][0];
                                        if pser != cur_page_serial || page_tag == 0 {
                                            cur_page_serial = pser;
                                            page_tag = self.next_scache_tag();
                                        }
                                        let mut view = GhosttyCellsView { ptr: null(), len: 0 };
                                        ghostty_render_state_row_get(self.rows, GHOSTTY_RENDER_STATE_ROW_DATA_CELLS_RAW, &mut view as *mut _ as *mut c_void);
                                        let raw_slice = if !view.ptr.is_null() && view.len > 0 { std::slice::from_raw_parts(view.ptr, view.len) } else { &[] };
                                        let sh = self.decode_raw_row(raw_slice, cache.cur_sels[yi], palette, bold_bright, page_tag, &mut codepoints, row);
                                        cache.cur_style_hashes[yi] = sh;
                                        on_event(RowEvent::Row { y, cells: row, wraps: cache.cur_wraps[yi] }, &mut cache.invalidated);
                                    }
                                    y += 1;
                                }

                                std::mem::swap(&mut cache.ids, &mut cache.cur_ids);
                                std::mem::swap(&mut cache.raw_hashes, &mut cache.cur_raw_hashes);
                                std::mem::swap(&mut cache.style_hashes, &mut cache.cur_style_hashes);
                                std::mem::swap(&mut cache.sels, &mut cache.cur_sels);
                                std::mem::swap(&mut cache.wraps, &mut cache.cur_wraps);
                                std::mem::swap(&mut cache.has_grapheme, &mut cache.cur_has_grapheme);
                                cache.dfg = dfg;
                                cache.dbg = dbg;
                                cache.palette_hash = pal_hash;
                                cache.write_gen = self.write_gen;
                                cache.valid = true;
                                ghostty_render_state_clean(self.render);
                                return;
                            }
                        }
                    }
                }
            }

            // Standard path (fast raw-cell decoding + populate scroll cache).
            ghostty_render_state_get(self.render, GHOSTTY_RENDER_STATE_DATA_ROW_ITERATOR, &mut self.rows as *mut _ as *mut c_void);
            let mut y: u16 = 0;
            let update_all_cache = all || dirty_state == 2 || !cache.valid || cache.dfg != dfg || cache.dbg != dbg || cache.palette_hash != pal_hash;
            if update_all_cache {
                cache.ids.clear();
                cache.raw_hashes.clear();
                cache.style_hashes.clear();
                cache.sels.clear();
                cache.wraps.clear();
                cache.has_grapheme.clear();
            }
            cache.invalidated.clear();
            let mut cur_page_serial: u64 = u64::MAX;
            let mut page_tag: u32 = 0;
            while ghostty_render_state_row_iterator_next(self.rows) {
                let mut dirty = false;
                if !all && dirty_state != 2 {
                    ghostty_render_state_row_get(self.rows, GHOSTTY_RENDER_STATE_ROW_DATA_DIRTY, &mut dirty as *mut bool as *mut c_void);
                }
                let need = all || dirty_state == 2 || dirty || extra.contains(&y);
                if need || update_all_cache {
                    let mut rid = GhosttyRenderStateRowId { bits: [0, 0] };
                    let mut view = GhosttyCellsView { ptr: null(), len: 0 };
                    let mut raw_row: GhosttyRow = 0;
                    const KEYS: [GhosttyRenderStateRowData; 3] = [
                        GHOSTTY_RENDER_STATE_ROW_DATA_ID,
                        GHOSTTY_RENDER_STATE_ROW_DATA_CELLS_RAW,
                        GHOSTTY_RENDER_STATE_ROW_DATA_RAW,
                    ];
                    let mut vals: [*mut c_void; 3] = [
                        &mut rid as *mut _ as *mut c_void,
                        &mut view as *mut _ as *mut c_void,
                        &mut raw_row as *mut _ as *mut c_void,
                    ];
                    ghostty_render_state_row_get_multi(self.rows, 3, KEYS.as_ptr(), vals.as_mut_ptr(), null_mut());
                    // Direct packed-u64 bitfield decode of Ghostty `Row` (page.zig:2208):
                    // bits 0..32 = cells offset, bit 32 = wrap, bit 33 = wrap_continuation.
                    // Eliminates 2x FFI calls per row (120 calls/frame).
                    let wraps = (raw_row & (1u64 << 32)) != 0;
                    let goes_on = (raw_row & (1u64 << 33)) != 0;
                    let sel_range = if has_any_sel {
                        let mut rsel = GhosttyRenderStateRowSelection { size: std::mem::size_of::<GhosttyRenderStateRowSelection>(), start_x: 0, end_x: 0 };
                        (ghostty_render_state_row_get(self.rows, GHOSTTY_RENDER_STATE_ROW_DATA_SELECTION, &mut rsel as *mut _ as *mut c_void) == GHOSTTY_SUCCESS)
                            .then_some((rsel.start_x, rsel.end_x))
                    } else {
                        None
                    };
                    let raw_slice = if !view.ptr.is_null() && view.len > 0 { std::slice::from_raw_parts(view.ptr, view.len) } else { &[] };
                    let (rhash, has_g, _) = if can_scroll { hash_raw_cells(raw_slice) } else { (0, false, false) };
                    let sh = if need {
                        if rid.bits[0] != cur_page_serial || page_tag == 0 {
                            cur_page_serial = rid.bits[0];
                            page_tag = self.next_scache_tag();
                        }
                        let sh = self.decode_raw_row(raw_slice, sel_range, palette, bold_bright, page_tag, &mut codepoints, row);
                        on_event(RowEvent::Row { y, cells: row, wraps: (wraps, goes_on) }, &mut cache.invalidated);
                        sh
                    } else {
                        0
                    };
                    if can_scroll {
                        let yi = y as usize;
                        if update_all_cache {
                            cache.ids.push(rid.bits);
                            cache.raw_hashes.push(rhash);
                            cache.style_hashes.push(sh);
                            cache.sels.push(sel_range);
                            cache.wraps.push((wraps, goes_on));
                            cache.has_grapheme.push(has_g);
                        } else if yi < cache.ids.len() {
                            cache.ids[yi] = rid.bits;
                            cache.raw_hashes[yi] = rhash;
                            cache.style_hashes[yi] = sh;
                            cache.sels[yi] = sel_range;
                            cache.wraps[yi] = (wraps, goes_on);
                            cache.has_grapheme[yi] = has_g;
                        }
                    }
                }
                y += 1;
            }
            if can_scroll && (update_all_cache || cache.ids.len() == y as usize) {
                cache.dfg = dfg;
                cache.dbg = dbg;
                cache.palette_hash = pal_hash;
                cache.write_gen = self.write_gen;
                cache.valid = true;
            } else if !can_scroll {
                cache.valid = false;
            }
            ghostty_render_state_clean(self.render);
        }
    }

    #[inline]
    fn next_scache_tag(&mut self) -> u32 {
        self.scache_tag = self.scache_tag.wrapping_add(1);
        if self.scache_tag == 0 {
            self.scache = [StyleSlot::EMPTY; 64];
            self.scache_tag = 1;
        }
        self.scache_tag
    }

    /// Computes a hash of resolved styles across style_id transitions in a raw row,
    /// using the terminal's page-scoped 64-entry direct-mapped style cache to avoid
    /// repeated FFI calls across tokens and rows sharing the same Ghostty page.
    unsafe fn compute_style_hash(&mut self, raw_slice: &[u64], palette: &[GhosttyColorRgb; 256], bold_bright: bool, page_tag: u32) -> u64 {
        let mut h: u64 = 0xcbf29ce484222325;
        let mut bound = false;
        let mut last_sid: u16 = 0;
        for (col, &raw) in raw_slice.iter().enumerate() {
            let sid = ((raw >> 26) & 0xFFFF) as u16;
            if sid != 0 && sid != last_sid {
                let slot = (sid as usize) & 63;
                let entry = self.scache[slot];
                let (flags, fg, bg) = if entry.tag == page_tag && entry.sid == sid {
                    (entry.flags, (entry.fg != u32::MAX).then_some(entry.fg), (entry.bg != u32::MAX).then_some(entry.bg))
                } else {
                    if !bound {
                        ghostty_render_state_row_get(self.rows, GHOSTTY_RENDER_STATE_ROW_DATA_CELLS, &mut self.cells as *mut _ as *mut c_void);
                        bound = true;
                    }
                    ghostty_render_state_row_cells_select(self.cells, col as u16);
                    let mut style: GhosttyStyle = std::mem::zeroed();
                    ghostty_render_state_row_cells_get(self.cells, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_STYLE, &mut style as *mut _ as *mut c_void);
                    let resolved = resolve_style(&style, palette, bold_bright);
                    self.scache[slot] = StyleSlot {
                        tag: page_tag,
                        sid,
                        flags: resolved.0,
                        fg: resolved.1.unwrap_or(u32::MAX),
                        bg: resolved.2.unwrap_or(u32::MAX),
                    };
                    resolved
                };
                h = mix_style_hash(h, sid, flags, fg, bg);
                last_sid = sid;
            }
        }
        h
    }

    /// Decodes a row's raw `u64` packed Ghostty cells directly into `row`, making
    /// FFI calls only on uncached style_id transitions and multi-codepoint graphemes.
    /// Returns the row's style transition hash for scroll-cache verification.
    #[allow(clippy::too_many_arguments)]
    unsafe fn decode_raw_row(
        &mut self,
        raw_slice: &[u64],
        sel_range: Option<(u16, u16)>,
        palette: &[GhosttyColorRgb; 256],
        bold_bright: bool,
        page_tag: u32,
        codepoints: &mut [u32; 16],
        row: &mut Vec<Cell>,
    ) -> u64 {
        const PLAIN_MASK: u64 = (0xFFFF_u64 << 26) | 0x3;
        let len = raw_slice.len();
        row.clear();
        row.reserve(len);
        let out_ptr = row.as_mut_ptr();
        let mut bound = false;
        let mut selected_col: u32 = u32::MAX;
        let mut cached_sid: u16 = 0;
        let mut cached_flags: u16 = 0;
        let mut cached_fg: Option<Rgb> = None;
        let mut cached_bg: Option<Rgb> = None;
        let mut style_hash: u64 = 0xcbf29ce484222325;

        const EMPTY_CELL: Cell = Cell { ch: '\0', vs: 0, fg: None, bg: None, flags: 0, selected: false };
        let mut col = 0usize;
        while col < len {
            if col + 4 <= len {
                let r0 = *raw_slice.get_unchecked(col);
                let r1 = *raw_slice.get_unchecked(col + 1);
                let r2 = *raw_slice.get_unchecked(col + 2);
                let r3 = *raw_slice.get_unchecked(col + 3);
                let any = r0 | r1 | r2 | r3;
                if any == 0 {
                    *out_ptr.add(col) = EMPTY_CELL;
                    *out_ptr.add(col + 1) = EMPTY_CELL;
                    *out_ptr.add(col + 2) = EMPTY_CELL;
                    *out_ptr.add(col + 3) = EMPTY_CELL;
                    col += 4;
                    continue;
                }
                if (any & PLAIN_MASK) == 0 {
                    let cp0 = ((r0 >> 2) & 0x1F_FFFF) as u32;
                    let cp1 = ((r1 >> 2) & 0x1F_FFFF) as u32;
                    let cp2 = ((r2 >> 2) & 0x1F_FFFF) as u32;
                    let cp3 = ((r3 >> 2) & 0x1F_FFFF) as u32;
                    let c0 = if cp0 < 0xD800 { char::from_u32_unchecked(cp0) } else { char::from_u32(cp0).unwrap_or('\0') };
                    let c1 = if cp1 < 0xD800 { char::from_u32_unchecked(cp1) } else { char::from_u32(cp1).unwrap_or('\0') };
                    let c2 = if cp2 < 0xD800 { char::from_u32_unchecked(cp2) } else { char::from_u32(cp2).unwrap_or('\0') };
                    let c3 = if cp3 < 0xD800 { char::from_u32_unchecked(cp3) } else { char::from_u32(cp3).unwrap_or('\0') };
                    *out_ptr.add(col) = Cell { ch: c0, ..EMPTY_CELL };
                    *out_ptr.add(col + 1) = Cell { ch: c1, ..EMPTY_CELL };
                    *out_ptr.add(col + 2) = Cell { ch: c2, ..EMPTY_CELL };
                    *out_ptr.add(col + 3) = Cell { ch: c3, ..EMPTY_CELL };
                    col += 4;
                    continue;
                }
            }
            let raw = *raw_slice.get_unchecked(col);
            if (raw & PLAIN_MASK) == 0 {
                let cp = ((raw >> 2) & 0x1F_FFFF) as u32;
                let ch = if cp < 0xD800 { char::from_u32_unchecked(cp) } else { char::from_u32(cp).unwrap_or('\0') };
                *out_ptr.add(col) = Cell { ch, ..EMPTY_CELL };
                col += 1;
                continue;
            }
            let tag = (raw & 0x3) as u32;
            let sid = ((raw >> 26) & 0xFFFF) as u16;
            if tag == 0 && sid == cached_sid {
                let cp = ((raw >> 2) & 0x1F_FFFF) as u32;
                let ch = if cp < 0xD800 { char::from_u32_unchecked(cp) } else { char::from_u32(cp).unwrap_or('\0') };
                *out_ptr.add(col) = Cell { ch, vs: 0, fg: cached_fg, bg: cached_bg, flags: cached_flags, selected: false };
                col += 1;
                continue;
            }
            let mut ch = '\0';
            let mut vs = 0u8;
            let mut bg = None;
            if tag == 0 {
                let cp = ((raw >> 2) & 0x1F_FFFF) as u32;
                ch = if cp < 0xD800 { char::from_u32_unchecked(cp) } else { char::from_u32(cp).unwrap_or('\0') };
            } else if tag == 2 {
                bg = Some(rgb(palette[((raw >> 2) & 0xFF) as usize]));
            } else if tag == 3 {
                let r = ((raw >> 2) & 0xFF) as u32;
                let g = ((raw >> 10) & 0xFF) as u32;
                let b = ((raw >> 18) & 0xFF) as u32;
                bg = Some((r << 16) | (g << 8) | b);
            } else {
                // ContentTag::codepoint_grapheme (1)
                if !bound {
                    ghostty_render_state_row_get(self.rows, GHOSTTY_RENDER_STATE_ROW_DATA_CELLS, &mut self.cells as *mut _ as *mut c_void);
                    bound = true;
                }
                ghostty_render_state_row_cells_select(self.cells, col as u16);
                selected_col = col as u32;
                let mut buf = GhosttyCodepointBuffer { ptr: codepoints.as_mut_ptr(), cap: codepoints.len(), len: 0 };
                ghostty_render_state_row_cells_get(self.cells, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_GRAPHEMES_BUF, &mut buf as *mut _ as *mut c_void);
                if buf.len > 0 {
                    let n = buf.len.min(buf.cap);
                    ch = char::from_u32(codepoints[0]).unwrap_or('\0');
                    if n > 1 {
                        let rest = &codepoints[1..n];
                        vs = if rest.contains(&0xFE0F) { EMOJI } else if rest.contains(&0xFE0E) { TEXT } else { 0 };
                    }
                }
            }
            let (flags, fg) = if sid != 0 {
                if sid != cached_sid {
                    let slot = (sid as usize) & 63;
                    let entry = self.scache[slot];
                    let (f, fg_c, bg_c) = if entry.tag == page_tag && entry.sid == sid {
                        (entry.flags, (entry.fg != u32::MAX).then_some(entry.fg), (entry.bg != u32::MAX).then_some(entry.bg))
                    } else {
                        if !bound {
                            ghostty_render_state_row_get(self.rows, GHOSTTY_RENDER_STATE_ROW_DATA_CELLS, &mut self.cells as *mut _ as *mut c_void);
                            bound = true;
                        }
                        if selected_col != col as u32 {
                            ghostty_render_state_row_cells_select(self.cells, col as u16);
                            selected_col = col as u32;
                        }
                        let mut style: GhosttyStyle = std::mem::zeroed();
                        ghostty_render_state_row_cells_get(self.cells, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_STYLE, &mut style as *mut _ as *mut c_void);
                        let resolved = resolve_style(&style, palette, bold_bright);
                        self.scache[slot] = StyleSlot {
                            tag: page_tag,
                            sid,
                            flags: resolved.0,
                            fg: resolved.1.unwrap_or(u32::MAX),
                            bg: resolved.2.unwrap_or(u32::MAX),
                        };
                        resolved
                    };
                    cached_sid = sid;
                    cached_flags = f;
                    cached_fg = fg_c;
                    cached_bg = bg_c;
                    style_hash = mix_style_hash(style_hash, sid, f, fg_c, bg_c);
                }
                if cached_bg.is_some() {
                    bg = cached_bg;
                }
                (cached_flags, cached_fg)
            } else {
                (0, None)
            };
            *out_ptr.add(col) = Cell { ch, vs, fg, bg, flags, selected: false };
            col += 1;
        }
        row.set_len(len);
        if let Some((sx, ex)) = sel_range {
            let s = (sx as usize).min(len);
            let e = (ex as usize + 1).min(len);
            for cell in &mut row[s..e] {
                cell.selected = true;
            }
        }
        style_hash
    }

    /// A cell by its row in the scrollback and screen together.
    fn screen_ref(&self, at: (u16, u64)) -> Option<GhosttyGridRef> {
        unsafe {
            let mut r: GhosttyGridRef = std::mem::zeroed();
            (ghostty_terminal_grid_ref(self.raw, screen_point(at), &mut r) == GHOSTTY_SUCCESS).then_some(r)
        }
    }

    fn grid_ref(&self, x: u16, y: u16) -> Option<GhosttyGridRef> {
        unsafe {
            let point = GhosttyPoint { tag: GHOSTTY_POINT_TAG_VIEWPORT, value: GhosttyPointValue { coordinate: GhosttyPointCoordinate { x, y: u32::from(y) } } };
            let mut r: GhosttyGridRef = std::mem::zeroed();
            (ghostty_terminal_grid_ref(self.raw, point, &mut r) == GHOSTTY_SUCCESS).then_some(r)
        }
    }

    /// The hyperlink a program put on a cell of the view (OSC 8: "Click here",
    /// its URL hidden), if it has one.
    pub fn hyperlink(&self, at: (u16, u64)) -> Option<String> {
        let r = self.screen_ref(at)?;
        unsafe {
            let mut len = 0usize;
            let rc = ghostty_grid_ref_hyperlink_uri(&r, std::ptr::null_mut(), 0, &mut len);
            if len == 0 || (rc != GHOSTTY_OUT_OF_SPACE && rc != GHOSTTY_SUCCESS) {
                return None;
            }
            let mut buf = vec![0u8; len];
            if ghostty_grid_ref_hyperlink_uri(&r, buf.as_mut_ptr(), len, &mut len) != GHOSTTY_SUCCESS {
                return None;
            }
            buf.truncate(len);
            String::from_utf8(buf).ok().filter(|s| !s.is_empty())
        }
    }

    /// Selects from one cell of the view to another, both included.
    pub fn select(&mut self, from: (u16, u16), to: (u16, u16)) {
        let (Some(start), Some(end)) = (self.grid_ref(from.0, from.1), self.grid_ref(to.0, to.1)) else { return };
        let sel = GhosttySelection { start, end, rectangle: false };
        unsafe { ghostty_terminal_set(self.raw, GHOSTTY_TERMINAL_OPT_SELECTION, &sel as *const _ as *const c_void) };
    }

    /// Selects the word under a cell, as a double click does.
    pub fn select_word(&mut self, at: (u16, u64)) {
        let Some(r) = self.screen_ref(at) else { return };
        unsafe {
            let mut opts: GhosttyTerminalSelectWordOptions = std::mem::zeroed();
            opts.size = std::mem::size_of::<GhosttyTerminalSelectWordOptions>();
            opts.ref_ = r;
            let mut sel: GhosttySelection = std::mem::zeroed();
            if ghostty_terminal_select_word(self.raw, &opts, &mut sel) == GHOSTTY_SUCCESS {
                ghostty_terminal_set(self.raw, GHOSTTY_TERMINAL_OPT_SELECTION, &sel as *const _ as *const c_void);
            }
        }
    }

    /// Selects the line under a cell, wrapped rows and all, as a triple
    /// click does; blanks at either end are left out.
    pub fn select_line(&mut self, at: (u16, u64)) {
        let Some(r) = self.screen_ref(at) else { return };
        const BLANK: [u32; 2] = [' ' as u32, '\t' as u32];
        unsafe {
            let mut opts: GhosttyTerminalSelectLineOptions = std::mem::zeroed();
            opts.size = std::mem::size_of::<GhosttyTerminalSelectLineOptions>();
            opts.ref_ = r;
            opts.whitespace = BLANK.as_ptr();
            opts.whitespace_len = BLANK.len();
            let mut sel: GhosttySelection = std::mem::zeroed();
            if ghostty_terminal_select_line(self.raw, &opts, &mut sel) == GHOSTTY_SUCCESS {
                ghostty_terminal_set(self.raw, GHOSTTY_TERMINAL_OPT_SELECTION, &sel as *const _ as *const c_void);
            }
        }
    }

    pub fn clear_selection(&mut self) {
        unsafe { ghostty_terminal_set(self.raw, GHOSTTY_TERMINAL_OPT_SELECTION, null()) };
    }

    /// Resolves the active selection's ordered `(start_x, start_y, end_x, end_y, rectangle)`
    /// in screen coordinates in O(1) (3 FFI calls total), avoiding per-cell PageList walks.
    #[inline]
    fn selection_screen_bounds(&self) -> Option<(u16, u64, u16, u64, bool)> {
        unsafe {
            let mut sel: GhosttySelection = std::mem::zeroed();
            if ghostty_terminal_get(self.raw, GHOSTTY_TERMINAL_DATA_SELECTION, &mut sel as *mut _ as *mut c_void) != GHOSTTY_SUCCESS {
                return None;
            }
            let mut ord: GhosttySelection = std::mem::zeroed();
            if ghostty_terminal_selection_ordered(self.raw, &sel, GHOSTTY_SELECTION_ORDER_FORWARD, &mut ord) != GHOSTTY_SUCCESS {
                return None;
            }
            let mut a: GhosttyPointCoordinate = std::mem::zeroed();
            let mut b: GhosttyPointCoordinate = std::mem::zeroed();
            if ghostty_terminal_point_from_grid_ref(self.raw, &ord.start, GHOSTTY_POINT_TAG_SCREEN, &mut a) != GHOSTTY_SUCCESS
                || ghostty_terminal_point_from_grid_ref(self.raw, &ord.end, GHOSTTY_POINT_TAG_SCREEN, &mut b) != GHOSTTY_SUCCESS
            {
                return None;
            }
            Some((a.x, a.y as u64, b.x, b.y as u64, ord.rectangle))
        }
    }

    /// Whether a cell of the view is in what is selected.
    pub fn selected_at(&self, (x, y): (u16, u64)) -> bool {
        let Some((ax, ay, bx, by, rect)) = self.selection_screen_bounds() else {
            return false;
        };
        if y < ay || y > by {
            return false;
        }
        if rect {
            let (x0, x1) = (ax.min(bx), ax.max(bx));
            x >= x0 && x <= x1
        } else if ay == by {
            x >= ax && x <= bx
        } else if y == ay {
            x >= ax
        } else if y == by {
            x <= bx
        } else {
            true
        }
    }

    /// Which cells of `row`, the scrollback and screen's `y`th, are
    /// selected: screen_row does not say.
    pub fn mark_selected(&self, y: u64, row: &mut [Cell]) {
        let Some((ax, ay, bx, by, rect)) = self.selection_screen_bounds() else {
            return;
        };
        let range = if y < ay || y > by {
            None
        } else if rect {
            Some((ax.min(bx) as usize, ax.max(bx) as usize))
        } else if ay == by {
            Some((ax as usize, bx as usize))
        } else if y == ay {
            Some((ax as usize, usize::MAX))
        } else if y == by {
            Some((0, bx as usize))
        } else {
            Some((0, usize::MAX))
        };
        match range {
            None => {
                for c in row.iter_mut() {
                    c.selected = false;
                }
            }
            Some((s, e)) => {
                for (x, c) in row.iter_mut().enumerate() {
                    c.selected = x >= s && x <= e;
                }
            }
        }
    }

    /// The text selected, as plain text, or None when nothing is.
    pub fn selection_text(&self) -> Option<String> {
        unsafe {
            let mut sel: GhosttySelection = std::mem::zeroed();
            if ghostty_terminal_get(self.raw, GHOSTTY_TERMINAL_DATA_SELECTION, &mut sel as *mut _ as *mut c_void) != GHOSTTY_SUCCESS {
                return None;
            }
            let mut f = null_mut();
            ghostty_formatter_terminal_new(null(), &mut f, self.raw);
            let emit: GhosttyFormatterFormat = GHOSTTY_FORMATTER_FORMAT_PLAIN;
            ghostty_formatter_set(f, GHOSTTY_FORMATTER_OPT_EMIT, &emit as *const _ as *const c_void);
            let (trim, unwrap) = (true, true);
            ghostty_formatter_set(f, GHOSTTY_FORMATTER_OPT_TRIM, &trim as *const bool as *const c_void);
            ghostty_formatter_set(f, GHOSTTY_FORMATTER_OPT_UNWRAP, &unwrap as *const bool as *const c_void);
            ghostty_formatter_set(f, GHOSTTY_FORMATTER_OPT_SELECTION, &sel as *const _ as *const c_void);
            let (mut ptr, mut len) = (null_mut(), 0usize);
            let r = ghostty_formatter_format_alloc(f, null(), &mut ptr, &mut len);
            let text = (r == GHOSTTY_SUCCESS && !ptr.is_null()).then(|| String::from_utf8_lossy(std::slice::from_raw_parts(ptr, len)).into_owned());
            if !ptr.is_null() {
                ghostty_free(null(), ptr, len);
            }
            ghostty_formatter_free(f);
            text.filter(|t| !t.is_empty())
        }
    }
}

/// The mouse as a program that asked for it reads it. `button` is
/// libghostty's number (1 left, 2 right, 3 middle, 4 and 5 the wheel),
/// none for a move with nothing held; `x` and `y` are pixels from the
/// top left of the text.
pub struct MouseIn {
    pub action: GhosttyMouseAction,
    pub button: Option<GhosttyMouseButton>,
    pub x: f32,
    pub y: f32,
    pub mods: u16,
    pub width: u32,
    pub height: u32,
    pub cell: (u32, u32),
    pub held: bool,
}

impl Terminal {
    pub fn encode_mouse(&mut self, m: &MouseIn) -> Vec<u8> {
        unsafe {
            let enc = self.mouse_encoder;
            let ev = self.mouse_event;
            ghostty_mouse_encoder_set_from_terminal(enc, self.raw);
            let mut size: GhosttyMouseEncoderSize = std::mem::zeroed();
            size.size = std::mem::size_of::<GhosttyMouseEncoderSize>();
            (size.screen_width, size.screen_height, size.cell_width, size.cell_height) = (m.width, m.height, m.cell.0, m.cell.1);
            ghostty_mouse_encoder_set(enc, GHOSTTY_MOUSE_ENCODER_OPT_SIZE, &size as *const _ as *const c_void);
            ghostty_mouse_encoder_set(enc, GHOSTTY_MOUSE_ENCODER_OPT_ANY_BUTTON_PRESSED, &m.held as *const bool as *const c_void);
            ghostty_mouse_event_set_action(ev, m.action);
            match m.button {
                Some(b) => ghostty_mouse_event_set_button(ev, b),
                None => ghostty_mouse_event_clear_button(ev),
            };
            ghostty_mouse_event_set_mods(ev, m.mods);
            ghostty_mouse_event_set_position(ev, GhosttyMousePosition { x: m.x, y: m.y });
            let mut buf = [0u8; 64];
            let mut n = 0usize;
            let ok = ghostty_mouse_encoder_encode(enc, ev, buf.as_mut_ptr(), buf.len(), &mut n) == GHOSTTY_SUCCESS;
            if ok {
                buf[..n].to_vec()
            } else {
                Vec::new()
            }
        }
    }

    /// The rows held, scrollback and screen together; the first shown;
    /// and how many are shown.
    pub fn scrollbar(&self) -> (u64, u64, u64) {
        let mut s = GhosttyTerminalScrollbar { total: 0, offset: 0, len: 0 };
        unsafe { ghostty_terminal_get(self.raw, GHOSTTY_TERMINAL_DATA_SCROLLBAR, &mut s as *mut _ as *mut c_void) };
        (s.total, s.offset, s.len)
    }

    /// Selects from one cell to another, counted in rows from the top of
    /// the scrollback, both included.
    pub fn select_rows(&mut self, from: (u16, u64), to: (u16, u64)) {
        let (Some(start), Some(end)) = (self.screen_ref(from), self.screen_ref(to)) else { return };
        let sel = GhosttySelection { start, end, rectangle: false };
        unsafe { ghostty_terminal_set(self.raw, GHOSTTY_TERMINAL_OPT_SELECTION, &sel as *const _ as *const c_void) };
    }

    /// Whether the program has asked for the mouse.
    pub fn wants_mouse(&self) -> bool {
        let mut on = false;
        unsafe { ghostty_terminal_get(self.raw, GHOSTTY_TERMINAL_DATA_MOUSE_TRACKING, &mut on as *mut bool as *mut c_void) };
        on
    }
}

/// A search through a terminal's screen and scrollback, as Ctrl F does
/// it. It borrows the terminal: drop it before the terminal goes.
pub struct Search {
    raw: GhosttySearch,
    term: GhosttyTerminal,
}

/// A match or a link on screen: its row, and the columns it covers, end
/// included. Rows are the terminal's from its top, 0; those over it, from
/// the scrollback (a pane taller than its terminal), -1 and up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Span {
    pub y: i32,
    pub x0: u16,
    pub x1: u16,
}

impl Terminal {
    pub fn search(&self) -> Search {
        let mut raw = null_mut();
        unsafe { ghostty_search_new(null(), &mut raw, self.raw) };
        Search { raw, term: self.raw }
    }
}

impl Search {
    /// Searches for `needle`, case aside for ASCII letters, through all of
    /// what the terminal holds.
    pub fn set(&mut self, needle: &str) {
        unsafe {
            let s = GhosttyString { ptr: needle.as_ptr(), len: needle.len() };
            ghostty_search_set(self.raw, GHOSTTY_SEARCH_OPT_NEEDLE, &s as *const _ as *const c_void);
            if !needle.is_empty() {
                ghostty_search_run(self.raw);
            }
        }
    }

    /// Takes in what the terminal was written since.
    pub fn update(&mut self) {
        unsafe { ghostty_search_run(self.raw) };
    }

    /// The match before (`older`) or after the one picked, scrolling the
    /// view to it.
    pub fn step(&mut self, older: bool) -> bool {
        unsafe { (if older { ghostty_search_select_next(self.raw) } else { ghostty_search_select_prev(self.raw) }) == GHOSTTY_SUCCESS }
    }

    pub fn total(&self) -> usize {
        let mut n: usize = 0;
        unsafe { ghostty_search_get(self.raw, GHOSTTY_SEARCH_DATA_TOTAL_MATCHES, &mut n as *mut usize as *mut c_void) };
        n
    }

    /// Which match is picked, counted from the newest.
    pub fn picked(&self) -> Option<usize> {
        let mut i: usize = 0;
        unsafe { (ghostty_search_get(self.raw, GHOSTTY_SEARCH_DATA_SELECTED_INDEX, &mut i as *mut usize as *mut c_void) == GHOSTTY_SUCCESS).then_some(i) }
    }

    fn spans(&self, sel: &GhosttySelection, rows: u16, cols: u16, out: &mut Vec<Span>) {
        unsafe {
            let (mut a, mut b): (GhosttyPointCoordinate, GhosttyPointCoordinate) = (std::mem::zeroed(), std::mem::zeroed());
            if ghostty_terminal_point_from_grid_ref(self.term, &sel.start, GHOSTTY_POINT_TAG_VIEWPORT, &mut a) != GHOSTTY_SUCCESS
                || ghostty_terminal_point_from_grid_ref(self.term, &sel.end, GHOSTTY_POINT_TAG_VIEWPORT, &mut b) != GHOSTTY_SUCCESS
            {
                return;
            }
            for y in a.y..=b.y.min(rows as u32 - 1) {
                let x0 = if y == a.y { a.x } else { 0 };
                let x1 = if y == b.y { b.x } else { cols.saturating_sub(1) };
                out.push(Span { y: y as i32, x0, x1 });
            }
        }
    }

    /// The matches on screen, and of them the one picked.
    pub fn on_screen(&self, rows: u16, cols: u16) -> (Vec<Span>, Vec<Span>) {
        let (mut all, mut picked) = (Vec::new(), Vec::new());
        unsafe {
            let mut store = [std::mem::MaybeUninit::<GhosttySelection>::uninit(); 256];
            let mut buf = GhosttySelectionBuffer { ptr: store.as_mut_ptr() as *mut GhosttySelection, cap: store.len(), len: 0 };
            if ghostty_search_get(self.raw, GHOSTTY_SEARCH_DATA_VIEWPORT_MATCHES, &mut buf as *mut _ as *mut c_void) == GHOSTTY_SUCCESS {
                for sel in &store[..buf.len.min(store.len())] {
                    self.spans(sel.assume_init_ref(), rows, cols, &mut all);
                }
            }
            let mut sel: GhosttySelection = std::mem::zeroed();
            if ghostty_search_get(self.raw, GHOSTTY_SEARCH_DATA_SELECTED_MATCH, &mut sel as *mut _ as *mut c_void) == GHOSTTY_SUCCESS {
                self.spans(&sel, rows, cols, &mut picked);
            }
        }
        (all, picked)
    }
}

impl Drop for Search {
    fn drop(&mut self) {
        unsafe { ghostty_search_free(self.raw) };
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        unsafe {
            ghostty_mouse_event_free(self.mouse_event);
            ghostty_mouse_encoder_free(self.mouse_encoder);
            ghostty_key_event_free(self.event);
            ghostty_key_encoder_free(self.encoder);
            if !self.image_iter.is_null() {
                ghostty_render_state_image_iterator_free(self.image_iter);
            }
            ghostty_render_state_row_cells_free(self.cells);
            ghostty_render_state_row_iterator_free(self.rows);
            ghostty_render_state_free(self.render);
            ghostty_terminal_free(self.raw);
        }
    }
}

/// A picture placed in the view, as the kitty graphics protocol put it.
#[derive(Clone, Debug)]
pub struct Placement {
    pub image: u32,
    pub generation: u64,
    pub col: i32,
    pub row: i32,
    pub offset: (u32, u32),
    pub size: (u32, u32),
    pub source: (u32, u32, u32, u32),
    pub z: i32,
}

/// A picture's pixels, 0xAARRGGBB.
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u32>,
}

unsafe extern "C" fn decode_png(_: *mut c_void, allocator: *const GhosttyAllocator, data: *const u8, len: usize, out: *mut GhosttySysImage) -> bool {
    let bytes = std::slice::from_raw_parts(data, len);
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let Ok(mut reader) = decoder.read_info() else { return false };
    let (w, h, color_type) = {
        let info = reader.info();
        (info.width as usize, info.height as usize, reader.output_color_type().0)
    };
    let Some(rgba_len) = w.checked_mul(h).and_then(|n| n.checked_mul(4)) else { return false };
    let Some(size) = reader.output_buffer_size() else { return false };

    // Fast path: RGBA PNG decodes directly into the ghostty-allocated output buffer (zero copies).
    if color_type == png::ColorType::Rgba && size == rgba_len {
        let ptr = ghostty_alloc(allocator, rgba_len);
        if ptr.is_null() {
            return false;
        }
        let dst = std::slice::from_raw_parts_mut(ptr, rgba_len);
        let Ok(info) = reader.next_frame(dst) else {
            ghostty_free(allocator, ptr, rgba_len);
            return false;
        };
        if info.buffer_size() != rgba_len {
            ghostty_free(allocator, ptr, rgba_len);
            return false;
        }
        (*out).width = w as u32;
        (*out).height = h as u32;
        (*out).data = ptr;
        (*out).data_len = rgba_len;
        return true;
    }

    let mut buf = vec![0u8; size];
    let Ok(info) = reader.next_frame(&mut buf) else { return false };
    let src = &buf[..info.buffer_size()];
    let ptr = ghostty_alloc(allocator, rgba_len);
    if ptr.is_null() {
        return false;
    }
    let dst = std::slice::from_raw_parts_mut(ptr, rgba_len);
    let ok = match info.color_type {
        png::ColorType::Rgba if src.len() == rgba_len => {
            dst.copy_from_slice(src);
            true
        }
        png::ColorType::Rgb if src.len() == w * h * 3 => {
            for (s, d) in src.chunks_exact(3).zip(dst.chunks_exact_mut(4)) {
                d[0] = s[0];
                d[1] = s[1];
                d[2] = s[2];
                d[3] = 255;
            }
            true
        }
        png::ColorType::GrayscaleAlpha if src.len() == w * h * 2 => {
            for (s, d) in src.chunks_exact(2).zip(dst.chunks_exact_mut(4)) {
                d[0] = s[0];
                d[1] = s[0];
                d[2] = s[0];
                d[3] = s[1];
            }
            true
        }
        png::ColorType::Grayscale if src.len() == w * h => {
            for (&g, d) in src.iter().zip(dst.chunks_exact_mut(4)) {
                d[0] = g;
                d[1] = g;
                d[2] = g;
                d[3] = 255;
            }
            true
        }
        _ => false,
    };
    if !ok {
        ghostty_free(allocator, ptr, rgba_len);
        return false;
    }
    (*out).width = w as u32;
    (*out).height = h as u32;
    (*out).data = ptr;
    (*out).data_len = rgba_len;
    true
}

/// PNG pictures sent to any terminal are decoded with the png crate.
pub fn set_up() {
    let f: GhosttySysDecodePngFn = Some(decode_png);
    unsafe { ghostty_sys_set(GHOSTTY_SYS_OPT_DECODE_PNG, f.map_or(null(), |f| f as *const c_void)) };
}

impl Terminal {
    /// The pictures placed in the view, lowest first.
    pub fn placements(&mut self) -> Vec<Placement> {
        let mut out = Vec::new();
        unsafe {
            let it = self.image_iter;
            if it.is_null() {
                return out;
            }
            if ghostty_render_state_get(self.render, GHOSTTY_RENDER_STATE_DATA_IMAGE_ITERATOR, &mut self.image_iter as *mut _ as *mut c_void) == GHOSTTY_SUCCESS {
                const KEYS: [GhosttyRenderStateImageData; 13] = [
                    GHOSTTY_RENDER_STATE_IMAGE_DATA_IMAGE_ID,
                    GHOSTTY_RENDER_STATE_IMAGE_DATA_IMAGE_GENERATION,
                    GHOSTTY_RENDER_STATE_IMAGE_DATA_VIEWPORT_COL,
                    GHOSTTY_RENDER_STATE_IMAGE_DATA_VIEWPORT_ROW,
                    GHOSTTY_RENDER_STATE_IMAGE_DATA_CELL_OFFSET_X,
                    GHOSTTY_RENDER_STATE_IMAGE_DATA_CELL_OFFSET_Y,
                    GHOSTTY_RENDER_STATE_IMAGE_DATA_PIXEL_WIDTH,
                    GHOSTTY_RENDER_STATE_IMAGE_DATA_PIXEL_HEIGHT,
                    GHOSTTY_RENDER_STATE_IMAGE_DATA_SOURCE_X,
                    GHOSTTY_RENDER_STATE_IMAGE_DATA_SOURCE_Y,
                    GHOSTTY_RENDER_STATE_IMAGE_DATA_SOURCE_WIDTH,
                    GHOSTTY_RENDER_STATE_IMAGE_DATA_SOURCE_HEIGHT,
                    GHOSTTY_RENDER_STATE_IMAGE_DATA_Z,
                ];
                while ghostty_render_state_image_iterator_next(self.image_iter) {
                    let (mut image, mut ox, mut oy, mut pw, mut ph, mut sx, mut sy, mut sw, mut sh) = (0u32, 0u32, 0u32, 0u32, 0u32, 0u32, 0u32, 0u32, 0u32);
                    let (mut col, mut row, mut z) = (0i32, 0i32, 0i32);
                    let mut generation: u64 = 0;
                    let mut vals: [*mut c_void; 13] = [
                        &mut image as *mut u32 as *mut c_void,
                        &mut generation as *mut u64 as *mut c_void,
                        &mut col as *mut i32 as *mut c_void,
                        &mut row as *mut i32 as *mut c_void,
                        &mut ox as *mut u32 as *mut c_void,
                        &mut oy as *mut u32 as *mut c_void,
                        &mut pw as *mut u32 as *mut c_void,
                        &mut ph as *mut u32 as *mut c_void,
                        &mut sx as *mut u32 as *mut c_void,
                        &mut sy as *mut u32 as *mut c_void,
                        &mut sw as *mut u32 as *mut c_void,
                        &mut sh as *mut u32 as *mut c_void,
                        &mut z as *mut i32 as *mut c_void,
                    ];
                    ghostty_render_state_image_get_multi(self.image_iter, KEYS.len(), KEYS.as_ptr(), vals.as_mut_ptr(), null_mut());
                    out.push(Placement {
                        image,
                        generation,
                        col,
                        row,
                        offset: (ox, oy),
                        size: (pw, ph),
                        source: (sx, sy, sw, sh),
                        z,
                    });
                }
            }
        }
        out
    }

    /// A kitty picture's pixels.
    pub fn picture(&self, id: u32) -> Option<Picture> {
        unsafe {
            let mut graphics: GhosttyKittyGraphics = null_mut();
            if ghostty_terminal_get(self.raw, GHOSTTY_TERMINAL_DATA_KITTY_GRAPHICS, &mut graphics as *mut _ as *mut c_void) != GHOSTTY_SUCCESS {
                return None;
            }
            let image = ghostty_kitty_graphics_image(graphics, id);
            if image.is_null() {
                return None;
            }
            let (mut w, mut h, mut format): (u32, u32, GhosttyKittyImageFormat) = (0, 0, 0);
            let mut s = GhosttyString { ptr: null(), len: 0 };
            const KEYS: [GhosttyKittyGraphicsImageData; 4] = [
                GHOSTTY_KITTY_GRAPHICS_IMAGE_DATA_WIDTH,
                GHOSTTY_KITTY_GRAPHICS_IMAGE_DATA_HEIGHT,
                GHOSTTY_KITTY_GRAPHICS_IMAGE_DATA_FORMAT,
                GHOSTTY_KITTY_GRAPHICS_IMAGE_DATA_PIXELS,
            ];
            let mut vals: [*mut c_void; 4] = [
                &mut w as *mut u32 as *mut c_void,
                &mut h as *mut u32 as *mut c_void,
                &mut format as *mut _ as *mut c_void,
                &mut s as *mut _ as *mut c_void,
            ];
            if ghostty_kitty_graphics_image_get_multi(image, 4, KEYS.as_ptr(), vals.as_mut_ptr(), null_mut()) != GHOSTTY_SUCCESS || s.ptr.is_null() {
                return None;
            }
            let bytes = std::slice::from_raw_parts(s.ptr, s.len);
            let pixels = unpack_kitty_pixels(bytes, format)?;
            (pixels.len() == (w * h) as usize).then_some(Picture { width: w, height: h, pixels })
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[inline]
fn has_avx2() -> bool {
    use std::sync::atomic::{AtomicU8, Ordering};
    static CACHED: AtomicU8 = AtomicU8::new(0);
    match CACHED.load(Ordering::Relaxed) {
        1 => false,
        2 => true,
        _ => {
            let ok = is_x86_feature_detected!("avx2");
            CACHED.store(if ok { 2 } else { 1 }, Ordering::Relaxed);
            ok
        }
    }
}

/// Unpacks Kitty graphics raw pixel bytes (RGBA / RGB / GrayAlpha / Gray) into
/// `0xAARRGGBB` `u32` pixels for `Canvas::picture`. Uses AVX2 byte-shuffle
/// (`vpshufb`) when available (8 pixels per instruction) with portable fallback.
pub(crate) fn unpack_kitty_pixels(bytes: &[u8], format: GhosttyKittyImageFormat) -> Option<Vec<u32>> {
    match format {
        GHOSTTY_KITTY_IMAGE_FORMAT_RGBA => {
            let n = bytes.len() / 4;
            let mut out: Vec<u32> = Vec::with_capacity(n);
            #[cfg(target_arch = "x86_64")]
            if n >= 8 && has_avx2() {
                // SAFETY: `out` has capacity `n`, `bytes.len() >= n * 4`, AVX2 checked.
                unsafe {
                    out.set_len(n);
                    unpack_rgba_to_argb_avx2(bytes.as_ptr(), out.as_mut_ptr(), n);
                }
                return Some(out);
            }
            #[cfg(target_arch = "aarch64")]
            if n >= 16 {
                unsafe {
                    out.set_len(n);
                    unpack_rgba_to_argb_neon(bytes.as_ptr(), out.as_mut_ptr(), n);
                }
                return Some(out);
            }
            // SAFETY: `out` has capacity `n`, writes every element `0..n`.
            unsafe {
                out.set_len(n);
                let src = bytes.as_ptr();
                let dst = out.as_mut_ptr();
                for i in 0..n {
                    let o = i * 4;
                    let r = *src.add(o) as u32;
                    let g = *src.add(o + 1) as u32;
                    let b = *src.add(o + 2) as u32;
                    let a = *src.add(o + 3) as u32;
                    *dst.add(i) = (a << 24) | (r << 16) | (g << 8) | b;
                }
            }
            Some(out)
        }
        GHOSTTY_KITTY_IMAGE_FORMAT_RGB => {
            let n = bytes.len() / 3;
            let mut out: Vec<u32> = Vec::with_capacity(n);
            #[cfg(target_arch = "x86_64")]
            if n >= 10 && has_avx2() {
                unsafe {
                    out.set_len(n);
                    unpack_rgb_to_argb_avx2(bytes.as_ptr(), out.as_mut_ptr(), n);
                }
                return Some(out);
            }
            #[cfg(target_arch = "aarch64")]
            if n >= 16 {
                unsafe {
                    out.set_len(n);
                    unpack_rgb_to_argb_neon(bytes.as_ptr(), out.as_mut_ptr(), n);
                }
                return Some(out);
            }
            unsafe {
                out.set_len(n);
                let mut s = bytes.as_ptr();
                let dst = out.as_mut_ptr();
                let mut i = 0usize;
                while i + 4 <= n {
                    *dst.add(i) = 0xFF00_0000 | ((*s as u32) << 16) | ((*s.add(1) as u32) << 8) | (*s.add(2) as u32);
                    *dst.add(i + 1) = 0xFF00_0000 | ((*s.add(3) as u32) << 16) | ((*s.add(4) as u32) << 8) | (*s.add(5) as u32);
                    *dst.add(i + 2) = 0xFF00_0000 | ((*s.add(6) as u32) << 16) | ((*s.add(7) as u32) << 8) | (*s.add(8) as u32);
                    *dst.add(i + 3) = 0xFF00_0000 | ((*s.add(9) as u32) << 16) | ((*s.add(10) as u32) << 8) | (*s.add(11) as u32);
                    s = s.add(12);
                    i += 4;
                }
                while i < n {
                    *dst.add(i) = 0xFF00_0000 | ((*s as u32) << 16) | ((*s.add(1) as u32) << 8) | (*s.add(2) as u32);
                    s = s.add(3);
                    i += 1;
                }
            }
            Some(out)
        }
        GHOSTTY_KITTY_IMAGE_FORMAT_GRAY_ALPHA => {
            let n = bytes.len() / 2;
            let mut out: Vec<u32> = Vec::with_capacity(n);
            #[cfg(target_arch = "x86_64")]
            if n >= 8 && has_avx2() {
                unsafe {
                    out.set_len(n);
                    unpack_ga_to_argb_avx2(bytes.as_ptr(), out.as_mut_ptr(), n);
                }
                return Some(out);
            }
            #[cfg(target_arch = "aarch64")]
            if n >= 16 {
                unsafe {
                    out.set_len(n);
                    unpack_ga_to_argb_neon(bytes.as_ptr(), out.as_mut_ptr(), n);
                }
                return Some(out);
            }
            unsafe {
                out.set_len(n);
                let src = bytes.as_ptr();
                let dst = out.as_mut_ptr();
                for i in 0..n {
                    let g = *src.add(i * 2) as u32;
                    let a = *src.add(i * 2 + 1) as u32;
                    *dst.add(i) = (a << 24) | (g * 0x0001_0101);
                }
            }
            Some(out)
        }
        GHOSTTY_KITTY_IMAGE_FORMAT_GRAY => {
            let n = bytes.len();
            let mut out: Vec<u32> = Vec::with_capacity(n);
            #[cfg(target_arch = "x86_64")]
            if n >= 8 && has_avx2() {
                unsafe {
                    out.set_len(n);
                    unpack_gray_to_argb_avx2(bytes.as_ptr(), out.as_mut_ptr(), n);
                }
                return Some(out);
            }
            #[cfg(target_arch = "aarch64")]
            if n >= 16 {
                unsafe {
                    out.set_len(n);
                    unpack_gray_to_argb_neon(bytes.as_ptr(), out.as_mut_ptr(), n);
                }
                return Some(out);
            }
            unsafe {
                out.set_len(n);
                let src = bytes.as_ptr();
                let dst = out.as_mut_ptr();
                for i in 0..n {
                    let g = *src.add(i) as u32;
                    *dst.add(i) = 0xFF00_0000 | (g * 0x0001_0101);
                }
            }
            Some(out)
        }
        _ => None,
    }
}

/// Unpacks 8 RGB pixels (24 bytes) -> 8 `0xFFRRGGBB` u32s per AVX2 `vpshufb` (4x-unrolled).
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn unpack_rgb_to_argb_avx2(src: *const u8, dst: *mut u32, n: usize) {
    use std::arch::x86_64::*;
    let shuf = _mm256_setr_epi8(
        2, 1, 0, -1, 5, 4, 3, -1, 8, 7, 6, -1, 11, 10, 9, -1,
        2, 1, 0, -1, 5, 4, 3, -1, 8, 7, 6, -1, 11, 10, 9, -1,
    );
    let alpha = _mm256_set1_epi32(0xFF00_0000u32 as i32);
    let mut i = 0usize;
    // 4x-unrolled (32 pixels = 96 src bytes -> 128 dst bytes); last load reads +28B so safe when i+34 <= n.
    while i + 34 <= n {
        let s0 = src.add(i * 3);
        let v0 = _mm256_inserti128_si256(_mm256_castsi128_si256(_mm_loadu_si128(s0 as *const __m128i)), _mm_loadu_si128(s0.add(12) as *const __m128i), 1);
        let v1 = _mm256_inserti128_si256(_mm256_castsi128_si256(_mm_loadu_si128(s0.add(24) as *const __m128i)), _mm_loadu_si128(s0.add(36) as *const __m128i), 1);
        let v2 = _mm256_inserti128_si256(_mm256_castsi128_si256(_mm_loadu_si128(s0.add(48) as *const __m128i)), _mm_loadu_si128(s0.add(60) as *const __m128i), 1);
        let v3 = _mm256_inserti128_si256(_mm256_castsi128_si256(_mm_loadu_si128(s0.add(72) as *const __m128i)), _mm_loadu_si128(s0.add(84) as *const __m128i), 1);
        _mm256_storeu_si256(dst.add(i) as *mut __m256i, _mm256_or_si256(_mm256_shuffle_epi8(v0, shuf), alpha));
        _mm256_storeu_si256(dst.add(i + 8) as *mut __m256i, _mm256_or_si256(_mm256_shuffle_epi8(v1, shuf), alpha));
        _mm256_storeu_si256(dst.add(i + 16) as *mut __m256i, _mm256_or_si256(_mm256_shuffle_epi8(v2, shuf), alpha));
        _mm256_storeu_si256(dst.add(i + 24) as *mut __m256i, _mm256_or_si256(_mm256_shuffle_epi8(v3, shuf), alpha));
        i += 32;
    }
    while i + 10 <= n {
        let s0 = src.add(i * 3);
        let lo = _mm_loadu_si128(s0 as *const __m128i);
        let hi = _mm_loadu_si128(s0.add(12) as *const __m128i);
        let v = _mm256_inserti128_si256(_mm256_castsi128_si256(lo), hi, 1);
        _mm256_storeu_si256(dst.add(i) as *mut __m256i, _mm256_or_si256(_mm256_shuffle_epi8(v, shuf), alpha));
        i += 8;
    }
    let mut s = src.add(i * 3);
    while i < n {
        *dst.add(i) = 0xFF00_0000 | ((*s as u32) << 16) | ((*s.add(1) as u32) << 8) | (*s.add(2) as u32);
        s = s.add(3);
        i += 1;
    }
}

#[cfg(target_arch = "aarch64")]
#[inline]
unsafe fn unpack_rgba_to_argb_neon(src: *const u8, dst: *mut u32, n: usize) {
    use std::arch::aarch64::*;
    let mut i = 0usize;
    while i + 16 <= n {
        let p = vld4q_u8(src.add(i * 4));
        // Input [R,G,B,A] -> output little-endian 0xAARRGGBB = [B,G,R,A].
        vst4q_u8(dst.add(i) as *mut u8, uint8x16x4_t(p.2, p.1, p.0, p.3));
        i += 16;
    }
    while i < n {
        let o = i * 4;
        *dst.add(i) = ((*src.add(o + 3) as u32) << 24)
            | ((*src.add(o) as u32) << 16)
            | ((*src.add(o + 1) as u32) << 8)
            | (*src.add(o + 2) as u32);
        i += 1;
    }
}

#[cfg(target_arch = "aarch64")]
#[inline]
unsafe fn unpack_rgb_to_argb_neon(src: *const u8, dst: *mut u32, n: usize) {
    use std::arch::aarch64::*;
    let v_ff = vdupq_n_u8(0xFF);
    let mut i = 0usize;
    while i + 16 <= n {
        let p = vld3q_u8(src.add(i * 3));
        vst4q_u8(dst.add(i) as *mut u8, uint8x16x4_t(p.2, p.1, p.0, v_ff));
        i += 16;
    }
    let mut s = src.add(i * 3);
    while i < n {
        *dst.add(i) = 0xFF00_0000 | ((*s as u32) << 16) | ((*s.add(1) as u32) << 8) | (*s.add(2) as u32);
        s = s.add(3);
        i += 1;
    }
}

#[cfg(target_arch = "aarch64")]
#[inline]
unsafe fn unpack_ga_to_argb_neon(src: *const u8, dst: *mut u32, n: usize) {
    use std::arch::aarch64::*;
    let mut i = 0usize;
    while i + 16 <= n {
        let p = vld2q_u8(src.add(i * 2));
        vst4q_u8(dst.add(i) as *mut u8, uint8x16x4_t(p.0, p.0, p.0, p.1));
        i += 16;
    }
    while i < n {
        let g = *src.add(i * 2) as u32;
        let a = *src.add(i * 2 + 1) as u32;
        *dst.add(i) = (a << 24) | (g * 0x0001_0101);
        i += 1;
    }
}

#[cfg(target_arch = "aarch64")]
#[inline]
unsafe fn unpack_gray_to_argb_neon(src: *const u8, dst: *mut u32, n: usize) {
    use std::arch::aarch64::*;
    let v_ff = vdupq_n_u8(0xFF);
    let mut i = 0usize;
    while i + 16 <= n {
        let g = vld1q_u8(src.add(i));
        vst4q_u8(dst.add(i) as *mut u8, uint8x16x4_t(g, g, g, v_ff));
        i += 16;
    }
    while i < n {
        let g = *src.add(i) as u32;
        *dst.add(i) = 0xFF00_0000 | (g * 0x0001_0101);
        i += 1;
    }
}

#[cfg(target_arch = "aarch64")]
#[inline]
unsafe fn encode_paste_neon(bytes: &[u8], mut dst: *mut u8) -> *mut u8 {
    use std::arch::aarch64::*;
    let n = bytes.len();
    let src = bytes.as_ptr();
    let v_nl = vdupq_n_u8(b'\n');
    let v_esc = vdupq_n_u8(0x1b);
    let mut i = 0usize;
    let mut start = 0usize;
    while i + 16 <= n {
        let v = vld1q_u8(src.add(i));
        let hit = vorrq_u8(vceqq_u8(v, v_nl), vceqq_u8(v, v_esc));
        if vmaxvq_u8(hit) == 0 {
            i += 16;
            continue;
        }
        let end = i + 16;
        while i < end {
            let b = *src.add(i);
            if b == b'\n' {
                let is_crlf = i > start && *src.add(i - 1) == b'\r';
                let copy_len = i - start - if is_crlf { 1 } else { 0 };
                if copy_len > 0 {
                    std::ptr::copy_nonoverlapping(src.add(start), dst, copy_len);
                    dst = dst.add(copy_len);
                }
                *dst = b'\r';
                dst = dst.add(1);
                i += 1;
                start = i;
            } else if b == 0x1b && i + 6 <= n && &bytes[i..i + 6] == b"\x1b[201~" {
                let copy_len = i - start;
                if copy_len > 0 {
                    std::ptr::copy_nonoverlapping(src.add(start), dst, copy_len);
                    dst = dst.add(copy_len);
                }
                i += 6;
                start = i;
                break;
            } else {
                i += 1;
            }
        }
    }
    while i < n {
        let b = *src.add(i);
        if b == b'\n' {
            let is_crlf = i > start && *src.add(i - 1) == b'\r';
            let copy_len = i - start - if is_crlf { 1 } else { 0 };
            if copy_len > 0 {
                std::ptr::copy_nonoverlapping(src.add(start), dst, copy_len);
                dst = dst.add(copy_len);
            }
            *dst = b'\r';
            dst = dst.add(1);
            i += 1;
            start = i;
        } else if b == 0x1b && i + 6 <= n && &bytes[i..i + 6] == b"\x1b[201~" {
            let copy_len = i - start;
            if copy_len > 0 {
                std::ptr::copy_nonoverlapping(src.add(start), dst, copy_len);
                dst = dst.add(copy_len);
            }
            i += 6;
            start = i;
        } else {
            i += 1;
        }
    }
    let tail = n - start;
    if tail > 0 {
        std::ptr::copy_nonoverlapping(src.add(start), dst, tail);
        dst = dst.add(tail);
    }
    dst
}

/// Fast single-pass paste encoder: converts `\r\n` and `\n` to `\r` and strips
/// `\x1b[201~` (so pasted content can never end bracketed paste early).
/// Uses AVX2/NEON byte scan for `b'\n' | 0x1b` and raw pointer output writes.
fn encode_paste_bytes(bytes: &[u8], bracketed: bool) -> Vec<u8> {
    let n = bytes.len();
    let mut out = Vec::with_capacity(n + 12);
    unsafe {
        let mut dst = out.as_mut_ptr();
        let base = dst;
        if bracketed {
            std::ptr::copy_nonoverlapping(b"\x1b[200~".as_ptr(), dst, 6);
            dst = dst.add(6);
        }
        #[cfg(target_arch = "x86_64")]
        if n >= 32 && has_avx2() {
            dst = encode_paste_avx2(bytes, dst);
        } else {
            dst = encode_paste_scalar(bytes, dst);
        }
        #[cfg(target_arch = "aarch64")]
        if n >= 16 {
            dst = encode_paste_neon(bytes, dst);
        } else {
            dst = encode_paste_scalar(bytes, dst);
        }
        #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
        {
            dst = encode_paste_scalar(bytes, dst);
        }
        if bracketed {
            std::ptr::copy_nonoverlapping(b"\x1b[201~".as_ptr(), dst, 6);
            dst = dst.add(6);
        }
        out.set_len(dst.offset_from(base) as usize);
    }
    out
}

#[inline]
unsafe fn encode_paste_scalar(bytes: &[u8], mut dst: *mut u8) -> *mut u8 {
    let src = bytes.as_ptr();
    let n = bytes.len();
    let mut start = 0usize;
    let mut i = 0usize;
    while i < n {
        let b = *src.add(i);
        if b == b'\n' {
            let chunk = i - start;
            if chunk > 0 {
                std::ptr::copy_nonoverlapping(src.add(start), dst, chunk);
                dst = dst.add(chunk);
            }
            if !(i > start && *src.add(i - 1) == b'\r') {
                *dst = b'\r';
                dst = dst.add(1);
            }
            i += 1;
            start = i;
        } else if b == 0x1b && i + 6 <= n && &bytes[i..i + 6] == b"\x1b[201~" {
            let chunk = i - start;
            if chunk > 0 {
                std::ptr::copy_nonoverlapping(src.add(start), dst, chunk);
                dst = dst.add(chunk);
            }
            i += 6;
            start = i;
        } else {
            i += 1;
        }
    }
    if start < n {
        let chunk = n - start;
        std::ptr::copy_nonoverlapping(src.add(start), dst, chunk);
        dst = dst.add(chunk);
    }
    dst
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn encode_paste_avx2(bytes: &[u8], mut dst: *mut u8) -> *mut u8 {
    use std::arch::x86_64::*;
    let src = bytes.as_ptr();
    let n = bytes.len();
    let v_nl = _mm256_set1_epi8(b'\n' as i8);
    let v_esc = _mm256_set1_epi8(0x1b_u8 as i8);
    let mut start = 0usize;
    let mut i = 0usize;
    while i + 32 <= n {
        let v = _mm256_loadu_si256(src.add(i) as *const __m256i);
        let hit = _mm256_or_si256(_mm256_cmpeq_epi8(v, v_nl), _mm256_cmpeq_epi8(v, v_esc));
        let mut mask = _mm256_movemask_epi8(hit) as u32;
        if mask == 0 {
            i += 32;
            continue;
        }
        let base = i;
        let mut next_i = base + 32;
        while mask != 0 {
            let bit = mask.trailing_zeros() as usize;
            let pos = base + bit;
            mask &= mask - 1;
            if pos < start {
                continue;
            }
            let b = *src.add(pos);
            if b == b'\n' {
                let chunk = pos - start;
                if chunk > 0 {
                    std::ptr::copy_nonoverlapping(src.add(start), dst, chunk);
                    dst = dst.add(chunk);
                }
                if !(pos > start && *src.add(pos - 1) == b'\r') {
                    *dst = b'\r';
                    dst = dst.add(1);
                }
                start = pos + 1;
            } else if pos + 6 <= n && &bytes[pos..pos + 6] == b"\x1b[201~" {
                let chunk = pos - start;
                if chunk > 0 {
                    std::ptr::copy_nonoverlapping(src.add(start), dst, chunk);
                    dst = dst.add(chunk);
                }
                start = pos + 6;
                if start > next_i {
                    next_i = start;
                    break;
                }
            }
        }
        i = next_i;
    }
    while i < n {
        let b = *src.add(i);
        if b == b'\n' {
            let chunk = i - start;
            if chunk > 0 {
                std::ptr::copy_nonoverlapping(src.add(start), dst, chunk);
                dst = dst.add(chunk);
            }
            if !(i > start && *src.add(i - 1) == b'\r') {
                *dst = b'\r';
                dst = dst.add(1);
            }
            i += 1;
            start = i;
        } else if b == 0x1b && i + 6 <= n && &bytes[i..i + 6] == b"\x1b[201~" {
            let chunk = i - start;
            if chunk > 0 {
                std::ptr::copy_nonoverlapping(src.add(start), dst, chunk);
                dst = dst.add(chunk);
            }
            i += 6;
            start = i;
        } else {
            i += 1;
        }
    }
    if start < n {
        let chunk = n - start;
        std::ptr::copy_nonoverlapping(src.add(start), dst, chunk);
        dst = dst.add(chunk);
    }
    dst
}

/// Unpacks 8 GrayAlpha pixels (16 bytes) -> 8 `0xAAGGGGGG` u32s per AVX2 `vpshufb`.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn unpack_ga_to_argb_avx2(src: *const u8, dst: *mut u32, n: usize) {
    use std::arch::x86_64::*;
    let shuf = _mm256_setr_epi8(
        0, 0, 0, 1, 2, 2, 2, 3, 4, 4, 4, 5, 6, 6, 6, 7,
        0, 0, 0, 1, 2, 2, 2, 3, 4, 4, 4, 5, 6, 6, 6, 7,
    );
    let mut i = 0usize;
    while i + 8 <= n {
        let lo = _mm_loadu_si128(src.add(i * 2) as *const __m128i);
        let hi = _mm_srli_si128(lo, 8);
        let v = _mm256_inserti128_si256(_mm256_castsi128_si256(lo), hi, 1);
        _mm256_storeu_si256(dst.add(i) as *mut __m256i, _mm256_shuffle_epi8(v, shuf));
        i += 8;
    }
    while i < n {
        let g = *src.add(i * 2) as u32;
        let a = *src.add(i * 2 + 1) as u32;
        *dst.add(i) = (a << 24) | (g * 0x0001_0101);
        i += 1;
    }
}

/// Unpacks 8 Gray pixels (8 bytes) -> 8 `0xFFGGGGGG` u32s per AVX2 `vpmovzxbd + vpshufb`.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn unpack_gray_to_argb_avx2(src: *const u8, dst: *mut u32, n: usize) {
    use std::arch::x86_64::*;
    let shuf = _mm256_setr_epi8(
        0, 0, 0, -1, 4, 4, 4, -1, 8, 8, 8, -1, 12, 12, 12, -1,
        0, 0, 0, -1, 4, 4, 4, -1, 8, 8, 8, -1, 12, 12, 12, -1,
    );
    let alpha = _mm256_set1_epi32(0xFF00_0000u32 as i32);
    let mut i = 0usize;
    while i + 16 <= n {
        let v0 = _mm256_cvtepu8_epi32(_mm_loadl_epi64(src.add(i) as *const __m128i));
        let v1 = _mm256_cvtepu8_epi32(_mm_loadl_epi64(src.add(i + 8) as *const __m128i));
        _mm256_storeu_si256(dst.add(i) as *mut __m256i, _mm256_or_si256(_mm256_shuffle_epi8(v0, shuf), alpha));
        _mm256_storeu_si256(dst.add(i + 8) as *mut __m256i, _mm256_or_si256(_mm256_shuffle_epi8(v1, shuf), alpha));
        i += 16;
    }
    while i + 8 <= n {
        let v = _mm256_cvtepu8_epi32(_mm_loadl_epi64(src.add(i) as *const __m128i));
        _mm256_storeu_si256(dst.add(i) as *mut __m256i, _mm256_or_si256(_mm256_shuffle_epi8(v, shuf), alpha));
        i += 8;
    }
    while i < n {
        let g = *src.add(i) as u32;
        *dst.add(i) = 0xFF00_0000 | (g * 0x0001_0101);
        i += 1;
    }
}

/// Swaps R and B bytes across 8 RGBA pixels per AVX2 instruction (`[R,G,B,A]` -> `[B,G,R,A]` LE = `0xAARRGGBB`).
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn unpack_rgba_to_argb_avx2(src: *const u8, dst: *mut u32, n: usize) {
    use std::arch::x86_64::*;
    let shuf = _mm256_setr_epi8(
        2, 1, 0, 3, 6, 5, 4, 7, 10, 9, 8, 11, 14, 13, 12, 15,
        2, 1, 0, 3, 6, 5, 4, 7, 10, 9, 8, 11, 14, 13, 12, 15,
    );
    let mut i = 0usize;
    while i + 32 <= n {
        let v0 = _mm256_loadu_si256(src.add(i * 4) as *const __m256i);
        let v1 = _mm256_loadu_si256(src.add((i + 8) * 4) as *const __m256i);
        let v2 = _mm256_loadu_si256(src.add((i + 16) * 4) as *const __m256i);
        let v3 = _mm256_loadu_si256(src.add((i + 24) * 4) as *const __m256i);
        _mm256_storeu_si256(dst.add(i) as *mut __m256i, _mm256_shuffle_epi8(v0, shuf));
        _mm256_storeu_si256(dst.add(i + 8) as *mut __m256i, _mm256_shuffle_epi8(v1, shuf));
        _mm256_storeu_si256(dst.add(i + 16) as *mut __m256i, _mm256_shuffle_epi8(v2, shuf));
        _mm256_storeu_si256(dst.add(i + 24) as *mut __m256i, _mm256_shuffle_epi8(v3, shuf));
        i += 32;
    }
    while i + 8 <= n {
        let v = _mm256_loadu_si256(src.add(i * 4) as *const __m256i);
        _mm256_storeu_si256(dst.add(i) as *mut __m256i, _mm256_shuffle_epi8(v, shuf));
        i += 8;
    }
    while i < n {
        let o = i * 4;
        let r = *src.add(o) as u32;
        let g = *src.add(o + 1) as u32;
        let b = *src.add(o + 2) as u32;
        let a = *src.add(o + 3) as u32;
        *dst.add(i) = (a << 24) | (r << 16) | (g << 8) | b;
        i += 1;
    }
}

impl Terminal {
    /// Fast O(1) check whether any shell/bell/notification/status events are pending.
    #[inline]
    pub fn has_events(&self) -> bool {
        !self.hooks.events.is_empty()
    }

    /// The shell's steps since this was last asked.
    #[cfg(test)]
    pub fn take_events(&mut self) -> Vec<ShellEvent> {
        self.hooks.at.clear();
        std::mem::take(&mut self.hooks.events)
    }

    /// The same, each with where the cursor was as it came, for the
    /// shell's marks.
    pub fn take_events_at(&mut self) -> Vec<(ShellEvent, Option<(u16, u64)>)> {
        let at = std::mem::take(&mut self.hooks.at);
        let events = std::mem::take(&mut self.hooks.events);
        let mut out = Vec::with_capacity(events.len());
        let mut ai = 0usize;
        for (i, e) in events.into_iter().enumerate() {
            while ai < at.len() && at[ai].0 < i {
                ai += 1;
            }
            let pos = if ai < at.len() && at[ai].0 == i {
                let p = at[ai].1;
                ai += 1;
                Some(p)
            } else {
                None
            };
            out.push((e, pos));
        }
        out
    }

    /// Scrolls the view to the prompt `by` prompts up (below zero) or down.
    pub fn jump_prompt(&mut self, by: isize) {
        let mut how = GhosttyTerminalScrollViewport { tag: GHOSTTY_TERMINAL_SCROLL_VIEWPORT_DELTA_PROMPT, value: unsafe { std::mem::zeroed() } };
        how.value.delta_prompt = by;
        unsafe { ghostty_terminal_scroll_viewport(self.raw, how) };
    }

    /// Selects the output of the command at a cell of the view, as the
    /// shell marked it. False when there is none there.
    pub fn select_output_at(&mut self, at: (u16, u64)) -> bool {
        let Some(r) = self.screen_ref(at) else { return false };
        unsafe {
            let mut sel: GhosttySelection = std::mem::zeroed();
            if ghostty_terminal_select_output(self.raw, &r, &mut sel) != GHOSTTY_SUCCESS {
                return false;
            }
            ghostty_terminal_set(self.raw, GHOSTTY_TERMINAL_OPT_SELECTION, &sel as *const _ as *const c_void) == GHOSTTY_SUCCESS
        }
    }
}

impl Terminal {
    /// Where the cursor is now, counted from the top of the scrollback:
    /// not as last drawn.
    pub fn cursor_now(&self) -> (u16, u64) {
        let (mut x, mut y): (u16, u16) = (0, 0);
        let mut s = GhosttyTerminalScrollbar { total: 0, offset: 0, len: 0 };
        const KEYS: [GhosttyTerminalData; 3] = [
            GHOSTTY_TERMINAL_DATA_CURSOR_X,
            GHOSTTY_TERMINAL_DATA_CURSOR_Y,
            GHOSTTY_TERMINAL_DATA_SCROLLBAR,
        ];
        let mut vals: [*mut c_void; 3] = [
            &mut x as *mut u16 as *mut c_void,
            &mut y as *mut u16 as *mut c_void,
            &mut s as *mut _ as *mut c_void,
        ];
        unsafe { ghostty_terminal_get_multi(self.raw, 3, KEYS.as_ptr(), vals.as_mut_ptr(), null_mut()) };
        (x, s.total.saturating_sub(s.len) + y as u64)
    }
}

impl Terminal {
    /// All the terminal holds, scrollback and screen, as text with its
    /// colors (VT), its last `max` lines; to be shown again after a
    /// restart.
    pub fn dump(&self, max: usize, upto: Option<u64>) -> Option<String> {
        unsafe {
            let mut sel: GhosttySelection = std::mem::zeroed();
            match upto {
                // Up to the row before `upto`: the prompt the shell sits at is
                // not kept, or every run would leave one more.
                Some(row) => {
                    let last = row.checked_sub(1)?;
                    let mut cols: u16 = 0;
                    ghostty_terminal_get(self.raw, GHOSTTY_TERMINAL_DATA_COLS, &mut cols as *mut u16 as *mut c_void);
                    let at = |x: u16, y: u64| {
                        let point = GhosttyPoint { tag: GHOSTTY_POINT_TAG_SCREEN, value: GhosttyPointValue { coordinate: GhosttyPointCoordinate { x, y: y as u32 } } };
                        let mut r: GhosttyGridRef = std::mem::zeroed();
                        (ghostty_terminal_grid_ref(self.raw, point, &mut r) == GHOSTTY_SUCCESS).then_some(r)
                    };
                    sel.start = at(0, 0)?;
                    sel.end = at(cols.saturating_sub(1), last)?;
                }
                None => {
                    if ghostty_terminal_select_all(self.raw, &mut sel) != GHOSTTY_SUCCESS {
                        return None;
                    }
                }
            }
            let mut f = null_mut();
            ghostty_formatter_terminal_new(null(), &mut f, self.raw);
            let emit: GhosttyFormatterFormat = GHOSTTY_FORMATTER_FORMAT_VT;
            ghostty_formatter_set(f, GHOSTTY_FORMATTER_OPT_EMIT, &emit as *const _ as *const c_void);
            let trim = true;
            ghostty_formatter_set(f, GHOSTTY_FORMATTER_OPT_TRIM, &trim as *const bool as *const c_void);
            ghostty_formatter_set(f, GHOSTTY_FORMATTER_OPT_SELECTION, &sel as *const _ as *const c_void);
            let (mut ptr, mut len) = (null_mut(), 0usize);
            let ok = ghostty_formatter_format_alloc(f, null(), &mut ptr, &mut len) == GHOSTTY_SUCCESS && !ptr.is_null();
            let out = if ok {
                let text = String::from_utf8_lossy(std::slice::from_raw_parts(ptr, len));
                let mut rev: Vec<&str> = text.lines().rev().take(max).collect();
                rev.reverse();
                let joined = rev.join("\r\n");
                (!joined.trim().is_empty()).then_some(joined)
            } else {
                None
            };
            if !ptr.is_null() {
                ghostty_free(null(), ptr, len);
            }
            ghostty_formatter_free(f);
            out
        }
    }
}

impl Terminal {
    /// All the terminal holds, scrollback and screen, as plain text, a
    /// line wrapped across rows as one: what Ctrl K's # searches.
    pub fn plain_lines(&self) -> Vec<String> {
        unsafe {
            let mut sel: GhosttySelection = std::mem::zeroed();
            if ghostty_terminal_select_all(self.raw, &mut sel) != GHOSTTY_SUCCESS {
                return Vec::new();
            }
            let mut f = null_mut();
            ghostty_formatter_terminal_new(null(), &mut f, self.raw);
            let emit: GhosttyFormatterFormat = GHOSTTY_FORMATTER_FORMAT_PLAIN;
            ghostty_formatter_set(f, GHOSTTY_FORMATTER_OPT_EMIT, &emit as *const _ as *const c_void);
            let unwrap = true;
            ghostty_formatter_set(f, GHOSTTY_FORMATTER_OPT_UNWRAP, &unwrap as *const bool as *const c_void);
            ghostty_formatter_set(f, GHOSTTY_FORMATTER_OPT_SELECTION, &sel as *const _ as *const c_void);
            let (mut ptr, mut len) = (null_mut(), 0usize);
            let ok = ghostty_formatter_format_alloc(f, null(), &mut ptr, &mut len) == GHOSTTY_SUCCESS && !ptr.is_null();
            let lines = if ok {
                let text = String::from_utf8_lossy(std::slice::from_raw_parts(ptr, len));
                text.lines().map(|l| l.trim_end().to_string()).collect()
            } else {
                Vec::new()
            };
            if !ptr.is_null() {
                ghostty_free(null(), ptr, len);
            }
            ghostty_formatter_free(f);
            lines
        }
    }

    /// Up to `max_hits` trimmed lines matching `query` (case-insensitive),
    /// newest first, scanning Ghostty's raw plain-text buffer in reverse
    /// without allocating `String`s for non-matching lines.
    pub fn plain_lines_matching(&self, query: &str, max_hits: usize) -> Vec<String> {
        let q = query.trim();
        if q.is_empty() || max_hits == 0 {
            return Vec::new();
        }
        unsafe {
            let mut sel: GhosttySelection = std::mem::zeroed();
            if ghostty_terminal_select_all(self.raw, &mut sel) != GHOSTTY_SUCCESS {
                return Vec::new();
            }
            let mut f = null_mut();
            ghostty_formatter_terminal_new(null(), &mut f, self.raw);
            let emit: GhosttyFormatterFormat = GHOSTTY_FORMATTER_FORMAT_PLAIN;
            ghostty_formatter_set(f, GHOSTTY_FORMATTER_OPT_EMIT, &emit as *const _ as *const c_void);
            let unwrap = true;
            ghostty_formatter_set(f, GHOSTTY_FORMATTER_OPT_UNWRAP, &unwrap as *const bool as *const c_void);
            ghostty_formatter_set(f, GHOSTTY_FORMATTER_OPT_SELECTION, &sel as *const _ as *const c_void);
            let (mut ptr, mut len) = (null_mut(), 0usize);
            let ok = ghostty_formatter_format_alloc(f, null(), &mut ptr, &mut len) == GHOSTTY_SUCCESS && !ptr.is_null();
            let mut hits = Vec::with_capacity(max_hits.min(64));
            if ok && len > 0 {
                let mut raw = std::slice::from_raw_parts(ptr, len);
                if raw.last() == Some(&b'\n') {
                    raw = &raw[..raw.len() - 1];
                }
                if q.is_ascii() {
                    let qb = q.as_bytes();
                    let mut end = raw.len();
                    while end > 0 && hits.len() < max_hits {
                        // Align chunk start to a line boundary (~16 KB chunks) so we can
                        // SIMD fast-reject whole blocks that don't contain `qb`.
                        let target = end.saturating_sub(16 * 1024);
                        let chunk_start = if target == 0 {
                            0
                        } else {
                            match raw[..target].iter().rposition(|&b| b == b'\n') {
                                Some(nl) => nl + 1,
                                None => 0,
                            }
                        };
                        let chunk = &raw[chunk_start..end];
                        if crate::app::finder::find_ascii_ci(chunk, qb).is_some() {
                            let mut lend = chunk.len();
                            loop {
                                let lstart = match chunk[..lend].iter().rposition(|&b| b == b'\n') {
                                    Some(nl) => nl + 1,
                                    None => 0,
                                };
                                let mut line = &chunk[lstart..lend];
                                if line.last() == Some(&b'\r') {
                                    line = &line[..line.len() - 1];
                                }
                                if crate::app::finder::find_ascii_ci(line, qb).is_some() {
                                    hits.push(String::from_utf8_lossy(line).trim().to_string());
                                    if hits.len() >= max_hits {
                                        break;
                                    }
                                }
                                if lstart == 0 {
                                    break;
                                }
                                lend = lstart - 1;
                            }
                        }
                        if chunk_start == 0 {
                            break;
                        }
                        end = chunk_start - 1;
                    }
                } else {
                    let ql = q.to_lowercase();
                    let text = String::from_utf8_lossy(raw);
                    for l in text.lines().rev() {
                        if l.to_lowercase().contains(&ql) {
                            hits.push(l.trim().to_string());
                            if hits.len() >= max_hits {
                                break;
                            }
                        }
                    }
                }
            }
            if !ptr.is_null() {
                ghostty_free(null(), ptr, len);
            }
            ghostty_formatter_free(f);
            hits
        }
    }
}

impl Terminal {
    /// Whether a full-screen program (vim, less, htop) has the alternate
    /// screen up.
    pub fn alt_screen(&self) -> bool {
        let mut s: GhosttyTerminalScreen = 0;
        unsafe { ghostty_terminal_get(self.raw, GHOSTTY_TERMINAL_DATA_ACTIVE_SCREEN, &mut s as *mut _ as *mut c_void) };
        s == GHOSTTY_TERMINAL_SCREEN_ALTERNATE
    }
}

impl Terminal {
    /// Translates a screen-space row index `y` into the fastest Ghostty point
    /// coordinate space (`ACTIVE` or `VIEWPORT` are O(1) vs `SCREEN`'s O(pages)
    /// walk from top of scrollback) and resolves column 0 plus the contiguous
    /// valid column count `<= cols` in O(1) (at most 2 `grid_ref` calls).
    #[inline]
    unsafe fn resolve_row_start(&self, y: u64, cols: u16) -> Option<(GhosttyGridRef, u16, bool)> {
        if cols == 0 {
            return None;
        }
        let (total, offset, len) = self.scrollbar();
        let active_top = total.saturating_sub(len);
        let (tag, cy) = if y >= active_top && y < total {
            (GHOSTTY_POINT_TAG_ACTIVE, (y - active_top) as u32)
        } else if y >= offset && y < offset + len {
            (GHOSTTY_POINT_TAG_VIEWPORT, (y - offset) as u32)
        } else {
            (GHOSTTY_POINT_TAG_SCREEN, y as u32)
        };
        let pt = |x: u16| GhosttyPoint { tag, value: GhosttyPointValue { coordinate: GhosttyPointCoordinate { x, y: cy } } };
        let mut r0: GhosttyGridRef = std::mem::zeroed();
        if ghostty_terminal_grid_ref(self.raw, pt(0), &mut r0) != GHOSTTY_SUCCESS {
            return None;
        }
        if cols == 1 {
            return Some((r0, 1, true));
        }
        let mut r_end: GhosttyGridRef = std::mem::zeroed();
        if ghostty_terminal_grid_ref(self.raw, pt(cols - 1), &mut r_end) == GHOSTTY_SUCCESS {
            let contiguous = r0.x == 0 && r_end.node == r0.node && r_end.y == r0.y && r_end.x == cols - 1;
            return Some((r0, cols, contiguous));
        }
        // Narrower historical row after resize: binary search exact column count.
        let (mut lo, mut hi) = (1u16, cols - 1);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let mut rm: GhosttyGridRef = std::mem::zeroed();
            if ghostty_terminal_grid_ref(self.raw, pt(mid), &mut rm) == GHOSTTY_SUCCESS {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        let mut r_last: GhosttyGridRef = std::mem::zeroed();
        let contiguous = ghostty_terminal_grid_ref(self.raw, pt(lo - 1), &mut r_last) == GHOSTTY_SUCCESS
            && r0.x == 0
            && r_last.node == r0.node
            && r_last.y == r0.y
            && r_last.x == lo - 1;
        Some((r0, lo, contiguous))
    }

    /// Row `y` of the scrollback and screen together (as scrollbar counts
    /// them), its cells filled into `row` as rows gives them: for a pane
    /// taller than its terminal, which shows rows from over its top there.
    /// Resolves the Ghostty page once at column 0 and sweeps `r.x = 0..actual_cols`
    /// with lazy palette loading and a per-row style cache.
    pub fn screen_row(&self, y: u64, cols: u16, row: &mut Vec<Cell>) {
        row.clear();
        row.reserve(cols as usize);
        unsafe {
            let Some((mut r, actual_cols, contiguous)) = self.resolve_row_start(y, cols) else {
                return;
            };
            let mut palette = std::mem::MaybeUninit::<[GhosttyColorRgb; 256]>::uninit();
            let mut have_palette = false;
            let mut codepoints = [0u32; 16];
            let mut scache = [StyleSlot::EMPTY; 16];
            let mut last_sid: u16 = 0;
            let mut last_style: (u16, Option<Rgb>, Option<Rgb>) = (0, None, None);
            let bold_bright = self.bold_bright;
            for x in 0..actual_cols {
                if contiguous {
                    r.x = x;
                } else {
                    let point = screen_point((x, y));
                    if ghostty_terminal_grid_ref(self.raw, point, &mut r) != GHOSTTY_SUCCESS {
                        break;
                    }
                }
                let mut raw: GhosttyCell = 0;
                if ghostty_grid_ref_cell(&r, &mut raw) != GHOSTTY_SUCCESS || raw == 0 {
                    row.push(Cell::default());
                    continue;
                }
                let tag = (raw & 0x3) as u32;
                let sid = ((raw >> 26) & 0xFFFF) as u16;
                let mut ch = '\0';
                let mut vs = 0u8;
                let mut bg = None;
                if tag == 0 {
                    let cp = ((raw >> 2) & 0x1F_FFFF) as u32;
                    ch = if cp < 0xD800 { char::from_u32_unchecked(cp) } else { char::from_u32(cp).unwrap_or('\0') };
                } else if tag == 2 {
                    if !have_palette {
                        ghostty_terminal_get(self.raw, GHOSTTY_TERMINAL_DATA_COLOR_PALETTE, palette.as_mut_ptr() as *mut c_void);
                        have_palette = true;
                    }
                    bg = Some(rgb(palette.assume_init_ref()[((raw >> 2) & 0xFF) as usize]));
                } else if tag == 3 {
                    let rc = ((raw >> 2) & 0xFF) as u32;
                    let gc = ((raw >> 10) & 0xFF) as u32;
                    let bc = ((raw >> 18) & 0xFF) as u32;
                    bg = Some((rc << 16) | (gc << 8) | bc);
                } else {
                    let mut n = 0usize;
                    if ghostty_grid_ref_graphemes(&r, codepoints.as_mut_ptr(), codepoints.len(), &mut n) == GHOSTTY_SUCCESS && n > 0 {
                        ch = char::from_u32(codepoints[0]).unwrap_or('\0');
                        let rest = &codepoints[1..n.min(codepoints.len())];
                        vs = if rest.contains(&0xFE0F) { EMOJI } else if rest.contains(&0xFE0E) { TEXT } else { 0 };
                    }
                }
                let (flags, fg) = if sid != 0 {
                    if sid != last_sid {
                        let slot = (sid as usize) & 15;
                        let entry = scache[slot];
                        last_style = if entry.sid == sid {
                            (entry.flags, (entry.fg != u32::MAX).then_some(entry.fg), (entry.bg != u32::MAX).then_some(entry.bg))
                        } else {
                            if !have_palette {
                                ghostty_terminal_get(self.raw, GHOSTTY_TERMINAL_DATA_COLOR_PALETTE, palette.as_mut_ptr() as *mut c_void);
                                have_palette = true;
                            }
                            let mut style: GhosttyStyle = std::mem::zeroed();
                            let resolved = if ghostty_grid_ref_style(&r, &mut style) == GHOSTTY_SUCCESS {
                                resolve_style(&style, palette.assume_init_ref(), bold_bright)
                            } else {
                                (0, None, None)
                            };
                            scache[slot] = StyleSlot {
                                tag: 1,
                                sid,
                                flags: resolved.0,
                                fg: resolved.1.unwrap_or(u32::MAX),
                                bg: resolved.2.unwrap_or(u32::MAX),
                            };
                            resolved
                        };
                        last_sid = sid;
                    }
                    if last_style.2.is_some() {
                        bg = last_style.2;
                    }
                    (last_style.0, last_style.1)
                } else {
                    (0, None)
                };
                row.push(Cell { ch, vs, fg, bg, flags, selected: false });
            }
        }
    }

    /// Fast character-only extraction of screen row `y` (used by `prompt_read`),
    /// resolving the Ghostty page once at column 0 and sweeping `r.x = 0..actual_cols`.
    pub fn screen_row_chars(&self, y: u64, cols: u16, out: &mut Vec<char>) {
        out.clear();
        out.reserve(cols as usize);
        unsafe {
            let Some((mut r, actual_cols, contiguous)) = self.resolve_row_start(y, cols) else {
                return;
            };
            for x in 0..actual_cols {
                if contiguous {
                    r.x = x;
                } else {
                    let point = screen_point((x, y));
                    if ghostty_terminal_grid_ref(self.raw, point, &mut r) != GHOSTTY_SUCCESS {
                        break;
                    }
                }
                let mut raw: GhosttyCell = 0;
                let ch = if ghostty_grid_ref_cell(&r, &mut raw) == GHOSTTY_SUCCESS && (raw & 0x3) < 2 {
                    let cp = ((raw >> 2) & 0x1F_FFFF) as u32;
                    if cp != 0 {
                        if cp < 0xD800 { char::from_u32_unchecked(cp) } else { char::from_u32(cp).unwrap_or(' ') }
                    } else {
                        ' '
                    }
                } else {
                    ' '
                };
                out.push(ch);
            }
        }
    }
}

/// A place by its row in the scrollback and screen together.
fn screen_point((x, y): (u16, u64)) -> GhosttyPoint {
    GhosttyPoint { tag: GHOSTTY_POINT_TAG_SCREEN, value: GhosttyPointValue { coordinate: GhosttyPointCoordinate { x, y: y as u32 } } }
}

#[inline]
fn hash_palette_raw(palette: &[GhosttyColorRgb; 256]) -> u64 {
    // SAFETY: `GhosttyColorRgb` is 3 `u8`s (256 * 3 = 768 bytes = 96 `u64` words).
    let bytes = unsafe { std::slice::from_raw_parts(palette.as_ptr() as *const u8, std::mem::size_of_val(palette)) };
    let mut h0: u64 = 0xcbf29ce484222325;
    let mut h1: u64 = 0x9e3779b97f4a7c15;
    let mut i = 0usize;
    while i + 16 <= bytes.len() {
        let w0 = unsafe { (bytes.as_ptr().add(i) as *const u64).read_unaligned() };
        let w1 = unsafe { (bytes.as_ptr().add(i + 8) as *const u64).read_unaligned() };
        h0 = (h0 ^ w0).wrapping_mul(0x100000001b3);
        h1 = (h1 ^ w1).wrapping_mul(0x100000001b3);
        i += 16;
    }
    while i < bytes.len() {
        h0 = (h0 ^ bytes[i] as u64).wrapping_mul(0x100000001b3);
        i += 1;
    }
    h0 ^ h1.rotate_left(31)
}

#[inline]
fn hash_raw_cells(raw_cells: &[u64]) -> (u64, bool, bool) {
    const P: u64 = 0x100000001b3;
    let mut h0: u64 = 0xcbf29ce484222325 ^ (raw_cells.len() as u64);
    let mut h1: u64 = 0x9e3779b97f4a7c15;
    let mut h2: u64 = 0x517cc1b727220a95;
    let mut h3: u64 = 0x2545f4914f6cdd1d;
    let mut style_or: u64 = 0;
    let mut grapheme_bits: u64 = 0;
    let mut i = 0usize;
    let n = raw_cells.len();
    while i + 4 <= n {
        let r0 = raw_cells[i];
        let r1 = raw_cells[i + 1];
        let r2 = raw_cells[i + 2];
        let r3 = raw_cells[i + 3];
        h0 = (h0 ^ r0).wrapping_mul(P);
        h1 = (h1 ^ r1).wrapping_mul(P);
        h2 = (h2 ^ r2).wrapping_mul(P);
        h3 = (h3 ^ r3).wrapping_mul(P);
        style_or |= r0 | r1 | r2 | r3;
        grapheme_bits |= (r0 & !(r0 >> 1)) | (r1 & !(r1 >> 1)) | (r2 & !(r2 >> 1)) | (r3 & !(r3 >> 1));
        i += 4;
    }
    while i < n {
        let raw = raw_cells[i];
        h0 = (h0 ^ raw).wrapping_mul(P);
        style_or |= raw;
        grapheme_bits |= raw & !(raw >> 1);
        i += 1;
    }
    let h = h0 ^ h1.rotate_left(17) ^ h2.rotate_left(31) ^ h3.rotate_left(47);
    (h, (grapheme_bits & 1) != 0, ((style_or >> 26) & 0xFFFF) != 0)
}

#[inline]
unsafe fn resolve_style(style: &GhosttyStyle, palette: &[GhosttyColorRgb; 256], bold_bright: bool) -> (u16, Option<Rgb>, Option<Rgb>) {
    let fg = match style.fg_color.tag as u32 {
        GHOSTTY_STYLE_COLOR_PALETTE => {
            let mut idx = style.fg_color.value.palette as usize;
            if bold_bright && style.flags & BOLD != 0 && idx < 8 {
                idx += 8;
            }
            Some(rgb(palette[idx]))
        }
        GHOSTTY_STYLE_COLOR_RGB => Some(rgb(style.fg_color.value.rgb)),
        _ => None,
    };
    let bg = match style.bg_color.tag as u32 {
        GHOSTTY_STYLE_COLOR_PALETTE => Some(rgb(palette[style.bg_color.value.palette as usize])),
        GHOSTTY_STYLE_COLOR_RGB => Some(rgb(style.bg_color.value.rgb)),
        _ => None,
    };
    (style.flags, fg, bg)
}

#[inline]
fn mix_style_hash(mut h: u64, sid: u16, flags: u16, fg: Option<Rgb>, bg: Option<Rgb>) -> u64 {
    let packed = (sid as u64) | ((flags as u64) << 16);
    h = (h ^ packed).wrapping_mul(0x100000001b3);
    let fg_v = fg.map_or(u64::MAX, |c| c as u64);
    h = (h ^ fg_v).wrapping_mul(0x100000001b3);
    let bg_v = bg.map_or(u64::MAX, |c| c as u64);
    (h ^ bg_v).wrapping_mul(0x100000001b3)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn term() -> Terminal {
        Terminal::new(80, 24, 100, Theme::by_name("dark"), Box::new(|_| {}))
    }

    fn key(t: &mut Terminal, key: GhosttyKey, mods: u32, text: &str, unshifted: char) -> Vec<u8> {
        t.encode_key(key, mods as u16, GHOSTTY_KEY_ACTION_PRESS, text, unshifted as u32)
    }

    /// Rows in the scrollback are selected as those on the screen are: a
    /// pane taller than its terminal shows them over its top.
    #[test]
    fn rows_over_the_top_of_the_screen_can_be_selected() {
        let mut t = term();
        for i in 0..60 {
            t.write(format!("line {i} here\r\n").as_bytes());
        }
        let (_, offset, _) = t.scrollbar();
        assert!(offset > 10);
        let first = offset - 3;
        t.select_rows((5, first), (3, offset + 1));
        assert_eq!(t.selection_text().unwrap(), format!("{first} here\nline {} here\nline {} here\nline {offset} here\nline", first + 1, first + 2));
        // Which of their cells are, to be drawn so.
        let mut row = Vec::new();
        t.screen_row(first, 80, &mut row);
        t.mark_selected(first, &mut row);
        assert!(!row[4].selected && row[5].selected && row[10].selected);
        assert!(t.selected_at((0, first + 1)) && !t.selected_at((0, first - 1)));
        // A word, and a line.
        t.select_word((6, first));
        assert_eq!(t.selection_text().unwrap(), first.to_string());
        t.select_line((2, first));
        assert_eq!(t.selection_text().unwrap(), format!("line {first} here"));
        t.clear_selection();
        assert!(!t.selected_at((2, first)));
    }

    /// What a program asks of you reaches jot: the bell, a desktop notice
    /// (OSC 9, OSC 777, as Claude Code sends), and Rex's program status
    /// (OSC 7501) are events.
    #[test]
    fn a_program_asking_for_you_is_heard() {
        let mut t = term();
        t.write(b"\x07");
        t.write(b"\x1b]9;Allow cargo publish?\x07");
        t.write(b"\x1b]777;notify;Claude Code;Waiting for input\x07");
        let ev = t.take_events();
        assert!(ev.contains(&ShellEvent::Bell), "{ev:?}");
        assert!(ev.iter().any(|e| matches!(e, ShellEvent::Notify(_, b) if b == "Allow cargo publish?")), "{ev:?}");
        assert!(ev.iter().any(|e| matches!(e, ShellEvent::Notify(t, b) if t == "Claude Code" && b == "Waiting for input")), "{ev:?}");
    }

    /// A shell's marks come with where the cursor was as each came, not
    /// where it is after the rest of the chunk: a two-line prompt, the
    /// command, its output and the next prompt all in one write.
    #[test]
    fn each_mark_knows_its_row() {
        let mut t = term();
        t.write(b"\x1b]133;A\x07-(12:00 host ~)-\r\n# \x1b]133;B\x07ls -l\r\n\x1b]133;C\x07one\r\ntwo\r\n\x1b]133;D;0\x07\x1b]133;A\x07-(12:01 host ~)-\r\n# ");
        let at: Vec<_> = t.take_events_at().into_iter().map(|(_, at)| at).collect();
        assert_eq!(at, vec![Some((0, 0)), Some((2, 1)), Some((0, 2)), Some((0, 4)), Some((0, 4))]);
    }

    /// With the kitty keyboard protocol on (nvim turns it on), a key that
    /// Shift makes text of goes as that text: `:` is `:`, not Shift ;
    /// (CSI 59;2u), which nvim took for <S-;> and :wq never began.
    #[test]
    fn kitty_shifted_text_is_text() {
        let mut t = term();
        t.write(b"\x1b[>1u");
        assert_eq!(key(&mut t, GHOSTTY_KEY_SEMICOLON, GHOSTTY_MODS_SHIFT, ":", ';'), b":");
        assert_eq!(key(&mut t, GHOSTTY_KEY_A, GHOSTTY_MODS_SHIFT, "A", 'a'), b"A");
        assert_eq!(key(&mut t, GHOSTTY_KEY_DIGIT_1, GHOSTTY_MODS_SHIFT, "!", '1'), b"!");
        assert_eq!(key(&mut t, GHOSTTY_KEY_Q, 0, "q", 'q'), b"q");
        // Ctrl is still told: Ctrl Shift a is a key, not text.
        assert_eq!(key(&mut t, GHOSTTY_KEY_A, GHOSTTY_MODS_CTRL | GHOSTTY_MODS_SHIFT, "", 'a'), b"\x1b[97;6u");
        // Shift with a key that makes no text stays Shift.
        assert_eq!(key(&mut t, GHOSTTY_KEY_TAB, GHOSTTY_MODS_SHIFT, "", '\0'), b"\x1b[9;2u");
    }

    /// Without it, as before.
    #[test]
    fn legacy_keys_unchanged() {
        let mut t = term();
        assert_eq!(key(&mut t, GHOSTTY_KEY_SEMICOLON, GHOSTTY_MODS_SHIFT, ":", ';'), b":");
        assert_eq!(key(&mut t, GHOSTTY_KEY_ENTER, 0, "\r", '\0'), b"\r");
        assert_eq!(key(&mut t, GHOSTTY_KEY_TAB, GHOSTTY_MODS_SHIFT, "", '\0'), b"\x1b[Z");
    }

    #[test]
    fn raw_cell_decoder_matches_c_api_and_scroll_cache() {
        let mut t = Terminal::new(80, 20, 200, Theme::by_name("dark"), Box::new(|_| {}));
        // Mix of plain ASCII, bold-bright, 256-color, truecolor RGB, italic, underline, strike,
        // inverse, emoji with VS16, text with VS15, bg-only erased cells, and selection.
        t.write(b"\x1b[1;31mBoldRed\x1b[0m \x1b[38;5;75;48;5;236mPal256\x1b[0m \x1b[38;2;10;200;50;48;2;40;50;60mTrueRGB\x1b[0m\r\n");
        t.write("Emoji \u{2764}\u{FE0F} Text \u{2764}\u{FE0E} \x1b[3;4;7;9mStyled\x1b[0m \x1b[48;5;21m   \x1b[K\r\n".as_bytes());
        t.write(b"\x1b[48;2;12;34;56m\x1b[K\r\n");
        t.select((2, 0), (12, 1));
        t.update();

        // Reference extraction via C API cell iterator.
        let mut expected: Vec<Vec<Cell>> = Vec::new();
        unsafe {
            ghostty_render_state_get(t.render, GHOSTTY_RENDER_STATE_DATA_ROW_ITERATOR, &mut t.rows as *mut _ as *mut c_void);
            let mut colors: GhosttyRenderStateColors = std::mem::zeroed();
            colors.size = std::mem::size_of::<GhosttyRenderStateColors>();
            ghostty_render_state_get(t.render, GHOSTTY_RENDER_STATE_DATA_COLORS, &mut colors as *mut _ as *mut c_void);
            let palette = &colors.palette;
            let mut codepoints = [0u32; 16];
            while ghostty_render_state_row_iterator_next(t.rows) {
                let mut rsel = GhosttyRenderStateRowSelection { size: std::mem::size_of::<GhosttyRenderStateRowSelection>(), start_x: 0, end_x: 0 };
                let sel_range = (ghostty_render_state_row_get(t.rows, GHOSTTY_RENDER_STATE_ROW_DATA_SELECTION, &mut rsel as *mut _ as *mut c_void) == GHOSTTY_SUCCESS)
                    .then_some((rsel.start_x, rsel.end_x));
                ghostty_render_state_row_get(t.rows, GHOSTTY_RENDER_STATE_ROW_DATA_CELLS, &mut t.cells as *mut _ as *mut c_void);
                let mut row = Vec::new();
                let mut col: u16 = 0;
                while ghostty_render_state_row_cells_next(t.cells) {
                    let mut buf = GhosttyCodepointBuffer { ptr: codepoints.as_mut_ptr(), cap: codepoints.len(), len: 0 };
                    let mut styled = false;
                    ghostty_render_state_row_cells_get(t.cells, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_GRAPHEMES_BUF, &mut buf as *mut _ as *mut c_void);
                    ghostty_render_state_row_cells_get(t.cells, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_HAS_STYLING, &mut styled as *mut bool as *mut c_void);
                    let mut cell = Cell::default();
                    if buf.len > 0 {
                        let n = buf.len.min(buf.cap);
                        cell.ch = char::from_u32(codepoints[0]).unwrap_or('\0');
                        if n > 1 {
                            let rest = &codepoints[1..n];
                            cell.vs = if rest.contains(&0xFE0F) { EMOJI } else if rest.contains(&0xFE0E) { TEXT } else { 0 };
                        }
                    }
                    if styled {
                        let mut style: GhosttyStyle = std::mem::zeroed();
                        ghostty_render_state_row_cells_get(t.cells, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_STYLE, &mut style as *mut _ as *mut c_void);
                        let (f, fg, bg) = resolve_style(&style, palette, t.bold_bright);
                        cell.flags = f;
                        cell.fg = fg;
                        cell.bg = bg;
                    }
                    if cell.bg.is_none() && buf.len == 0 {
                        let mut c = GhosttyColorRgb { r: 0, g: 0, b: 0 };
                        if ghostty_render_state_row_cells_get(t.cells, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_BG_COLOR, &mut c as *mut _ as *mut c_void) == GHOSTTY_SUCCESS {
                            cell.bg = Some(rgb(c));
                        }
                    }
                    if let Some((sx, ex)) = sel_range {
                        cell.selected = col >= sx && col <= ex;
                    }
                    row.push(cell);
                    col += 1;
                }
                expected.push(row);
            }
        }

        // Fast raw-cell extraction
        let mut actual: Vec<Vec<Cell>> = Vec::new();
        let mut buf = Vec::new();
        t.rows(true, &[], &mut buf, |_y, cells, _| actual.push(cells.to_vec()));
        assert_eq!(actual.len(), expected.len());
        for (y, (a, e)) in actual.iter().zip(&expected).enumerate() {
            assert_eq!(a.len(), e.len(), "row {y} len");
            for (x, (ac, ec)) in a.iter().zip(e).enumerate() {
                assert_eq!((ac.ch, ac.vs, ac.fg, ac.bg, ac.flags, ac.selected), (ec.ch, ec.vs, ec.fg, ec.bg, ec.flags, ec.selected), "mismatch at ({x}, {y})");
            }
        }

        // Verify fast screen_row() matches C API extraction on all rows (ignoring selection).
        let mut srow = Vec::new();
        for (y, exp_row) in expected.iter().enumerate() {
            t.screen_row(y as u64, 80, &mut srow);
            assert_eq!(srow.len(), exp_row.len(), "screen_row len y={y}");
            for (x, (ac, ec)) in srow.iter().zip(exp_row).enumerate() {
                assert_eq!((ac.ch, ac.vs, ac.fg, ac.bg, ac.flags), (ec.ch, ec.vs, ec.fg, ec.bg, ec.flags), "screen_row mismatch at ({x}, {y})");
            }
        }

        // Verify scroll-blit detects exact delta=+2 when 2 lines scroll in and only draws 2 rows.
        t.clear_selection();
        for i in 0..30 {
            t.write(format!("line {i:03} content\r\n").as_bytes());
        }
        let mut cache = ScrollCache::default();
        let dirty = t.update();
        let mut drawn_init = 0usize;
        t.rows_smart(true, true, dirty, &[], &mut cache, &mut buf, |ev, _| {
            if matches!(ev, RowEvent::Row { .. }) {
                drawn_init += 1;
            }
        });
        assert_eq!(drawn_init, 20);

        // Scroll up by 2 lines via new output
        t.write(b"new line A\r\nnew line B\r\n");
        let dirty2 = t.update();
        let mut got_delta = 0isize;
        let mut drawn_scroll = Vec::new();
        t.rows_smart(false, true, dirty2, &[], &mut cache, &mut buf, |ev, _| match ev {
            RowEvent::Scroll(d) => got_delta = d,
            RowEvent::Row { y, .. } => drawn_scroll.push(y),
        });
        assert_eq!(got_delta, 2, "expected scroll up by 2 rows");
        assert!(drawn_scroll.len() <= 3, "expected only newly exposed rows drawn, got {drawn_scroll:?}");

        // Viewport scroll down (older history) by 3 lines
        t.scroll(-3);
        let dirty3 = t.update();
        let mut got_delta3 = 0isize;
        let mut drawn_scroll3 = Vec::new();
        t.rows_smart(false, true, dirty3, &[], &mut cache, &mut buf, |ev, _| match ev {
            RowEvent::Scroll(d) => got_delta3 = d,
            RowEvent::Row { y, .. } => drawn_scroll3.push(y),
        });
        assert_eq!(got_delta3, -3, "expected scroll down by 3 rows");
        assert_eq!(drawn_scroll3, vec![0, 1, 2], "expected only top 3 rows drawn");
    }

    #[test]
    fn unpack_kitty_pixels_matches_scalar_reference_bit_for_bit() {
        let argb = |r: u8, g: u8, b: u8, a: u8| (u32::from(a) << 24) | (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b);
        for len in [0usize, 1, 3, 7, 8, 9, 31, 32, 33, 137] {
            let rgba: Vec<u8> = (0..len * 4).map(|i| ((i * 53 + 11) & 0xFF) as u8).collect();
            let got = unpack_kitty_pixels(&rgba, GHOSTTY_KITTY_IMAGE_FORMAT_RGBA).unwrap();
            let exp: Vec<u32> = rgba.chunks_exact(4).map(|p| argb(p[0], p[1], p[2], p[3])).collect();
            assert_eq!(got, exp, "RGBA mismatch len={len}");

            let rgb: Vec<u8> = (0..len * 3).map(|i| ((i * 29 + 7) & 0xFF) as u8).collect();
            let got = unpack_kitty_pixels(&rgb, GHOSTTY_KITTY_IMAGE_FORMAT_RGB).unwrap();
            let exp: Vec<u32> = rgb.chunks_exact(3).map(|p| argb(p[0], p[1], p[2], 255)).collect();
            assert_eq!(got, exp, "RGB mismatch len={len}");

            let ga: Vec<u8> = (0..len * 2).map(|i| ((i * 17 + 3) & 0xFF) as u8).collect();
            let got = unpack_kitty_pixels(&ga, GHOSTTY_KITTY_IMAGE_FORMAT_GRAY_ALPHA).unwrap();
            let exp: Vec<u32> = ga.chunks_exact(2).map(|p| argb(p[0], p[0], p[0], p[1])).collect();
            assert_eq!(got, exp, "GRAY_ALPHA mismatch len={len}");

            let gray: Vec<u8> = (0..len).map(|i| ((i * 13 + 5) & 0xFF) as u8).collect();
            let got = unpack_kitty_pixels(&gray, GHOSTTY_KITTY_IMAGE_FORMAT_GRAY).unwrap();
            let exp: Vec<u32> = gray.iter().map(|&g| argb(g, g, g, 255)).collect();
            assert_eq!(got, exp, "GRAY mismatch len={len}");
        }
    }

    #[test]
    fn fast_mark_selected_and_selected_at_match_c_api() {
        let mut t = term();
        for i in 0..80 {
            t.write(format!("row {i:03} abcdefghijklmnopqrstuvwxyz 0123456789\r\n").as_bytes());
        }
        let (_, offset, _) = t.scrollbar();
        // Test forward multi-line, reverse multi-line, and single-line selections.
        for &(from, to) in &[
            ((5u16, offset - 3), (12u16, offset + 2)),
            ((12u16, offset + 2), (5u16, offset - 3)),
            ((4u16, offset), (18u16, offset)),
            ((18u16, offset), (4u16, offset)),
        ] {
            t.select_rows(from, to);
            let mut sel: GhosttySelection = unsafe { std::mem::zeroed() };
            assert_eq!(unsafe { ghostty_terminal_get(t.raw, GHOSTTY_TERMINAL_DATA_SELECTION, &mut sel as *mut _ as *mut c_void) }, GHOSTTY_SUCCESS);
            let mut row = Vec::new();
            for y in (offset - 4)..=(offset + 3) {
                t.screen_row(y, 80, &mut row);
                t.mark_selected(y, &mut row);
                for x in 0..80u16 {
                    let mut expected = false;
                    let ok = unsafe { ghostty_terminal_selection_contains(t.raw, &sel, screen_point((x, y)), &mut expected) == GHOSTTY_SUCCESS && expected };
                    assert_eq!(row[x as usize].selected, ok, "mark_selected mismatch ({x},{y}) for {from:?}..{to:?}");
                    assert_eq!(t.selected_at((x, y)), ok, "selected_at mismatch ({x},{y}) for {from:?}..{to:?}");
                }
            }
        }
        t.clear_selection();
        assert!(!t.selected_at((5, offset)));
    }
}
