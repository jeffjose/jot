//! The window: workspaces of panes, each pane a program on a terminal of
//! its own, with screen's keys to split, move between and close them.

use std::collections::HashMap;
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

use softbuffer::{Context, Surface};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoopProxy};
use winit::keyboard::{KeyCode, ModifiersState, PhysicalKey};
#[cfg(not(target_os = "android"))]
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
use winit::window::{CursorIcon, Window, WindowId};

use crate::canvas::{mix, Canvas};
use crate::font::Fonts;
use crate::layout::{neighbour, Divider, Dir, Node, PaneId, Rect};
use crate::persist::{self, Config, Session, Start, WorkspaceSpec};
use crate::pty::{self, Output, Pty};
use crate::theme::Theme;
use crate::vt::{self, sys, Cell, Terminal};

mod overlay;
pub(crate) mod automate;
mod bar;
mod behind;
mod jobrow;
mod commands;
mod copymode;
#[cfg(test)]
pub(crate) mod editor;
#[cfg(not(test))]
mod editor;
mod edges;
mod titlebar;
mod info;
mod dnd;
mod find;
#[cfg(test)]
pub(crate) mod links;
#[cfg(not(test))]
mod links;
mod away;
mod textsize;
mod ghost;
mod phone;
pub(crate) mod quake;
mod float;
mod foot;
mod minimize;
mod projects;
mod switcher;
pub(crate) use projects::told_for;
pub(crate) use projects::workspace_marks;
pub(crate) use machines::solar_icon;
mod mouse;
mod popout;
mod restore;
mod roamer;
mod panel;
mod keep_page;
mod settings;
mod settings_page;
mod slash;
mod sidebar;
mod sidelist;
mod inline;
mod scrollbar;
mod shared;
mod terminals;
mod tooltip;
mod space;
#[cfg(test)]
pub(crate) mod card;
#[cfg(not(test))]
mod card;
mod draft;
mod recent;
mod toast;
#[cfg(test)]
pub(crate) mod watch;
#[cfg(not(test))]
mod watch;
mod activity;
mod machines;
mod transfers;
mod chipdrag;
mod browser;
mod chipmenu;
#[cfg(test)]
pub(crate) mod promptchips;
#[cfg(not(test))]
mod promptchips;
mod pathmode;
#[cfg(test)]
pub(crate) mod places;
#[cfg(not(test))]
mod places;
mod agent;
mod ports;
mod clips;
pub(crate) mod finder;
mod hosts;
mod looks;
mod chip;
mod update;
pub(crate) mod ease;
mod guess;
mod histpop;
mod appear;
mod jobcard;
mod quickbar;
mod splitpop;
mod tools;
#[cfg(target_arch = "wasm32")]
mod web;

/// How long a pane's header says its last command ended (✓ 2:07) before
/// it folds to the ⌄.
const DONE_FOR: Duration = Duration::from_secs(5);

// Colors from Radix, as the screen setup has them.
const STATUS_BG: u32 = 0x111111;
const STATUS_FG: u32 = 0xB4B4B4;
const CURRENT_BG: u32 = 0x30A46C; // green 9
const CURRENT_FG: u32 = 0x0E1512;
const BADGE_BG: u32 = 0x8EC8F6; // blue 7
const BADGE_FG: u32 = 0x113264;
const ACTIVITY: u32 = 0xFFCA16; // amber
const BELL: u32 = 0xFF9592; // red 11
const ROAM_BG: u32 = 0x6E56CF; // violet 9
/// How long the window must keep a size before the GPU is set up for it;
/// until then frames go up the CPU's way, as jog does with its videos.
const RESIZE_SETTLE: Duration = Duration::from_millis(200);
/// How long the window keeps a size before its programs are told it.
const SIZE_SETTLE: Duration = Duration::from_millis(150);

pub struct Pane {
    // The terminal is dropped before the PTY its replies are written to.
    term: Terminal,
    pty: Pty,
    /// The command it was started with, "" for the shell: what is saved.
    cmd: String,
    /// Where its text goes: its grid's top left cell at its top left. As
    /// `view` when the terminal is the pane's size; when it is another
    /// window's, moved down under rows from its scrollback (the pane taller)
    /// or up and left past `view` so that its cursor and last rows are in it
    /// (the pane smaller). See draw_pane.
    content: Rect,
    /// The room inside its rectangle its text has.
    view: Rect,
    rect: Rect,
    cols: u16,
    rows: u16,
    /// The size this window lays it out at, and tells the session.
    /// Its terminal is the size the session says (`cols`, `rows`): another
    /// window's, while that one was typed into last.
    want: (u16, u16),
    /// Every row to be drawn, not only the ones that changed.
    full: bool,
    /// Where the cursor was drawn, column and row, if it was.
    cursor_was: Option<(u16, u16)>,
    /// The theme its terminal has: its workspace's, or the settings'.
    theme: &'static Theme,
    caption: String,
    /// Wrote something while its workspace was not shown.
    activity: bool,
    /// When it started: what it prints at first, its prompt, is not news.
    started: Instant,
    /// When its size last changed: what it prints just after, a shell such
    /// as tcsh drawing its prompt again, is not news either.
    resized: Instant,
    /// A size the pane has here that its program has not been told yet:
    /// the window is being resized (see size_settle).
    untold: Option<(u16, u16)>,
    /// The characters of each row as last drawn, to find links in.
    lines: Vec<Vec<char>>,
    /// And of those drawn over its terminal's top, from the scrollback.
    above: Vec<Vec<char>>,
    /// What the shell's marks have told of its commands.
    shell: commands::Shell,
    /// A picture has been sent to it (kitty graphics): only then are its
    /// pictures looked for, each frame.
    has_images: bool,
    /// Text to be printed into its terminal, by jot, as /info is.
    print: Option<info::Print>,
    /// Its output written to a file too (/tee), and its command's lines
    /// filtered (/filter).
    tee: Option<watch::Tee>,
    filter: Option<watch::Filter>,
    /// The last line it printed, for its row when minimized.
    last_line: String,
    /// Commands pinned to its top, and how far their strip is scrolled.
    /// The title the program running in it set (Claude Code its session's
    /// name), while it runs: what it is named by, everywhere.
    program_title: Option<String>,
    /// The TCP ports its programs listen on, a machine here's (ports.rs).
    ports: Vec<u16>,
    /// Per-row identity/content cache for exact scroll-blitting.
    scroll_cache: vt::ScrollCache,
    /// True when GPU VRAM scroll-copy shifted this pane's pixels on the GPU
    /// without running the 33 MB CPU `scroll_rect` memmove; cleared on next full
    /// pane paint or whenever an overlay/scrollbar/snapshot needs CPU pixels.
    pub(super) canvas_stale: bool,
    /// When it last printed: a key typed soon after, at a line's start, is
    /// for the command line, not the command (jobrow.rs).
    pub(super) printed: Instant,
    /// The height its command line and job row had when it was laid out.
    pub(super) bar_h: i32,
    /// Another window gives its terminal its size (typed into last there):
    /// this one asks, and draws it at the size the session says.
    pub(super) theirs: bool,
    /// The foreground process group as the session last said it, and
    /// since when: how long a program found without the shell's marks has
    /// run (tcsh's, a script), for its header's clock.
    pub(super) fg_since: (i32, Instant),
    /// Its header alone to be drawn again (its clock moved on), not the
    /// whole pane.
    pub(super) caption_due: bool,
    /// Where ssh typed in it took its rows to another machine (away.rs).
    pub(super) logins: Vec<away::Login>,
    /// Its text, steps from the window's (textsize.rs); 0 the window's.
    pub(super) font_step: i32,
    /// Its header had a clock at the last tick: drawn once more when it
    /// has none, the command done.
    pub(super) clocked: bool,
    /// What is typed, shown before it is answered (guess.rs).
    pub(super) guess: guess::Guess,
}

/// What a pane is doing, as its header says it (App::pane_doing).
struct Doing {
    mark: Option<char>,
    words: String,
    /// Back at the prompt: whether the last command worked.
    ok: Option<bool>,
    took: String,
    /// A program the pane is (vim, claude, anything full screen): named at
    /// the header's left with its mark. Else a command the terminal runs
    /// (a script, echo): the terminal's mark stays, the command at the
    /// right with its clock.
    program: bool,
}

/// A pane closed, to bring back.
struct Closed {
    workspace: String,
    near: Option<(PaneId, Dir, bool)>,
    cmd: String,
    cwd: PathBuf,
    /// Its machine and its name in that machine's session: it runs on
    /// there, to be brought back as it is.
    pane: Option<(usize, u64)>,
}

pub struct Workspace {
    /// Its name in the session, which shares it with the other windows,
    /// and the change there this window's is of (0: not shared yet).
    id: u64,
    rev: u64,
    /// The machine whose session shares it: where it was made. Its
    /// terminals can be on any.
    home: usize,
    name: String,
    root: Node,
    focus: PaneId,
    zoom: Option<PaneId>,
    /// Its own accent and theme, by name, over the ones in the settings.
    accent: Option<String>,
    theme: Option<String>,
    on_open: Option<String>,
    on_focus: Option<String>,
    /// What is typed goes to every pane in it.
    broadcast: bool,
    /// Panes clicked out of what is typed into, while broadcasting.
    left_out: Vec<PaneId>,
    /// Panes shrunk to a row at the top, out of the layout but running;
    /// each with where it was, to go back there.
    minimized: Vec<PaneId>,
    /// Panes made into empty space: room only, no shell, no focus.
    spaces: Vec<PaneId>,
    /// Its panes listed under it in the sidebar (kept in saved sessions;
    /// the sidebar lists terminals flat now).
    #[allow(dead_code)]
    open: bool,
    /// Its layout as last saved: the terminals (by base id, whatever view
    /// shows them) and how they are split; sizes are each window's own.
    /// What Revert brings back (see draft.rs). None until it is first set.
    saved: Option<Node>,
    /// Its mark and its color (with none of its own), given once and kept
    /// (WorkspaceSpec::mark, tint; looks.rs).
    mark: Option<u32>,
    tint: Option<String>,
}

enum Drag {
    /// The sidebar's edge, to make it wider or narrower, or tuck it away.
    Sidebar,
    /// The line between the sidebar's workspaces and its terminals.
    SideSplit,
    /// A sidebar scrollbar's thumb: the workspaces' or the terminals', held
    /// this far below its top.
    SideBar { ws: bool, grab: i32 },
    Divider(Divider),
    /// Text, from a cell: its column, and its row of the scrollback and
    /// screen together (see App::text_at).
    Select { pane: PaneId, from: (u16, u64) },
    Pane(dnd::Carry),
    /// A terminal's row in the sidebar, held or dragged onto a pane.
    Side(sidebar::SideCarry),
    /// The quake window's grip, for its height.
    QuakeGrip,
    /// A side of the quake window (true the left), held to drag.
    QuakeSide(bool),
    /// A pane's scrollbar, held where it was grabbed (from its top).
    Scroll { pane: PaneId, grab: i32 },
    /// The line between the roamer and the panes.
    Roam,
}

pub struct App {
    config: Config,
    proxy: EventLoopProxy<()>,
    rx: Receiver<Output>,
    /// Set while a wake is on its way, so a burst of output wakes the
    /// window once.
    woken: Arc<AtomicBool>,
    /// The GPU the main window is drawn with, when there is one: before
    /// the window, so that it goes first.
    gpu: Option<crate::gpu::Gpu>,
    /// Background GPU adapter/device initialization result (arrives after first CPU frame).
    gpu_rx: Option<Receiver<Option<crate::gpu::GpuReady>>>,
    /// Display handle held until frame #1 has been presented, then handed to
    /// the background GPU init thread so Vulkan driver loading never contends
    /// with frame #1.
    gpu_display: Option<winit::event_loop::OwnedDisplayHandle>,
    window: Option<Rc<Window>>,
    surface: Option<Surface<Rc<Window>, Rc<Window>>>,
    canvas: Canvas,
    fonts: Box<Fonts>,
    font_size: f32,
    /// The window where it was and how large while not maximized, in
    /// pixels: what is kept for it while it is.
    normal: Option<(i32, i32, u32, u32)>,
    /// Where to open the window and how large: as the session had it for
    /// the workspaces taken up, else as the last window was left.
    start_window: Option<persist::WindowState>,
    scale: f32,
    theme: &'static Theme,
    /// The color of what is picked out: the pane you are in, menus.
    accent: u32,
    /// The accent and theme now: the current workspace's own, else the
    /// settings'. What is drawn takes these.
    cur_accent: u32,
    cur_theme: &'static Theme,
    panes: HashMap<PaneId, Pane>,
    workspaces: Vec<Workspace>,
    current: usize,
    /// The roamer: terminals of no workspace (roamer.rs).
    roamer: roamer::Roamer,
    dividers: Vec<Divider>,
    /// The divider under the pointer or dragged: its line in the accent,
    /// to show it can be grabbed.
    divider_lit: Option<Rect>,
    /// The workspace switcher, while it is open.
    switcher: Option<switcher::Switcher>,
    /// The clipboard history, and its panel when it is up (clips.rs).
    clips: Option<clips::Store>,
    clips_panel: Option<clips::Panel>,
    /// Whose that is, those of the other views, the view last used, and the
    /// history's file as last read.
    clips_of: PaneId,
    clips_others: HashMap<PaneId, clips::Panel>,
    clips_used: PaneId,
    clips_seen: Option<std::time::SystemTime>,
    /// The history under a pane header's ⌄ (histpop.rs).
    histpop: Option<histpop::HistPop>,
    /// A running command's card, and when one is due: the pane, its chip
    /// (jobcard.rs).
    job_card: Option<jobcard::JobCard>,
    job_card_due: Option<(PaneId, Rect, Instant)>,
    /// The split button's row of the rest, and when it is due (splitpop.rs).
    split_pop: Option<splitpop::SplitPop>,
    split_pop_due: Option<(PaneId, Rect, Instant)>,
    /// The pane whose header the pointer is on (a narrow one shows its
    /// buttons then).
    hdr_over: Option<PaneId>,
    /// Whether fsprobe.rs wakes this window (its answers on network paths).
    probe_waker: bool,
    /// Each pane's Tools (tools/): shown or not, where, its tabs' state;
    /// where the shown ones are, what in them can be pressed; the pane whose
    /// field has the keys; the tab last used; the panes with news there.
    tools: HashMap<PaneId, tools::ToolsView>,
    tools_rects: HashMap<PaneId, Rect>,
    tools_hits: Vec<(Rect, PaneId, tools::Hit)>,
    tools_dirty: bool,
    tools_focus: Option<PaneId>,
    /// The line between a pane and its Tools, held (tools/).
    tools_drag: Option<PaneId>,
    /// Presses in a Tools field: when the last was, and how many in a row (tools/).
    tools_clicks: Option<(Instant, u8)>,
    tools_last: tools::Tab,
    tools_news: std::collections::HashSet<PaneId>,
    /// Commands run in the background for each pane, the timers set, the
    /// notes (tools/).
    bg_runs: HashMap<PaneId, Vec<tools::Run>>,
    timers: Vec<tools::Timer>,
    /// Last redraw instant for Background/Timers countdown ticking (throttles redraws).
    bg_draw_at: Option<Instant>,
    timers_loaded: bool,
    pane_notes: tools::Kept<tools::NoteStore>,
    /// The to-dos, one held to be moved, how those started with Claude were
    /// when last drawn (tools/todo.rs); which of jot's own panels is up
    /// (panel.rs).
    todos: tools::Kept<tools::TodoStore>,
    todo_drag: Option<tools::TodoDrag>,
    todo_said: Vec<(u64, u8)>,
    panel: tools::Kept<panel::Place>,
    /// When those lists were last looked at, which run of the session this
    /// is, the terminals brought back under new names (tools/scope.rs).
    lists_at: Instant,
    era: u64,
    /// What each terminal is called, as the sidebar says it (names_fresh).
    owner_names: HashMap<PaneId, (char, String, String)>,
    brought_back: Vec<(u64, u64)>,
    /// What the next pane made runs first, once: its shell after it.
    run_once: Option<String>,
    /// The quick bar (quickbar.rs): where it is shown and what is kept; the
    /// scripts found in folders, now and then; what can be pressed on the
    /// bars drawn, the one under the pointer.
    qbar: quickbar::QuickStore,
    qbar_found: HashMap<PathBuf, (Instant, Vec<String>)>,
    qbar_hits: Vec<(Rect, PaneId, quickbar::QHit)>,
    qbar_lit: Option<(PaneId, quickbar::QHit)>,
    /// Floating things coming into view: since when each has shown, and
    /// those drawn this frame (appear.rs).
    appear_at: HashMap<String, Instant>,
    appear_seen: Vec<String>,
    /// Each running command's load, sampled once a second (jobrow.rs).
    job_load: HashMap<PaneId, jobrow::Load>,
    /// The machine chip's panel (hosts.rs).
    hosts: Option<hosts::HostPanel>,
    /// The pane whose caption the pointer is on: its pencil and cog shown.
    caption_hover: Option<PaneId>,
    /// A theme hovered in a Theme submenu: shown on that pane while the
    /// menu is up.
    theme_preview: Option<(PaneId, &'static Theme)>,
    /// Everything to be drawn again: the layout changed.
    full: bool,
    /// The size the window was last given, taken up when the next frame
    /// is drawn: a drag at the window's edge sends sizes faster than
    /// frames go up, and each one taken up costs the GPU a new swapchain
    /// and every terminal a reflow, for a size never shown.
    resized: Option<(u32, u32)>,
    /// While the window is being resized, when the GPU is next set up for
    /// its size: a new swapchain for each size of a drag stalls each frame
    /// for several milliseconds, where the CPU puts the frame up in one.
    gpu_settle: Option<Instant>,
    /// While the window is being resized, when its programs are next told
    /// their size: each telling has every program draw itself again (a
    /// shell its prompt, Claude Code all it shows), so a drag tells them
    /// once, when it stops, the panes reflowing here meanwhile.
    size_settle: Option<Instant>,
    damage: Vec<Rect>,
    /// Vertical pixel scroll copies to execute in GPU VRAM before uploading damage.
    scroll_copies: Vec<crate::gpu::ScrollCopy>,
    mods: ModifiersState,
    pointer: (i32, i32),
    drag: Option<Drag>,
    /// The pane whose corner handle the pointer is over.
    handle_hover: Option<PaneId>,
    /// Slash commands being typed at a prompt.
    slash: Option<slash::Slash>,
    /// Chips on the line typed at a shell prompt (promptchips.rs).
    pchips: promptchips::State,
    /// A pane's own command line, open, and where its buttons are.
    bar: Option<bar::Bar>,
    bar_hits: Vec<(Rect, PaneId, bar::BarHit)>,
    /// Which of them the pointer is on, to light it.
    bar_lit: Option<usize>,
    /// A waiting command's item held, being dragged to another place (bar.rs).
    queue_drag: Option<(PaneId, usize)>,
    /// Where an open bar's slash commands rise from.
    bar_list_at: Option<(i32, i32)>,
    /// The runs whose next-command line was hidden (⌄): this run only, by
    /// its pane and when it started; the next command shows it again.
    job_hidden: std::collections::HashSet<(PaneId, Instant)>,
    /// The last press on a pane's header, for a double click (rename).
    caption_click: Option<(PaneId, Instant)>,
    /// Each job's processes and memory, and when they were read.
    job_stats: HashMap<PaneId, (Instant, String)>,
    /// When the job rows' clocks last moved on.
    job_clock: Instant,
    /// Where an open bar's text field is, and where its text starts;
    /// whether a drag in it is selecting; its last clicks, for double
    /// and triple ones.
    bar_field: Option<(Rect, i32)>,
    /// How the open line wraps: characters a line, where the first is drawn, line height.
    bar_wrap: (usize, i32, i32),
    /// Where the open command line is drawn, for a press in it or out.
    bar_area: Option<Rect>,
    bar_drag: bool,
    bar_clicks: Option<(Instant, u8)>,
    /// The MULTI tags on captions, to click, and the one the pointer is on.
    multi_tags: Vec<(Rect, PaneId, watch::Tag)>,
    multi_lit: Option<(PaneId, watch::Tag)>,
    /// The pane the pointer is over, which shows its floating buttons.
    float_pane: Option<PaneId>,
    /// Where its buttons are, and whether the pointer is on them.
    float_rect: Option<(PaneId, Rect)>,
    float_near: Option<bool>,
    /// The quake window (jot --quake) on screen.
    quake_shown: bool,
    /// The quake window's bar: what can be clicked on it, the one the
    /// pointer is on, and the height its grip has made so far.
    quake_hits: Vec<(Rect, quake::QuakeHit)>,
    quake_lit: Option<quake::QuakeHit>,
    /// The quake bar's tabs scrolled sideways: how far, how far they can go,
    /// where they are drawn, and the pane last brought into view (quake.rs).
    quake_scroll: i32,
    quake_scroll_max: i32,
    quake_strip: Rect,
    quake_tab_shown: Option<PaneId>,
    quake_drag_h: Option<(i32, i32)>,
    /// Names given to terminals, as the file every window shares holds them.
    term_names: Vec<(String, u64, String)>,
    /// Last modification timestamp of the `names` file (avoids re-reading every 3s).
    term_names_mtime: Option<std::time::SystemTime>,
    /// Each terminal's number, as screen numbers its windows: given when it
    /// is first seen (the lowest free), kept while it runs, whatever pane
    /// shows it.
    term_numbers: HashMap<(usize, u64), usize>,
    /// Each terminal's row as a pane here last showed it (name, what it
    /// runs, its dot): kept when no pane does, so that the row stays as it
    /// was instead of taking the session's word for it.
    term_seen: HashMap<(usize, u64), (String, Option<String>, u8)>,
    /// Terminals let go of here (none of its panes showing them now), and
    /// when: listed as free at once, before the session says so.
    let_go_at: Vec<(usize, u64, Instant)>,
    /// The last step (Alt , or Alt .): the pane, and the terminal on its way
    /// to it; and panes that took another's place, old and new.
    stepping: Option<(PaneId, (usize, u64))>,
    replaced: Vec<(PaneId, PaneId)>,
    /// The tooltip drawn: where its button is, and what it says.
    tip_shown: Option<(Rect, String)>,
    /// The tooltip waited for: its button, since when, and whether it shows at once (tooltip.rs).
    tip_wait: Option<(Rect, Instant, bool)>,
    /// When a tooltip was last up: another shown soon after (the pointer
    /// moving along a row of buttons) does not fade in again.
    tip_last: Option<Instant>,
    /// Where the pointer last pressed, and what it pressed there: no
    /// tooltip on that until the pointer has left it.
    tip_quiet: Option<(i32, i32)>,
    tip_quiet_at: Option<Rect>,
    /// For each pane, the terminals it showed before the one it shows (most
    /// recent last): closing it shows the last of them again.
    under: HashMap<PaneId, Vec<(usize, u64)>>,
    /// Minimized panes' rows, to click, and the one the pointer is on.
    mini_hits: Vec<(Rect, PaneId)>,
    mini_lit: Option<PaneId>,
    /// Their restore buttons: only these restore.
    mini_btns: Vec<(Rect, PaneId)>,
    /// Where the current workspace's minimized rows are, as laid out.
    mini_rows: Vec<(PaneId, Rect)>,
    /// Pin strips' buttons, and the one the pointer is on.
    /// Commands run now from a bar, as they end: pane, output, status.
    ran: Arc<std::sync::Mutex<Vec<(PaneId, String, i32)>>>,
    last_click: Option<(Instant, (u16, u64), u8)>,
    /// The last press on a divider, for a second one on it to swap the two
    /// sides: when, and which (its split's path and gap).
    divider_click: Option<(Instant, Vec<usize>, usize)>,
    clipboard: Option<arboard::Clipboard>,
    /// Workspace tabs on the status line, for clicks.
    tabs: Vec<(Rect, usize)>,
    palette: Option<crate::palette::Palette>,
    menu: Option<overlay::Menu>,
    /// The menu's lit row changed, nothing else: its rows drawn again,
    /// not the window.
    menu_relit: bool,
    /// The sidebar alone to draw again (a row under the pointer, a dot
    /// changed), not the window.
    pub(super) side_dirty: bool,
    /// The minimized rows alone to draw again (a button lit).
    pub(super) mini_dirty: bool,
    /// The quake bar alone to draw again (a button lit).
    pub(super) quake_dirty: bool,
    /// What the open submenu covers, kept to be put back when it goes.
    pub(super) menu_under: Option<(Rect, Vec<u32>)>,
    /// What toasts and the tooltip cover, kept as they were drawn (each
    /// before it): put back at the start of the next frame, so that they are
    /// drawn again over whatever changed, not the window drawn whole.
    pub(super) floats_under: Vec<(Rect, Vec<u32>)>,
    settings: Option<settings::Settings>,
    /// Settings opened again once the theme picker it opened is done.
    settings_after: bool,
    find: Option<find::Find>,
    /// The link lit under the pointer: a chip behind it.
    link: Option<links::Link>,
    /// The cell the link under the pointer was last looked for at.
    link_cell: Option<(PaneId, (u16, u64))>,
    /// Where a plain click on a link was pressed: let go there, it opens
    /// the link; dragged away, it selects, as any press does.
    link_press: Option<((i32, i32), links::Link)>,
    /// The card of the link lit (card.rs), when it is due, and whether
    /// cards open folded; their pictures and what jog says of files, as
    /// they come from the threads that make them.
    card: Option<card::Card>,
    card_due: Option<Instant>,
    /// "Copied", over where a link was clicked to copy it, and when (card.rs).
    copied_flash: Option<((i32, i32), Instant)>,
    /// A selection's copy button, by where the mouse let go (card.rs).
    sel_copy: Option<card::SelCopy>,
    /// Hops followed (away.rs follow_hops): when last looked, and each one
    /// found, by where it was found, so it stays the same Far.
    hops_at: Instant,
    hop_fars: HashMap<String, Arc<crate::far::Far>>,
    /// Fonts for panes at their own text size, by their step (textsize.rs).
    pane_fonts: HashMap<i32, Box<Fonts>>,
    /// Paths typed for files still coming, their ghost chips (ghost.rs).
    ghosts: ghost::Ghosts,
    /// On a phone: which screen, the finger, the key row (phone.rs).
    phone: Option<phone::Phone>,
    card_thumbs: HashMap<(std::path::PathBuf, (u32, u32)), card::Thumb>,
    card_infos: HashMap<std::path::PathBuf, String>,
    card_info_asked: std::collections::HashSet<std::path::PathBuf>,
    card_tx: std::sync::mpsc::Sender<card::Made>,
    card_rx: Receiver<card::Made>,
    /// A picture of the pane being dragged, carried under the pointer.
    ghost: Option<(Vec<u32>, i32, i32)>,
    /// What the parts of a pane carried cover, put back at the start of the
    /// next frame without sending it to the screen again (see draw_carry),
    /// and where those parts were last drawn.
    carry_under: Vec<(Rect, Vec<u32>)>,
    carry_drawn: Vec<Rect>,
    /// A button held down in a pane whose program has the mouse.
    mouse_held: Option<(PaneId, sys::GhosttyMouseButton)>,
    copy_mode: Option<copymode::CopyMode>,
    /// When the panes' scrollback was last kept.
    scrollback_at: Instant,
    /// Panes to put in windows of their own once the main one is up.
    pending_popouts: Vec<persist::Spec>,
    /// When the wheel last turned, and how many quick turns in a row.
    wheel_at: Instant,
    wheel_streak: u32,
    toasts: Vec<toast::Toast>,
    /// The last session, offered back rather than brought back.
    offered: Option<restore::Offer>,
    /// The next start may offer the last session (only the first may).
    may_offer: bool,
    /// Pictures' pixels, by pane and picture, with the generation read.
    pictures: HashMap<(PaneId, u32), (u64, std::rc::Rc<vt::Picture>)>,
    triggers: Vec<automate::Trigger>,
    /// When each trigger last went off, in each pane.
    fired: HashMap<(usize, PaneId), Instant>,
    /// What the `jot` command asks.
    requests: Receiver<crate::remote::Request>,
    /// Panes in windows of their own, and the one with the keyboard.
    popouts: Vec<popout::Popout>,
    focused_popout: Option<WindowId>,
    /// The main window has the focus: what happens in it is seen.
    focused_window: bool,
    /// The long-command editors, each over its pane.
    editors: Vec<editor::Editor>,
    /// jot's own title bar, in place of the desktop's.
    title: titlebar::TitleBar,
    /// Where the right-click menu was opened.
    menu_at: (i32, i32),
    /// What was run from the palette lately, the latest first.
    recent: Vec<String>,
    /// The panes you were in, the last first (Ctrl K's Recent).
    pane_recent: Vec<PaneId>,
    /// The title the window was last given.
    title_shown: String,
    /// Where Ctrl K was drawn, for the pointer; what of it is lit.
    pal_hits: Vec<(Rect, finder::PalHit)>,
    pal_lit: Option<finder::PalHit>,
    /// Panes closed, the last last, for Reopen closed pane.
    closed: Vec<Closed>,
    /// Workspaces closed, the last last, each with its machine, for Ctrl
    /// Shift T: their terminals ran on, to be taken back as they were.
    closed_ws: Vec<(usize, WorkspaceSpec, usize)>,
    /// A closed workspace on its way back (Ctrl Shift T): its new id and
    /// the place among the tabs it had, to go back to when it comes.
    reopen_at: Option<(u64, usize)>,
    /// A newer jot installed, offered in the title bar (update.rs).
    update: update::Update,
    /// The sidebar tucked away and shown over the panes for a moment (the
    /// pointer at the window's left edge, or on its button): whether it is
    /// to show, how far shown it was when that was decided, and when.
    side_peek: Option<(bool, f32, Instant)>,
    /// The window as it was, while Ctrl K shows what is picked behind it
    /// (behind.rs).
    behind: Option<behind::Behind>,
    /// What jot last put on the clipboard and the selection.
    copied: (Option<String>, Option<String>),
    /// A file jot put on the clipboard itself (Copy file): its paste in a
    /// pane types its path, quoted. And one still being fetched for it, a
    /// transfer's id: pasted meanwhile, its path goes in once it is here.
    copied_file: Option<PathBuf>,
    pending_copy: Option<u64>,
    saved_at: Instant,
    unsaved: bool,
    captions_at: Instant,
    clock: String,
    session: Option<Session>,
    /// The session of the machine the window was opened on.
    mux: Arc<crate::mux::Client>,
    /// Every machine the window shows workspaces of; [0] is that one.
    machines: Vec<Machine>,
    /// The machine new panes start on, as whoever starts them says.
    target: usize,
    /// Workspaces on machines that could not be reached: kept, to be
    /// saved as they were.
    unreached: Vec<WorkspaceSpec>,
    /// Where machines' sessions send what they say.
    tx: std::sync::mpsc::Sender<Output>,
    /// Panes to become shells on a machine once it is reached (/connect).
    connecting: Vec<(usize, PaneId)>,
    /// The sidebar: shown or tucked away, its width when shown (points),
    /// what can be clicked in it, and what the pointer is on.
    /// Workspaces asked for (Take), to be opened when their panes come.
    taking: Vec<(usize, WorkspaceSpec, terminals::Place)>,
    /// When the machines were last asked what they hold.
    listed_at: Instant,
    /// `jot wait`s not answered yet: the pane, how many commands it had
    /// ended when asked, and where the answer goes (automate.rs).
    waits: Vec<(PaneId, usize, std::sync::mpsc::Sender<String>)>,
    /// Each pane's folder at its last prompt (places.rs).
    place_last: HashMap<PaneId, PathBuf>,
    /// Panes `jot run --label` typed a command into that has not ended
    /// yet, and how many commands each had ended then.
    typed_runs: Vec<(PaneId, usize)>,
    /// When the panes' listening ports were last looked for (ports.rs).
    ports_at: Instant,
    /// In-flight background port scan result channel.
    ports_rx: Option<Receiver<Vec<(PaneId, Vec<u16>)>>>,
    /// Files sent to and from other machines (transfers.rs).
    transfers: transfers::Transfers,
    /// Settings › Machines' tests, by host, as they go.
    machine_tests: machines::Tests,
    /// A chip, or a file from the desktop, being dragged over the panes
    /// (chipdrag.rs).
    carried: Option<chipdrag::Carried>,
    /// A QR code, a picture or a video's frames shown from a chip's menu,
    /// and what its threads have to say (chipmenu.rs).
    chip_panel: Option<chipmenu::Panel>,
    chip_news: std::sync::Arc<std::sync::Mutex<Vec<(String, String)>>>,
    sidebar_open: bool,
    sidebar_width: f32,
    side_hits: Vec<(Rect, sidebar::SideHit)>,
    /// Its scrollbars as last drawn, to be grabbed.
    side_bars: Vec<sidebar::SideBar>,
    side_lit: Option<sidebar::SideHit>,
    /// Its button, tucked away: where it is drawn in a caption.
    side_toggle: Option<Rect>,
    /// The machine heading under the pointer, its + shown.
    side_heading: Option<usize>,
    /// How far the sidebar's terminals are scrolled, in pixels, and how far
    /// they can be (the list taller than its room by that much).
    side_scroll: i32,
    side_scroll_max: i32,
    /// The same for its workspaces, which scroll on their own above.
    side_ws_scroll: i32,
    side_ws_scroll_max: i32,
    /// How much of the sidebar's height its workspaces were given, the
    /// line under them dragged; None, as many as fit in two fifths.
    side_ws_frac: Option<f32>,
    /// That line, where it is grabbed, and the span it is dragged in:
    /// where the workspaces' rows begin and how tall the room is.
    side_split: Option<(Rect, i32, i32)>,
    side_split_lit: bool,
    /// Whether the pointer is over the sidebar: its scrollbars show.
    side_hovered: bool,
    /// Whether the pointer is on a sidebar scrollbar's strip.
    side_bar_lit: bool,
    /// When you last went into each terminal (recent.rs), and the one
    /// you are in: the sidebar's Recent.
    term_recent: recent::Recent,
    term_last: Option<(usize, u64)>,
    /// The sidebar's one list: its field, what is folded (sidelist.rs).
    side_list: sidelist::SideList,
    /// The workspace last shown there, so that one gone to is scrolled to.
    side_ws_seen: Option<usize>,
    /// Panes shown for a look (draft.rs): each with the terminal its
    /// workspace is saved with in its place (by base id).
    peeks: HashMap<PaneId, u64>,
    /// Each workspace's layouts saved before, most recent last, by its
    /// id: what Undo layout change goes back to.
    layout_undo: HashMap<u64, Vec<Node>>,
    /// Each pane made by a split, with the pane it was split from: closed,
    /// its room and the focus go back there.
    split_from: HashMap<PaneId, PaneId>,
    /// The last session's resume commands, by pane key (resume.rs): a pane
    /// started again with its key runs it, once.
    resumes: HashMap<String, String>,
    /// The workspaces gone from, most recent last, by id: one closed, the
    /// one you were in before it is gone back to.
    ws_visited: Vec<u64>,
    /// The machines whose terminals the sidebar folds away, by how they
    /// are reached ("" for this one).
    side_folded: std::collections::HashSet<String>,
    /// Shapes of shared workspaces this window has said, by id (see
    /// shared.rs); the one to show once the session gives it (a window
    /// opened again, after the machine restarts); and, by machine, the
    /// terminals asked for to take a list in, with that list.
    sent: HashMap<u64, Vec<String>>,
    want_current: Option<u64>,
    sync_waiting: HashMap<usize, (Vec<(usize, u64)>, Vec<WorkspaceSpec>)>,
    /// Terminals asked for to take a list in and not given: ended, and
    /// not asked for again.
    refused: Vec<(usize, u64)>,
    /// Windows of the last session to open again (--restore), once this one
    /// has said its workspaces.
    open_later: Vec<PathBuf>,
    /// The machines whose sessions share workspaces (they have said their
    /// list); and terminals one gave back on reconnecting that no workspace
    /// here had, for its list to take up (else let go).
    shares_with: std::collections::HashSet<usize>,
    unclaimed: HashMap<usize, Vec<u64>>,
    /// Each machine's terminals' numbers as its session keeps them (one
    /// that does not, numbered here).
    session_numbers: HashMap<usize, HashMap<u64, usize>>,
    /// Panes waiting for their terminals, asked for (see taken_back).
    filling: Vec<(usize, u64)>,
    /// Each pane's scrollbar as last drawn, and the one under the pointer.
    scrollbars: HashMap<PaneId, scrollbar::Bar>,
    scroll_lit: Option<PaneId>,
    /// The pane whose ↓ (scrolled back, scrollbar.rs) is under the pointer.
    down_lit: Option<PaneId>,
    /// A name being edited where it is drawn (see inline.rs); the last
    /// name clicked, for a double click.
    inline: Option<inline::Inline>,
    inline_clicked: Option<(inline::Target, Instant)>,
    /// The quake window's side the pointer is at (true the left); while one
    /// is dragged, where it is; its last press, for a double click.
    quake_side_lit: Option<bool>,
    quake_readout: Option<String>,
    quake_side_click: Option<(bool, Instant)>,
    /// What the sidebar showed last, as `sidebar_moved` counts it.
    side_sig: u64,
    /// What the project bar said when last drawn: drawn again when it changes.
    foot_said: u64,
    /// The workspaces' dots on the project bar, and which each is.
    foot_dots: Vec<(Rect, foot::FootDot)>,
    /// The project bar's machine, a button opening the machines.
    foot_button: Option<Rect>,
    /// The workspace's name on the bar, for a double click on it.
    foot_name: Option<Rect>,
    /// The + after the bar's dots: a new workspace.
    foot_plus: Option<Rect>,
    /// The pointer over it.
    foot_lit: foot::FootHot,
    /// The workspace you were in last on each machine (its id, which stays
    /// as others come, go and move), to go back to.
    foot_last: HashMap<usize, u64>,
    /// When the debug log was last given its counts.
    dbg_at: Instant,
    /// Panes the session had when this window took it up, until the
    /// layout takes them up.
    held: HashMap<u64, crate::mux::Held>,
    /// Panes taken up whose output is yet to be replayed.
    replays: Vec<(PaneId, Vec<u8>)>,
    replaying: bool,
    /// The session began with this window: the config's workspaces are
    /// opened, not only a shell.
    fresh_session: bool,
    /// The time the output being replayed was printed, for how long its
    /// commands took.
    replay_at: Option<Instant>,
    /// What to say about other sessions, once the window is up.
    notes: Vec<String>,
}

fn hostname() -> String {
    let mut buf = [0u8; 256];
    unsafe { libc::gethostname(buf.as_mut_ptr() as *mut libc::c_char, buf.len()) };
    let s = String::from_utf8_lossy(&buf[..buf.iter().position(|&b| b == 0).unwrap_or(0)]).into_owned();
    s.split('.').next().unwrap_or("").to_string()
}

fn clock() -> String {
    unsafe {
        let t = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        let mut buf = [0u8; 64];
        let n = libc::strftime(buf.as_mut_ptr() as *mut libc::c_char, buf.len(), c"%b %d %H:%M".as_ptr(), &tm);
        String::from_utf8_lossy(&buf[..n]).into_owned()
    }
}

fn folder_name(p: &std::path::Path) -> String {
    if p == pty::home() {
        return "~".into();
    }
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.display().to_string())
}

impl App {
    pub fn new(proxy: EventLoopProxy<()>, config: Config, session: Option<Session>, host: Option<String>) -> App {
        let (tx, rx) = channel();
        let (card_tx, card_rx) = channel();
        // The `jot` command's requests, each waking the window.
        let (req_tx, requests) = channel();
        let (wake, woke) = (proxy.clone(), Arc::new(AtomicBool::new(false)));
        let _ = woke;
        // The quake window hears only `jot --quake`, on its own socket; the jot
        // command's socket is the main window's.
        let heard = move |r| {
            let _ = req_tx.send(r);
            let _ = wake.send_event(());
        };
        if crate::quake_mode() {
            crate::remote::listen_at(crate::remote::quake_socket_path(), heard);
        } else {
            crate::remote::listen(heard);
        }
        // The session the panes run in: one no window has, or a new one.
        let woken = Arc::new(AtomicBool::new(false));
        let attached = {
            let hear = hearer(0, tx.clone(), proxy.clone(), woken.clone());
            match &host {
                Some(h) => crate::mux::Client::open_remote(h, hear),
                None => crate::mux::Client::open(hear),
            }
        };
        let attached = match attached {
            Ok(a) => a,
            Err(e) => {
                eprintln!("jot: could not start a session: {e}");
                std::process::exit(1);
            }
        };
        // Taking up a session that has panes: its layout, not the last
        // one saved, and nothing offered.
        // A session already running, with other windows on it: the last
        // one saved is not offered (it is what they show), and this window
        // begins with one shell.
        let taking_up = !attached.panes.is_empty();
        // Started the session, or the first window to come since it started
        // (the quake window may have, after the machine restarted).
        let fresh = attached.fresh || toml::from_str::<Session>(&attached.layout).is_ok_and(|s| s.first);
        let session = if taking_up {
            let given = toml::from_str::<Session>(&attached.layout).ok();
            match (given, session.filter(|_| crate::restoring())) {
                // A window of the last session opened again (after the machine
                // restarts), the session sharing workspaces already: those from
                // the session, its own (unshared) from its file as well, where
                // it was, and the one it showed.
                (Some(mut g), Some(mine)) => {
                    let have: Vec<u64> = g.workspaces.iter().filter_map(|w| w.id).collect();
                    g.workspaces.extend(mine.workspaces.into_iter().filter(|w| !w.id.is_some_and(|id| have.contains(&id))));
                    g.window = mine.window.or(g.window);
                    if let Some(i) = mine.current_id.and_then(|id| g.workspaces.iter().position(|w| w.id == Some(id))) {
                        g.current = i;
                    }
                    Some(g)
                }
                (given, _) => given,
            }
        } else if fresh || crate::restoring() {
            session
        } else {
            None
        };
        // Where this window was, as the session kept it with its workspaces,
        // else as the last window was left; and the other windows that quit
        // with workspaces of their own opened again, each taking up the next.
        let start_window = if crate::quake_mode() { None } else { session.as_ref().and_then(|s| s.window).or_else(persist::load_window) };
        // One opened to show a terminal, as Chrome opens a new window: a
        // little down and to the right of the last, not on top of it.
        let start_window = if crate::show_pane().is_some() { start_window.map(|s| persist::WindowState { x: s.x + 40, y: s.y + 40, maximized: false, ..s }) } else { start_window };
        let more = session.as_ref().map_or(0, |s| s.more);
        if more > 0 && taking_up && host.is_none() && !crate::quake_mode() && !crate::restored() {
            open_more_windows(more);
        }
        let held: HashMap<u64, crate::mux::Held> = attached.panes.into_iter().map(|h| (h.pane, h)).collect();
        let notes = attached.notes;
        // The quake window: its own font size kept apart (it has no window
        // state); else the window's, as it was left.
        let font_size = if cfg!(target_arch = "wasm32") {
            // A tab has no place kept (save_window): its size is in the config.
            config.web_font_size.unwrap_or(config.font_size)
        } else if crate::quake_mode() { persist::load_quake_font().unwrap_or(config.font_size) } else { start_window.map_or(config.font_size, |s| s.font_size) }.clamp(6.0, 48.0);
        let (sb_open, sb_width, sb_frac) = persist::load_sidebar();
        let theme = Theme::by_name(&config.theme);
        let accent = crate::theme::accent(&config.accent);
        App {
            fonts: Box::new(Fonts::new(&crate::font::Choice { family: config.font_family.clone(), size: font_size, ui_family: config.ui_font_family.clone(), ui_size: config.ui_font_size, line_height: config.line_height, ligatures: config.ligatures, bold: config.bold_text, lcd: crate::font::lcd_for(&config.subpixel) }, 1.0)),
            font_size,
            normal: None,
            start_window,
            config,
            proxy,
            rx,
            woken,
            gpu: None,
            gpu_rx: None,
            gpu_display: None,
            window: None,
            surface: None,
            canvas: Canvas::new(),
            scale: 1.0,
            theme,
            accent,
            cur_accent: accent,
            cur_theme: theme,
            panes: HashMap::new(),
            workspaces: Vec::new(),
            current: 0,
            roamer: roamer::Roamer::default(),
            dividers: Vec::new(),
            divider_lit: None,
            switcher: None,
            clips: None,
            clips_panel: None,
            clips_of: panel::PANEL,
            clips_others: HashMap::new(),
            clips_used: panel::PANEL,
            clips_seen: None,
            histpop: None,
            job_card: None,
            job_card_due: None,
            split_pop: None,
            split_pop_due: None,
            hdr_over: None,
            probe_waker: false,
            tools: HashMap::new(),
            tools_rects: HashMap::new(),
            tools_hits: Vec::new(),
            tools_dirty: false,
            tools_focus: None,
            tools_drag: None,
            tools_clicks: None,
            tools_last: tools::Tab::Find,
            tools_news: Default::default(),
            bg_runs: HashMap::new(),
            timers: Vec::new(),
            bg_draw_at: None,
            timers_loaded: false,
            pane_notes: tools::Kept::load("notes.toml"),
            todos: tools::Kept::load("todo.toml"),
            todo_drag: None,
            todo_said: Vec::new(),
            panel: panel::load(),
            lists_at: Instant::now() - Duration::from_secs(5),
            era: 0,
            owner_names: HashMap::new(),
            brought_back: Vec::new(),
            run_once: None,
            qbar: quickbar::QuickStore::load(),
            qbar_found: HashMap::new(),
            qbar_hits: Vec::new(),
            qbar_lit: None,
            appear_at: HashMap::new(),
            appear_seen: Vec::new(),
            job_load: HashMap::new(),
            hosts: None,
            caption_hover: None,
            theme_preview: None,
            full: true,
            resized: None,
            gpu_settle: None,
            size_settle: None,
            damage: Vec::new(),
            scroll_copies: Vec::new(),
            mods: ModifiersState::empty(),
            pointer: (0, 0),
            drag: None,
            handle_hover: None,
            slash: None,
            pchips: Default::default(),
            bar: None,
            bar_hits: Vec::new(),
            bar_lit: None,
            queue_drag: None,
            bar_list_at: None,
            job_hidden: Default::default(),
            caption_click: None,
            job_stats: HashMap::new(),
            job_clock: Instant::now(),
            bar_field: None,
            bar_wrap: (1, 0, 1),
            bar_area: None,
            bar_drag: false,
            bar_clicks: None,
            multi_tags: Vec::new(),
            multi_lit: None,
            float_pane: None,
            float_rect: None,
            float_near: None,
            quake_shown: false,
            quake_hits: Vec::new(),
            quake_lit: None,
            quake_scroll: 0,
            quake_scroll_max: 0,
            quake_strip: Rect::default(),
            quake_tab_shown: None,
            quake_drag_h: None,
            term_names: persist::load_term_names(),
            term_names_mtime: std::fs::metadata(persist::state_dir().join("names")).ok().and_then(|m| m.modified().ok()),
            term_numbers: HashMap::new(),
            term_seen: HashMap::new(),
            let_go_at: Vec::new(),
            stepping: None,
            replaced: Vec::new(),
            tip_shown: None,
            tip_wait: None,
            settings_after: false,
            tip_last: None,
            tip_quiet: None,
            tip_quiet_at: None,
            under: HashMap::new(),
            mini_hits: Vec::new(),
            mini_lit: None,
            mini_btns: Vec::new(),
            mini_rows: Vec::new(),
            ran: Default::default(),
            last_click: None,
            divider_click: None,
            clipboard: None,
            tabs: Vec::new(),
            palette: None,
            menu: None,
            menu_relit: false,
            side_dirty: false,
            mini_dirty: false,
            quake_dirty: false,
            menu_under: None,
            floats_under: Vec::new(),
            settings: None,
            find: None,
            link: None,
            link_cell: None,
            link_press: None,
            card: None,
            card_due: None,
            copied_flash: None,
            sel_copy: None,
            hops_at: Instant::now(),
            hop_fars: HashMap::new(),
            pane_fonts: HashMap::new(),
            ghosts: ghost::Ghosts::default(),
            phone: phone::Phone::wanted(),
            card_thumbs: HashMap::new(),
            card_infos: HashMap::new(),
            card_info_asked: Default::default(),
            card_tx,
            card_rx,
            ghost: None,
            carry_under: Vec::new(),
            carry_drawn: Vec::new(),
            mouse_held: None,
            copy_mode: None,
            scrollback_at: Instant::now(),
            pending_popouts: Vec::new(),
            wheel_at: Instant::now(),
            wheel_streak: 0,
            toasts: Vec::new(),
            offered: None,
            may_offer: fresh && !taking_up && !crate::restoring(),
            fresh_session: fresh,
            pictures: HashMap::new(),
            triggers: Vec::new(),
            fired: HashMap::new(),
            requests,
            popouts: Vec::new(),
            focused_popout: None,
            focused_window: true,
            editors: Vec::new(),
            title: Default::default(),
            menu_at: (0, 0),
            recent: Vec::new(),
            pane_recent: Vec::new(),
            title_shown: String::new(),
            pal_hits: Vec::new(),
            pal_lit: None,
            closed: Vec::new(),
            closed_ws: Vec::new(),
            reopen_at: None,
            update: Default::default(),
            side_peek: None,
            behind: None,
            copied: (None, None),
            copied_file: None,
            pending_copy: None,
            saved_at: Instant::now(),
            unsaved: false,
            captions_at: Instant::now() - Duration::from_secs(10),
            clock: clock(),
            session,
            machines: vec![Machine { host: host.clone(), client: attached.client.clone(), listing: Vec::new(), listing_meta: Vec::new(), procs: HashMap::new(), titles: HashMap::new(), added: true, restarting: false, why: None }],
            target: 0,
            unreached: Vec::new(),
            tx: tx.clone(),
            connecting: Vec::new(),
            taking: Vec::new(),
            listed_at: Instant::now() - Duration::from_secs(60),
            waits: Vec::new(),
            place_last: HashMap::new(),
            typed_runs: Vec::new(),
            ports_at: Instant::now(),
            ports_rx: None,
            transfers: Default::default(),
            machine_tests: Default::default(),
            carried: None,
            chip_panel: None,
            chip_news: Default::default(),
            // The quake window starts without it; its bar has the button.
            sidebar_open: sb_open && !crate::quake_mode(),
            sidebar_width: sb_width,
            side_hits: Vec::new(),
            side_bars: Vec::new(),
            side_lit: None,
            side_toggle: None,
            side_heading: None,
            side_scroll: 0,
            side_scroll_max: 0,
            side_ws_scroll: 0,
            side_ws_scroll_max: 0,
            side_ws_frac: sb_frac,
            side_split: None,
            side_split_lit: false,
            side_hovered: false,
            side_bar_lit: false,
            term_recent: recent::Recent::load(),
            term_last: None,
            side_list: Default::default(),
            side_ws_seen: None,
            peeks: HashMap::new(),
            layout_undo: HashMap::new(),
            split_from: HashMap::new(),
            resumes: HashMap::new(),
            ws_visited: Vec::new(),
            side_folded: persist::load_folded(),
            sent: HashMap::new(),
            want_current: None,
            sync_waiting: HashMap::new(),
            refused: Vec::new(),
            open_later: Vec::new(),
            shares_with: Default::default(),
            unclaimed: HashMap::new(),
            session_numbers: HashMap::new(),
            filling: Vec::new(),
            scrollbars: HashMap::new(),
            scroll_lit: None,
            down_lit: None,
            inline: None,
            inline_clicked: None,
            quake_side_lit: None,
            quake_readout: None,
            quake_side_click: None,
            side_sig: 0,
            foot_said: 0,
            foot_dots: Vec::new(),
            foot_button: None,
            foot_name: None,
            foot_plus: None,
            foot_lit: foot::FootHot::None,
            foot_last: HashMap::new(),
            dbg_at: Instant::now(),
            mux: attached.client,
            held,
            replays: Vec::new(),
            replaying: false,
            replay_at: None,
            notes,
        }
    }

    fn px(&self, v: f32) -> i32 {
        (v * self.scale).round() as i32
    }

    /// The status line's height: none unless the config asks for it, so
    /// the panes run to the bottom edge and screen can have its own.
    fn status_h(&self) -> i32 {
        if self.config.status_line {
            self.fonts.ui.height + self.px(8.0)
        } else {
            0
        }
    }

    /// The project bar along the window's foot: the workspace in its color,
    /// the folder of the pane you are in, its machine. Not in the quake
    /// window, which has its own bar.
    fn foot_h(&self) -> i32 {
        if self.config.project_bar && !crate::quake_mode() {
            self.fonts.ui.height + self.px(10.0)
        } else {
            0
        }
    }

    /// The workspaces are tabs in jot's own title bar (titlebar.rs), not
    /// rows at the sidebar's top.
    fn ws_on_top(&self) -> bool {
        self.config.workspace_tabs && self.title_h() > 0
    }

    /// All taken along the bottom: the project bar, and the status line
    /// under it.
    fn bottom_h(&self) -> i32 {
        self.status_h() + self.foot_h()
    }

    fn caption_h(&self) -> i32 {
        // A phone's header stands for the pane's (phone.rs).
        if !self.config.captions || self.phone.is_some() {
            return 0;
        }
        // A card's head: a little more air than a list row (P5a's cards).
        self.fonts.ui.height + self.px(12.0)
    }

    /// Starts a pane: its program in the session, and the terminal it
    /// writes to. A pane the session already has is taken up instead, its
    /// output to be replayed.
    fn spawn(&mut self, start: Start) -> PaneId {
        let (cols, rows) = (80, 24);
        // On the machine asked for: its session's client, its names.
        let mut m = self.target.min(self.machines.len() - 1);
        // A new shell for a machine not reached: here instead.
        if m > 0 && start.pane.is_none() && !self.machines[m].client.connected() {
            let host = self.machines[m].host.clone().unwrap_or_default();
            self.toast(&format!("{host} is not reached yet"), "The new shell is on this machine", None, None);
            m = 0;
        }
        let client = self.machines[m].client.clone();
        let held = start.pane.and_then(|p| self.held.remove(&crate::mux::app_id(m, p)));
        // Brought back from a saved layout, started anew: it has a past, and
        // is not untouched (one taken up says so by its marks played back).
        let mut past = held.is_none() && start.key.is_some();
        let mut kept = None;
        let mut log = None;
        let (pane, pid, cmd) = match held {
            Some(h) => {
                log = Some(h.log);
                kept = Some((h.tee, h.queue));
                (h.pane, h.pid, h.cmd)
            }
            // One of its panes, on a machine being reached: here now, filled in
            // when it is.
            None if m > 0 && !client.connected() && start.pane.is_some() => {
                let pane = start.pane.unwrap_or(0);
                client.want(pane);
                (pane, 0, start.cmd)
            }
            None => {
                // Brought back after a restart: what ran in it resumed (an
                // agent's session, resume.rs), then the shell; its own
                // command is still what it was started with.
                let resume = (m == 0).then(|| start.key.as_ref().and_then(|k| self.resumes.remove(k))).flatten();
                if let Some(r) = &resume {
                    crate::debuglog::log(format!("pane {}: resumed with {r}", start.key.as_deref().unwrap_or("")));
                }
                // The shell after it says it was resumed (JOT_RESUMED), so that
                // a shell hook that resumes sessions itself (claude-sessions
                // claim) leaves it be.
                let once = self.run_once.take();
                let run = match resume.as_ref().or(once.as_ref()) {
                    Some(r) => format!("{r}; exec env JOT_RESUMED=1 \"$SHELL\""),
                    None => start.cmd.clone(),
                };
                match client.spawn(&run, &start.cwd, cols, rows, (0, 0), start.key.as_deref().unwrap_or("")) {
                    Ok((pane, pid)) => {
                        // What was its, under its old name, follows it.
                        if let Some(old) = start.pane.filter(|_| m == 0) {
                            self.brought_back.push((old, pane));
                        }
                        (pane, pid, start.cmd)
                    }
                    // Another machine failing: the shell here instead.
                    Err(e) if m > 0 => {
                        let host = self.machines[m].host.clone().unwrap_or_default();
                        self.toast(&format!("Could not start a shell on {host}"), &e.to_string(), Some(0xE5484D), None);
                        self.target = 0;
                        return self.spawn(Start { pane: None, host: None, ..start });
                    }
                    Err(e) => {
                        eprintln!("jot: could not start a shell: {e}");
                        std::process::exit(1);
                    }
                }
            }
        };
        // Its name here: its terminal's, or, shown in a pane here already,
        // that of another view of it (as a file open in two editors).
        let base = crate::mux::app_id(m, pane);
        let id = (0..256u64).map(|v| crate::mux::view_id(base, v)).find(|v| !self.panes.contains_key(v)).unwrap_or(base);
        if let Some(log) = log {
            // Its scrollback from before a restart, played back: a past.
            past |= log.windows(KEPT.len()).any(|w| w == KEPT);
            self.replays.push((id, log));
        }
        // Another view of it here already: what that one knows (its folder,
        // what runs in front, how it reads keys), which the session tells
        // only when it changes.
        let sibling = self.views(base).first().and_then(|v| self.panes.get(v));
        let views = sibling.map(|p| p.pty.views.clone()).unwrap_or_default();
        let (raw, proc) = sibling.map(|p| (p.pty.raw, p.pty.proc.clone())).unwrap_or_default();
        let speaks = sibling.map(|p| p.pty.speaks.clone()).unwrap_or_else(|| std::rc::Rc::new(std::cell::Cell::new(true)));
        // The folder it was started in, until its session says the one it is
        // in: where it shows (the project bar, the sidebar) it has one from
        // the start, not nothing and then one, moving what comes after.
        let mut proc = proc;
        if proc.cwd.is_empty() && start.pane.is_none() {
            proc.cwd = start.cwd.display().to_string();
        }
        // A terminal taken back that no pane here shows (a closed
        // workspace's, Ctrl Shift T): what the session's listing last said
        // of it, until the session says it changed, which it does only then.
        if proc.cwd.is_empty() && start.pane.is_some() {
            if let Some((fg, busy, cwd)) = self.machines[m].procs.get(&pane) {
                (proc.fg, proc.busy, proc.cwd) = (fg.clone(), *busy, cwd.clone());
            }
        }
        views.borrow_mut().push(id);
        let pty = Pty { pane, machine: m, pid, mux: client.clone(), raw, proc, end: false, views: views.clone(), view: id, speaks: speaks.clone() };
        // Only the first view answers what the program asks of its terminal
        // (where the cursor is, and such); two would answer twice.
        let mut answer = reply_to(&client, pane, speaks);
        let reply: vt::Reply = Box::new(move |bytes: &[u8]| {
            if views.borrow().first() == Some(&id) {
                answer(bytes);
            }
        });
        let term = Terminal::new(cols, rows, self.config.scrollback, self.theme, reply);
        let caption = folder_name(&pty.cwd().unwrap_or(start.cwd));
        self.panes.insert(
            id,
            Pane { guess: guess::Guess::default(), term, pty, cmd, content: Rect::default(), view: Rect::default(), rect: Rect::default(), cols, rows, want: (cols, rows), full: true, cursor_was: None, theme: self.theme, caption, activity: false, started: Instant::now(), resized: Instant::now(), untold: None, lines: Vec::new(), above: Vec::new(), shell: commands::Shell::default(), has_images: false, print: None, tee: None, filter: None, last_line: String::new(), program_title: None, ports: Vec::new(), scroll_cache: vt::ScrollCache::default(), canvas_stale: false, printed: Instant::now(), bar_h: 0, theirs: false, fg_since: (0, Instant::now()), caption_due: false, clocked: false, logins: Vec::new(), font_step: 0 },
        );
        // Its own text size, as it was kept (textsize.rs): this computer's.
        let step = self.panes.get(&id).filter(|p| p.pty.machine == 0).and_then(|p| projects::pane_look(p.pty.pane).size).unwrap_or(0);
        if step != 0 {
            if let Some(p) = self.panes.get_mut(&id) {
                p.font_step = step;
            }
            self.ensure_pane_fonts(step);
        }
        if let Some(p) = self.panes.get_mut(&id).filter(|_| past) {
            p.shell.used = true;
        }
        // A tee and a queue the session kept going, shown again.
        if let (Some((tee, queue)), Some(p)) = (kept, self.panes.get_mut(&id)) {
            p.tee = tee.map(|t| watch::Tee { path: PathBuf::from(t.path), lines: t.lines as usize, armed: t.armed });
            p.shell.queue = queue.items.clone();
            p.shell.paused = queue.paused;
            p.shell.after = queue.after.iter().map(|(t, c)| (crate::mux::app_id(p.pty.machine, *t), c.clone())).collect();
            p.shell.synced = queue;
        }
        id
    }

    /// Panes taken up from the session: what they printed, replayed into
    /// their terminals, at the sizes it was printed at, then their own.
    fn replay_held(&mut self) {
        if self.replays.is_empty() || self.workspaces.is_empty() {
            return;
        }
        self.replaying = true;
        for m in &self.machines {
            m.client.mute.store(true, Ordering::Release);
        }
        let (now_ms, now_inst) = (crate::mux::now_ms(), Instant::now());
        for (id, log) in std::mem::take(&mut self.replays) {
            let cell = self.pane_cell(id);
            for e in crate::mux::log_entries(&log) {
                let Some(p) = self.panes.get_mut(&id) else { break };
                match e {
                    crate::mux::Entry::Size(cols, rows) => {
                        let (cw, ch) = (cell.0 as u32, cell.1 as u32);
                        p.term.resize(cols, rows, cw, ch);
                        p.cols = cols;
                        p.rows = rows;
                    }
                    crate::mux::Entry::Time(ms) => {
                        let ago = Duration::from_millis(now_ms.saturating_sub(ms));
                        self.replay_at = now_inst.checked_sub(ago);
                    }
                    crate::mux::Entry::Bytes(b) => {
                        p.term.write(b);
                        if !p.has_images && has_kitty_graphics(b) {
                            p.has_images = true;
                        }
                        self.shell_events(id);
                    }
                }
            }
            if let Some(p) = self.panes.get_mut(&id) {
                p.full = true;
            }
        }
        for m in &self.machines {
            m.client.mute.store(false, Ordering::Release);
        }
        self.replaying = false;
        self.replay_at = None;
        // Back to the sizes the window gives them.
        self.relayout();
    }

    fn add_workspace(&mut self, spec: &WorkspaceSpec) {
        // Opened as it was saved, a draft it had left behind (see draft.rs).
        let as_saved;
        let spec = match &spec.saved {
            Some(s) => {
                as_saved = WorkspaceSpec { layout: Some(s.clone()), ..spec.clone() };
                &as_saved
            }
            None => spec,
        };
        // Each pane on the machine it was on (the workspace's, for one
        // written with a machine for all), reached in the background if it
        // is not already.
        let base = spec.host.clone().map_or(0, |h| self.machine_for(&h));
        let mut ids = Vec::new();
        let root = spec.build(&mut |start| {
            self.target = start.host.clone().map_or(base, |h| self.machine_for(&h));
            let id = self.spawn(start);
            ids.push(id);
            id
        });
        // And which were empty space: their shells ended, the space kept.
        let mut spaces = Vec::new();
        if let Some(layout) = &spec.layout {
            for (id, empty) in ids.iter().zip(persist::empty_in_order(layout)) {
                if empty {
                    if let Some(p) = self.panes.get(id) {
                        p.pty.signal(libc::SIGHUP, false);
                    }
                    spaces.push(*id);
                }
            }
        }
        // The pane you were in (spec.focus, by its terminal), else the first
        // that is not empty space.
        // By its place in the layout: brought back after a restart, the terminals
        // have other names, some of them another's of before.
        let at = spec.focus.and_then(|sid| {
            let saved = spec.layout.as_ref().map(persist::ids_in_order).unwrap_or_default();
            (saved.len() == ids.len()).then(|| saved.iter().position(|s| *s == sid)).flatten()
        });
        let named = || spec.focus.and_then(|sid| ids.iter().copied().find(|i| crate::mux::split_id(crate::mux::base_id(*i)).1 == sid));
        let was = at.and_then(|i| ids.get(i).copied()).or_else(named).filter(|i| !spaces.contains(i));
        let focus = was.or_else(|| ids.iter().copied().find(|i| !spaces.contains(i))).unwrap_or(ids[0]);
        // Named as written, else two words picked at random.
        let name = match (spec.name.is_empty(), &spec.host) {
            // "Kept" was what an older jot called panes it gathered up.
            (false, _) if spec.name == "Kept" => sidebar::random_name(),
            (false, _) => spec.name.clone(),
            (true, _) => sidebar::random_name(),
        };
        let id = spec.id.unwrap_or_else(new_ws_id);
        // Its home: as written, else the machine written for all its panes,
        // else its first pane's.
        let home = match (&spec.home, &spec.host) {
            (Some(h), _) => self.machine_for(h),
            (None, Some(_)) => base,
            (None, None) => ids.first().map_or(0, |i| self.machine_of(*i)),
        };
        // Saved as it opens: a new one, one from before drafts, one as saved.
        let saved = Some(draft::base_node(&root));
        self.workspaces.push(Workspace { id, rev: spec.rev.unwrap_or(0), home, name, root, focus, zoom: None, accent: spec.accent.clone(), theme: spec.theme.clone(), on_open: spec.on_open.clone(), on_focus: spec.on_focus.clone(), broadcast: false, left_out: Vec::new(), minimized: Vec::new(), spaces, open: true, saved, mark: spec.mark, tint: spec.tint.clone() });
        self.run_hook(self.workspaces.len() - 1, true);
    }

    /// The workspaces to begin with: those saved, else those in the
    /// config, else one shell where jot was started.
    fn start(&mut self) {
        // Opening fresh, the last session offered on a card, unless the
        // settings say to bring it back always, or never.
        if std::mem::take(&mut self.may_offer) {
            match self.config.restore.as_str() {
                _ if crate::at_login() => {}
                "always" => {}
                // But for what is always open.
                "never" => self.session = crate::keep::with_kept(None, &self.config).filter(|_| !self.config.keep_open.is_empty()),
                _ => {
                    if let Some(s) = self.session.take() {
                        self.offer(s);
                    }
                }
            }
        }
        // The machines config.toml names ([[machine]]), those the sidebar
        // kept before it did moved in; each connected in the background,
        // but for one to connect when first used.
        let old = persist::take_old_machines();
        if !old.is_empty() {
            for host in old {
                if !self.config.machine.iter().any(|s| s.host == host) {
                    self.config.machine.push(persist::MachineSpec::new(&host));
                }
            }
            persist::save_machines(&self.config.machine);
        }
        for spec in self.config.machine.clone() {
            if spec.on_start() {
                let k = self.machine(&spec.host);
                self.machines[k].added = true;
            }
        }
        let session = self.session.take();
        let taking_up = !self.held.is_empty();
        let restoring = session.is_some() && !taking_up;
        // Brought back after a restart: each pane's program resumed, as the
        // session saved it (all windows' panes: the map is the session's).
        if restoring {
            self.resumes = session.as_ref().map(|s| s.resume.clone().into_iter().collect()).unwrap_or_default();
        }
        let session = if restoring { session.map(|s| self.split_windows(s)) } else { session };
        // What is brought back told to the session at once: until then it
        // would save the last session without this window's.
        if restoring {
            self.unsaved = true;
        }
        let (specs, current, roamer) = match session {
            Some(s) => {
                self.pending_popouts = s.popouts;
                // The shared workspace it showed, gone to when the session gives it.
                self.want_current = s.current_id.filter(|id| !s.workspaces.iter().any(|w| w.id == Some(*id)));
                self.roamer.cwd = s.roam.map(|r| persist::expand(&r));
                (s.workspaces, s.current, s.roamer.map(persist::RoamSpec::shared))
            }
            None if taking_up => (Vec::new(), 0, None),
            None if self.fresh_session && !self.config.workspaces.is_empty() && !crate::quake_mode() => (std::mem::take(&mut self.config.workspaces), 0, None),
            None => {
                let cwd = std::env::current_dir().unwrap_or_else(|_| pty::home());
                // The quake window's own workspace, which its bar does not name.
                let name = if crate::quake_mode() { quake::QUAKE_WORKSPACE.to_string() } else { String::new() };
                (vec![WorkspaceSpec { name, cwd: Some(cwd.display().to_string()), panes: vec![], split: None, layout: None, ..Default::default() }], 0, None)
            }
        };
        // The roamer among them, shared as they are: not a tab's.
        let (specs, current, roamer) = {
            let current = current.saturating_sub(specs.iter().take(current).filter(|w| w.roamer.is_some()).count());
            let (roams, specs): (Vec<_>, Vec<_>) = specs.into_iter().partition(|w: &WorkspaceSpec| w.roamer.is_some());
            (specs, current, roams.into_iter().next().or(roamer))
        };
        // The quake window has one workspace on each machine, its own: the
        // first of a machine's that the session kept, named so; any other
        // (from a jot before this) not made, its terminals left running in
        // the session, as any its layout does not take up.
        let (specs, current) = if crate::quake_mode() {
            let mut kept: Vec<WorkspaceSpec> = Vec::new();
            let mut at = 0;
            for (i, mut spec) in specs.into_iter().enumerate() {
                match kept.iter().position(|k| k.host == spec.host) {
                    Some(j) => {
                        if i == current {
                            at = j;
                        }
                    }
                    None => {
                        if i == current {
                            at = kept.len();
                        }
                        spec.name = quake::QUAKE_WORKSPACE.to_string();
                        kept.push(spec);
                    }
                }
            }
            (kept, at)
        } else {
            (specs, current)
        };
        for spec in &specs {
            self.add_workspace(spec);
        }
        // Panes the session has that the layout did not take up (popped
        // out, roaming, or the layout lost): a workspace of their own.
        let popped: Vec<u64> = self.pending_popouts.iter().filter_map(|s| if let persist::Spec::Pane { id, .. } = s { *id } else { None }).collect();
        if let Some(spec) = roamer {
            self.open_roamer(&spec);
        }
        self.keep_left(&popped);
        if self.workspaces.is_empty() {
            let name = if crate::quake_mode() { quake::QUAKE_WORKSPACE.to_string() } else { String::new() };
            self.add_workspace(&WorkspaceSpec { name, ..Default::default() });
        }
        self.current = current.min(self.workspaces.len().saturating_sub(1));
        if restoring {
            for (wi, ws) in self.workspaces.iter().enumerate() {
                let mut ids = Vec::new();
                ws.root.panes(&mut ids);
                for (pi, id) in ids.iter().enumerate() {
                    restore_scrollback(self.panes.get_mut(id), &format!("{}-{}", wi + 1, pi + 1));
                }
            }
        }
        self.load_triggers();
        self.replay_held();
        for note in std::mem::take(&mut self.notes) {
            self.toast("Sessions", &note, None, None);
        }
    }

    fn ws(&self) -> &Workspace {
        &self.workspaces[self.current]
    }

    fn ws_mut(&mut self) -> &mut Workspace {
        &mut self.workspaces[self.current]
    }

    /// The pane keys go to.
    fn focused(&self) -> Option<PaneId> {
        if let Some(po) = self.focused_popout.and_then(|w| self.popouts.iter().find(|p| p.window.id() == w)) {
            return Some(po.pane);
        }
        if self.in_roamer() {
            return Some(self.here().focus);
        }
        self.workspaces.get(self.current).map(|w| w.focus)
    }

    /// Where the panes go: the window but for the sidebar and status line.
    fn area(&self) -> Rect {
        let side = self.side_layout_w().min(self.canvas.width / 2);
        // The quake window's bar along its open edge.
        let bar = self.quake_bar_h();
        // A phone's header over the terminal, its key row under it.
        let (phone_top, phone_bottom) = (self.phone_bar_h(), self.phone_keys_h());
        let top = (if self.quake_bar_on_top() { bar } else { 0 }) + self.title_h() + phone_top;
        // jot's own panel at the right (panel.rs).
        Rect { x: side, y: top, w: (self.canvas.width - side - self.panel_w()).max(0), h: self.canvas.height - self.bottom_h() - bar - self.title_h() - phone_top - phone_bottom }
    }

    /// The room between and around the panes, which are cards on the
    /// ground (P5a, "A the project chip first" on the "jot: refresh, with
    /// Rex" canvas).
    fn card_gap(&self) -> i32 {
        self.px(8.0)
    }

    /// The corners of a pane's card.
    fn card_radius(&self) -> i32 {
        self.px(8.0)
    }

    /// The ground the cards sit on: a step darker than the terminals.
    fn card_ground(&self) -> u32 {
        let t = self.cur_theme;
        mix(t.bg, 0x000000, if t.dark { 72 } else { 26 })
    }

    /// Where the panes go: the area, the ground's width in from each side.
    fn panes_area(&self) -> Rect {
        self.beside_roamer()
    }

    /// Lays out every workspace, so panes not shown are the right size
    /// too, and resizes the terminals whose size changed.
    fn relayout(&mut self) {
        // A workspace new here: its mark and color given (looks.rs).
        self.give_looks();
        self.lay_out();
        self.redraw();
    }

    /// The window's new size taken up, if it has one: the frame, the
    /// GPU's swapchain and the layout made for it. Only from draw, so
    /// that the sizes a drag goes through between frames cost nothing.
    fn take_resize(&mut self) {
        let Some((width, height)) = self.resized.take() else { return };
        if (width.max(1) as i32, height.max(1) as i32) == (self.canvas.width, self.canvas.height) {
            return;
        }
        if let Some(s) = self.surface.as_mut() {
            let _ = s.resize(NonZeroU32::new(width.max(1)).unwrap(), NonZeroU32::new(height.max(1)).unwrap());
        }
        self.canvas.resize(width as i32, height as i32);
        // The GPU is set up for the size once it holds (in about_to_wait).
        if self.gpu.is_some() {
            self.gpu_settle = Some(Instant::now() + RESIZE_SETTLE);
        }
        self.size_settle = Some(Instant::now() + SIZE_SETTLE);
        // Not relayout: a redraw asked for while drawing is one frame more.
        self.lay_out();
    }

    /// The layout, without asking for a frame.
    fn lay_out(&mut self) {
        // Panes drawn again whole after this, their tags with them; none
        // left behind for a pane no longer on screen.
        self.multi_tags.clear();
        self.bar_hits.clear();
        self.lay_out_popouts();
        crate::layout::set_gap(self.card_gap());
        let area = self.panes_area();
        let mut shown = Vec::new();
        let mut here = 0;
        let row_h = self.mini_row_h();
        // The workspace shown first: a pane in another workspace too is laid
        // out where it is seen, once, not resized back and forth between
        // the two.
        let order = std::iter::once(self.current).chain((0..self.workspaces.len()).filter(|i| *i != self.current));
        for i in order {
            let Some(ws) = self.workspaces.get(i) else { continue };
            let (mut panes, mut dividers, mut rows) = (Vec::new(), Vec::new(), Vec::new());
            match ws.zoom {
                Some(z) => panes.push((z, area)),
                None => ws.root.layout_with(area, &ws.minimized, row_h, &mut panes, &mut rows, &mut dividers),
            }
            if i == self.current {
                self.dividers = dividers;
                self.mini_rows = rows;
            }
            for (id, r) in panes {
                if !shown.iter().any(|(s, _)| *s == id) {
                    shown.push((id, r));
                }
            }
            if i == self.current {
                // The roamer's, on screen beside these or over them, or as
                // it would be.
                let seen = self.roam_beside() || self.roam_over();
                if let Some(ws) = &self.roamer.ws {
                    let (mut panes, mut dividers) = (Vec::new(), Vec::new());
                    let r = self.roam_rect();
                    match ws.zoom {
                        Some(z) => panes.push((z, r)),
                        None => ws.root.layout_with(r, &[], row_h, &mut panes, &mut Vec::new(), &mut dividers),
                    }
                    self.roamer.dividers = if seen { dividers } else { Vec::new() };
                    if seen {
                        shown.extend(panes);
                        here = shown.len();
                    } else {
                        here = shown.len();
                        shown.extend(panes);
                    }
                } else {
                    here = shown.len();
                }
            }
        }
        // A pane's Tools take part of its room (tools/): the pane the rest,
        // the panel beside it (only the workspace shown here).
        self.tools_rects.clear();
        if let Some(r) = self.panel_rect() {
            self.tools_rects.insert(panel::PANEL, r);
        }
        for (i, (id, rect)) in shown.iter_mut().enumerate() {
            if i >= here || self.ws().minimized.contains(id) {
                continue;
            }
            if let Some((pane, panel)) = self.tools_split(*id, *rect) {
                *rect = pane;
                self.tools_rects.insert(*id, panel);
            }
        }
        self.tools_dirty = true;
        // Room around the text, as VS Code's terminal leaves: at the sides,
        // above, and below, the same (the last row never on the pane's
        // rounded edge; what whole rows leave is split above and below).
        let (cap, pad, top, bottom) = (self.caption_h(), self.px(12.0), self.px(8.0), self.px(8.0));
        let fit: Vec<(PaneId, Rect, Rect, u16, u16)> = shown
            .iter()
            .map(|&(id, rect)| {
                let (bar, qbar) = (self.bar_height(id), self.qbar_height(id));
                let (cw, ch) = self.pane_cell(id);
                let content = Rect { x: rect.x + pad, y: rect.y + cap + top + qbar, w: (rect.w - 2 * pad).max(0), h: (rect.h - cap - top - bottom - bar - qbar).max(0) };
                let cols = (content.w / cw).clamp(1, u16::MAX as i32) as u16;
                let rows = (content.h / ch).clamp(1, u16::MAX as i32) as u16;
                // What is left after whole rows, half above them and half
                // below: as much room at the top as at the bottom.
                let spare = (content.h - rows as i32 * ch).max(0);
                let content = Rect { y: content.y + spare / 2, h: content.h - spare / 2, ..content };
                (id, rect, content, cols, rows)
            })
            .collect();
        // A terminal in two panes here (as a file open in two editors) is
        // one size, the smallest of them on screen (of any, if none is), so
        // that each shows all of it.
        let size_of = |id: PaneId| {
            let base = crate::mux::base_id(id);
            let views = || fit.iter().enumerate().filter(move |(_, f)| crate::mux::base_id(f.0) == base);
            let seen = views().any(|(i, _)| i < here);
            let from = || views().filter(move |(i, _)| !seen || *i < here).map(|(_, f)| (f.3, f.4));
            (from().map(|s| s.0).min().unwrap_or(1), from().map(|s| s.1).min().unwrap_or(1))
        };
        let sized: Vec<(PaneId, Rect, Rect, u16, u16)> = fit.iter().map(|&(id, rect, content, ..)| { let (c, r) = size_of(id); (id, rect, content, c, r) }).collect();
        let telling = self.size_settle.is_none();
        // Only what is on screen is resized: a terminal in a workspace not
        // shown here keeps its size (another window may be showing it, on
        // this machine or the one it runs on) until it is shown here.
        let on_screen: Vec<PaneId> = shown.iter().take(here).map(|(id, _)| *id).collect();
        for (id, rect, content, cols, rows) in sized {
            let bar_h = self.bar_height(id);
            // (Its own cell: textsize.rs.)
            let (cw, ch) = self.pane_cell(id);
            let Some(p) = self.panes.get_mut(&id) else { continue };
            p.bar_h = bar_h;
            if !on_screen.contains(&id) || self.behind.is_some() {
                p.rect = rect;
                p.content = content;
                p.view = content;
                continue;
            }
            // Only a change of rows or columns is told to the program: a
            // shell such as tcsh draws its prompt again on each telling.
            // The session makes this window's size the pane's, and says so
            // to every window showing it (Output::Size); this window takes
            // it at once. While the window is being resized the program is
            // told only once it holds a size (see size_settle); the pane
            // reflows here meanwhile.
            // Back at the size it was told: nothing to tell.
            p.untold = None;
            if (cols, rows) != p.want {
                if telling {
                    crate::debuglog::log(format!("pane {id:x}: {}x{} -> {cols}x{rows}", p.want.0, p.want.1));
                    p.want = (cols, rows);
                    p.resized = Instant::now();
                    p.pty.resize(cols, rows, ((cols as i32 * cw) as u32, (rows as i32 * ch) as u32));
                } else {
                    p.untold = Some((cols, rows));
                }
                // Another window's to give: not drawn at this one's size first,
                // to be put back a moment later (text went to and fro as a
                // line was dragged in the other).
                if !p.theirs && (cols, rows) != (p.cols, p.rows) {
                    p.term.resize(cols, rows, cw as u32, ch as u32);
                    p.cols = cols;
                    p.lines.clear();
                    p.rows = rows;
                }
            }
            p.rect = rect;
            p.content = content;
            p.view = content;
            p.full = true;
        }
        self.full = true;
    }

    fn redraw(&self) {
        if let Some(w) = &self.window {
            w.request_redraw();
        }
    }

    /// The layout changed here: saved as it is now (draft.rs), the panes
    /// shown for a look as what they stand in for.
    fn changed(&mut self) {
        self.autosave();
        self.unsaved = true;
        self.relayout();
    }

    fn split(&mut self, dir: Dir) {
        self.split_side(dir, false);
    }

    /// A new shell beside the pane you are in: after it (right, down) or
    /// before it (left, up), in its folder.
    fn split_side(&mut self, dir: Dir, before: bool) {
        let at = self.focused().unwrap_or(0);
        let cwd = self.panes.get(&at).and_then(|p| p.pty.cwd()).unwrap_or_else(pty::home);
        self.split_at(dir, before, Start { cmd: String::new(), cwd, pane: None, host: None, key: None });
    }

    /// Splits the pane you are in, the new one running `start`.
    pub(super) fn split_with(&mut self, dir: Dir, start: Start) {
        self.split_at(dir, false, start);
    }

    fn split_at(&mut self, dir: Dir, before: bool, start: Start) {
        let at = self.here().focus;
        // Beside it, on its machine.
        self.target = self.machine_of(at);
        let id = self.spawn(start);
        let ws = self.here_mut();
        ws.zoom = None;
        ws.root.split_beside(at, id, dir, before);
        // Closed again, its room goes back to `at`, and so does focus.
        self.split_from.insert(id, at);
        let ws = self.here_mut();
        ws.focus = id;
        self.changed();
    }

    /// A new pane to the right of the one you are in, as a new tab opens
    /// beside the last, in its folder.
    fn new_pane(&mut self) {
        self.split(Dir::Across);
    }

    /// Closes the pane you are in, as Ctrl W closes a tab, remembering
    /// where it was and what ran in it for Ctrl Shift T.
    fn close_pane(&mut self, event_loop: &ActiveEventLoop) {
        let Some(id) = self.focused() else { return };
        if !self.roam_holds(id) {
            if let (Some(ws), Some(p)) = (self.workspaces.iter().find(|w| w.root.contains(id)), self.panes.get(&id)) {
                self.closed.push(Closed { workspace: ws.name.clone(), near: ws.root.place_of(id), cmd: p.cmd.clone(), cwd: p.pty.cwd().unwrap_or_else(pty::home), pane: (!p.pty.end).then_some((p.pty.machine, p.pty.pane)) });
                if self.closed.len() > 20 {
                    self.closed.remove(0);
                }
            }
        }
        if self.back_under(id) {
            return;
        }
        // Running on, in no pane now: listed so at once, its row staying
        // where it was, instead of gone until the session next says.
        if self.panes.get(&id).is_some_and(|p| !p.pty.end) && self.views(id).len() == 1 {
            self.list_free(id);
        }
        self.close(id, event_loop);
    }

    /// What pane `id` showed before (Alt N, a terminal put in it), if one
    /// of them still runs (in another pane too, maybe): asked back into its
    /// place, as closing a tab shows the one before, the workspace as it
    /// was. False when there is none, and the pane itself is to close.
    fn back_under(&mut self, id: PaneId) -> bool {
        if !self.workspaces.iter().any(|w| w.root.contains(id)) {
            return false;
        }
        let free = self.free_terminals();
        let mut under = self.under.remove(&id).unwrap_or_default();
        while let Some((k, sid)) = under.pop() {
            if free.iter().any(|f| f.k == k && f.sid == sid) || !self.views(crate::mux::app_id(k, sid)).is_empty() {
                self.under.insert(id, under);
                self.take_terminal(k, sid, terminals::Place::Back(id));
                return true;
            }
        }
        false
    }

    /// The pane closed last, back where it was, its command started
    /// afresh in its folder, as Ctrl Shift T brings back a tab.
    fn reopen(&mut self) {
        let Some(c) = self.closed.pop() else { return };
        // Still running where it was: brought back as it is, beside you.
        if let Some((k, sid)) = c.pane.filter(|(k, _)| self.machines.get(*k).is_some_and(|m| m.client.connected())) {
            self.take_terminal(k, sid, terminals::Place::Beside);
            return;
        }
        self.target = self.focused().map_or(0, |f| self.machine_of(f));
        let id = self.spawn(Start { cmd: c.cmd, cwd: c.cwd, pane: None, host: None, key: None });
        let wi = self.workspaces.iter().position(|w| w.name == c.workspace);
        match wi {
            Some(wi) => {
                let ws = &mut self.workspaces[wi];
                let placed = c.near.is_some_and(|(near, dir, before)| ws.root.split_beside(near, id, dir, before));
                if !placed {
                    let at = ws.focus;
                    ws.root.split(at, id, Dir::Across);
                }
                ws.zoom = None;
                ws.focus = id;
                self.go_to(wi);
            }
            // Its workspace was closed with it: it comes back as one.
            None => {
                self.workspaces.push(Workspace { id: new_ws_id(), rev: 0, home: self.machine_of(id), name: c.workspace, root: Node::Pane(id), focus: id, zoom: None, accent: None, theme: None, on_open: None, on_focus: None, broadcast: false, left_out: Vec::new(), minimized: Vec::new(), spaces: Vec::new(), open: true, saved: Some(Node::Pane(crate::mux::base_id(id))), mark: None, tint: None });
                self.go_to(self.workspaces.len() - 1);
            }
        }
        self.roamer.on = false;
        self.changed();
    }

    /// Closes a pane, its workspace with it when it was the last; jot
    /// with the last workspace.
    fn close(&mut self, id: PaneId, event_loop: &ActiveEventLoop) {
        crate::debuglog::log(format!("pane {id:x}: closed"));
        self.forget_minimized(id);
        // Commands waiting on it wait no more.
        self.release_after(id, false);
        // A pane in a window of its own takes the window with it.
        if let Some(i) = self.popout_of(id) {
            self.popouts.remove(i);
            self.focused_popout = None;
            self.panes.remove(&id);
            self.full = true;
            return self.redraw();
        }
        // A search borrows its pane's terminal, so it goes first.
        if self.find.as_ref().is_some_and(|f| f.pane == id) {
            self.find = None;
        }
        self.panes.remove(&id);
        if self.roam_holds(id) {
            return self.close_in_roamer(id);
        }
        let Some(wi) = self.workspaces.iter().position(|w| w.root.contains(id)) else { return };
        // The pane it was split from, if it is there still: given its room
        // back and the focus, as before the split.
        let heir = self.split_from.remove(&id).filter(|h| *h != id && self.workspaces[wi].root.contains(*h));
        let panes = &self.panes;
        self.split_from.retain(|k, _| panes.contains_key(k));
        let ws = &mut self.workspaces[wi];
        let beside = ws.root.place_of(id).map(|(near, _, _)| near);
        if ws.root.remove_to(id, heir) {
            if ws.zoom == Some(id) {
                ws.zoom = None;
            }
            // The pane it was split from, else the one beside it, is the one
            // you are in now.
            if ws.focus == id {
                let mut ids = Vec::new();
                ws.root.panes(&mut ids);
                ws.focus = heir.or(beside).filter(|b| ids.contains(b)).unwrap_or(ids[0]);
            }
        } else {
            let gone = self.workspaces.remove(wi).id;
            if self.workspaces.is_empty() {
                self.save_scrollback();
                self.save();
                event_loop.exit();
                return;
            }
            if wi == self.current {
                // The workspace you were in before it (Ctrl T, then that
                // closed: back where you were), else the one above it.
                self.ws_visited.retain(|v| *v != gone);
                let back = std::iter::from_fn(|| self.ws_visited.pop()).find_map(|v| self.workspaces.iter().position(|w| w.id == v));
                self.current = back.unwrap_or(wi.saturating_sub(1).min(self.workspaces.len() - 1));
            } else if self.current > wi {
                self.current -= 1;
            }
        }
        self.changed();
    }

    /// To the pane that way, into the roamer and out of it as if it were
    /// the next one.
    fn focus_dir(&mut self, dx: i32, dy: i32) {
        let Some(from) = self.focused() else { return };
        // Minimized rows and empty space are not gone to.
        let ids = roamer::drawn_in(self.ws()).into_iter().chain(self.roam_drawn());
        let panes: Vec<(PaneId, Rect)> = ids.filter_map(|id| self.panes.get(&id).map(|p| (id, p.rect))).collect();
        if let Some(id) = neighbour(&panes, from, dx, dy) {
            self.set_focus(id);
        }
    }

    fn set_focus(&mut self, id: PaneId) {
        let old = self.focused();
        let roam = self.roam_holds(id);
        if old == Some(id) && self.roamer.on == roam {
            return;
        }
        self.roamer.on = roam;
        self.here_mut().focus = id;
        // Looked at from its tab and gone into: up, where it lay.
        if roam && !self.roam_beside() {
            self.bring_roamer();
        }
        for p in old.into_iter().chain([id]) {
            if let Some(p) = self.panes.get_mut(&p) {
                p.full = true;
            }
        }
        // Floaty, it goes as you go from it.
        if !roam && old.is_some_and(|o| self.roam_holds(o)) {
            self.roam_slide(false);
        }
        self.unsaved = true;
        self.redraw();
    }

    /// The splits `span` is in: the roamer's or the workspace's.
    fn split_in(&mut self, span: &Rect) -> &mut Workspace {
        if self.roamer.dividers.iter().any(|d| d.span == *span) {
            if let Some(ws) = &mut self.roamer.ws {
                return ws;
            }
        }
        &mut self.workspaces[self.current]
    }

    /// The lines between panes on screen, the roamer's first.
    fn all_dividers(&self) -> impl Iterator<Item = &Divider> {
        self.roamer.dividers.iter().chain(self.dividers.iter())
    }

    fn go_to(&mut self, i: usize) {
        // To the one you are in, from the roamer: back in its pane.
        if i == self.current && self.in_roamer() {
            return self.set_focus(self.ws().focus);
        }
        if i < self.workspaces.len() && i != self.current {
            // Gone from as it is: a pane shown for a look stays one, there
            // when you come back, until a restart (draft.rs).
            // Remembered, to come back to when the one gone to closes.
            let was = self.workspaces[self.current].id;
            self.ws_visited.retain(|v| *v != was);
            self.ws_visited.push(was);
            if self.ws_visited.len() > 32 {
                self.ws_visited.remove(0);
            }
            self.current = i;
            self.run_hook(i, false);
            // The roamer stays, the keys the workspace's; floaty, it goes.
            self.roamer.on = false;
            self.roam_slide(false);
            let mut ids = Vec::new();
            self.ws().root.panes(&mut ids);
            for id in ids {
                if let Some(p) = self.panes.get_mut(&id) {
                    p.activity = false;
                }
            }
            self.changed();
        }
    }

    /// A new workspace, on the machine of the pane you are in.
    fn new_workspace(&mut self) {
        // The quake window has one workspace a machine, its own.
        if crate::quake_mode() {
            return self.toast("One workspace in the quake window", "Alt 1-9: another machine's", None, None);
        }
        // On the machine whose workspaces the bar shows (the one the
        // workspace you are in is on), not the one the pane you are in runs
        // on: a terminal of another machine shown here made the new
        // workspace that machine's, and the bar went over to it. The pane's
        // folder only when it is on that machine.
        let m = self.foot_machine();
        let cwd = self.focused().filter(|f| self.machine_of(*f) == m).and_then(|f| self.panes.get(&f)).and_then(|p| p.pty.cwd()).unwrap_or_else(pty::home);
        let host = (m > 0).then(|| self.machines[m].host.clone()).flatten();
        self.add_workspace(&WorkspaceSpec { name: String::new(), host, cwd: Some(cwd.display().to_string()), panes: vec![], split: None, layout: None, ..Default::default() });
        self.go_to(self.workspaces.len() - 1);
    }

    /// Every pane but the focused one closed: screen's `only`.
    fn only(&mut self) {
        self.find = None;
        let keep = self.here().focus;
        let mut ids = Vec::new();
        self.here().root.panes(&mut ids);
        for id in ids.into_iter().filter(|&i| i != keep) {
            self.panes.remove(&id);
        }
        let ws = self.here_mut();
        ws.root = Node::Pane(keep);
        ws.zoom = None;
        self.changed();
    }

    fn font_choice(&self) -> crate::font::Choice {
        crate::font::Choice { family: self.config.font_family.clone(), size: self.font_size, ui_family: self.config.ui_font_family.clone(), ui_size: self.config.ui_font_size, line_height: self.config.line_height, ligatures: self.config.ligatures, bold: self.config.bold_text, lcd: crate::font::lcd_for(&self.config.subpixel) }
    }

    /// Every pane drawn again in full, after a setting of how they look
    /// changed.
    fn refresh_panes(&mut self) {
        for p in self.panes.values_mut() {
            p.full = true;
        }
        self.full = true;
        self.redraw();
    }

    /// The fonts made again, after a setting of theirs changed.
    fn reload_fonts(&mut self) {
        self.fonts = Box::new(Fonts::new(&self.font_choice(), self.scale));
        self.rebuild_pane_fonts();
        self.relayout();
    }

    fn set_font_size(&mut self, size: f32) {
        self.font_size = size.clamp(6.0, 48.0);
        // In a browser's tab, for it reloaded, and the next one.
        if cfg!(target_arch = "wasm32") && self.config.web_font_size.unwrap_or(self.config.font_size) != self.font_size {
            self.web_text_size(self.font_size);
        }
        // Kept for the next start (see save_window; the quake window's apart).
        if crate::quake_mode() {
            persist::save_quake_font(self.font_size);
        }
        self.unsaved = true;
        self.fonts = Box::new(Fonts::new(&self.font_choice(), self.scale));
        self.rebuild_pane_fonts();
        // Its programs told the new size once the presses stop, not at each:
        // each telling has them draw all they show again.
        self.size_settle = Some(Instant::now() + SIZE_SETTLE);
        self.relayout();
    }

    /// Puts text on the clipboard, or on the selection (what a middle
    /// click pastes), and keeps it: reading back what jot itself put
    /// there can come back empty on X11.
    pub(super) fn clip_set(&mut self, text: String, primary: bool) {
        // (Something else copied: no file of jot's on the clipboard now.)
        if !primary {
            self.copied_file = None;
            self.pending_copy = None;
        }
        let cb = self.clipboard.get_or_insert_with(|| arboard::Clipboard::new().expect("clipboard"));
        if primary {
            use arboard::SetExtLinux;
            let _ = cb.set().clipboard(arboard::LinuxClipboardKind::Primary).text(text.clone());
            self.copied.1 = Some(text);
        } else {
            let _ = cb.set_text(text.clone());
            // Copied on purpose (a link clicked, Copy): the selection too, so
            // a middle click pastes it as Ctrl Shift V does.
            use arboard::SetExtLinux;
            let _ = cb.set().clipboard(arboard::LinuxClipboardKind::Primary).text(text.clone());
            self.copied.1 = Some(text.clone());
            // Kept in the clipboard history (clips.rs).
            self.clip_record(&text);
            self.copied.0 = Some(text);
        }
    }

    /// What is on the clipboard or the selection: another program's, or
    /// else what jot put there last.
    pub(super) fn clip_get(&mut self, primary: bool) -> Option<String> {
        let cb = self.clipboard.get_or_insert_with(|| arboard::Clipboard::new().expect("clipboard"));
        let got = if primary {
            use arboard::GetExtLinux;
            cb.get().clipboard(arboard::LinuxClipboardKind::Primary).text()
        } else {
            cb.get_text()
        };
        got.ok().filter(|t| !t.is_empty()).or_else(|| if primary { self.copied.1.clone() } else { self.copied.0.clone() })
    }

    fn copy(&mut self, primary: bool) {
        let Some(text) = self.focused().and_then(|f| self.panes.get(&f)).and_then(|p| p.term.selection_text()) else { return };
        self.clip_set(text, primary);
    }

    /// The panes what is typed goes to: the one you are in, or, typing
    /// into several, every pane of its workspace not clicked out.
    pub(super) fn input_targets(&self, id: PaneId) -> Vec<PaneId> {
        match self.workspaces.get(self.current) {
            Some(ws) if ws.broadcast && ws.root.contains(id) => {
                let mut ids = Vec::new();
                ws.root.panes(&mut ids);
                ids.retain(|p| !ws.left_out.contains(p));
                if ids.is_empty() {
                    vec![id]
                } else {
                    ids
                }
            }
            _ => vec![id],
        }
    }

    /// Typing into several panes, or back to one. It starts with all of
    /// the workspace's; a click on a pane leaves it out, or takes it back.
    pub(super) fn toggle_broadcast(&mut self) {
        if let Some(ws) = self.workspaces.get_mut(self.current) {
            ws.broadcast = !ws.broadcast;
            ws.left_out.clear();
        }
        self.refresh_panes();
    }


    /// While typing into several, a pane left out, or taken back in.
    pub(super) fn toggle_multi_pane(&mut self, id: PaneId) {
        let Some(into) = self.typed_into(id) else { return };
        let ws = &mut self.workspaces[self.current];
        if into {
            ws.left_out.push(id);
        } else {
            ws.left_out.retain(|p| *p != id);
        }
        self.refresh_panes();
    }

    /// The pointer over a MULTI tag: lit, and the hand. True when on one.
    fn multi_hover(&mut self, x: i32, y: i32) -> bool {
        let at = self.multi_tags.iter().find(|(r, _, _)| r.contains(x, y)).map(|(_, id, kind)| (*id, *kind));
        if at != self.multi_lit {
            for id in [self.multi_lit.map(|l| l.0), at.map(|a| a.0)].into_iter().flatten() {
                if let Some(p) = self.panes.get_mut(&id) {
                    p.full = true;
                }
            }
            self.multi_lit = at;
            self.redraw();
        }
        if at.is_some() {
            if let Some(w) = &self.window {
                w.set_cursor(CursorIcon::Default);
            }
        }
        at.is_some()
    }
    /// While typing into several, whether a pane gets what is typed.
    pub(super) fn typed_into(&self, id: PaneId) -> Option<bool> {
        let ws = self.workspaces.get(self.current)?;
        (ws.broadcast && ws.root.contains(id)).then(|| !ws.left_out.contains(&id))
    }

    fn paste(&mut self, primary: bool) {
        // A file Copy file is still fetching: its path goes in here once it
        // has all come (transfers.rs).
        if !primary {
            if let (Some(t), Some(id)) = (self.pending_copy, self.focused()) {
                if self.paste_when_fetched(t, id) {
                    return;
                }
            }
        }
        let (Some(text), Some(id)) = (self.clip_get(primary), self.focused()) else { return };
        // A file jot put on the clipboard: its path, quoted for the shell.
        if !primary && self.copied_file.as_ref().is_some_and(|f| f.display().to_string() == text) {
            self.insert_word(id, &text);
            return;
        }
        self.keep_pane(id);
        for id in self.input_targets(id) {
            let Some(p) = self.panes.get_mut(&id) else { continue };
            let bytes = p.term.encode_paste(&text);
            p.guess_key(guess::Typed::Other);
            p.pty.write(&bytes);
            p.term.scroll_to_bottom();
        }
    }

    /// The keys jot keeps for itself, screen's among them. True when
    /// the key was one.
    fn binding(&mut self, code: KeyCode, event_loop: &ActiveEventLoop) -> bool {
        let m = self.mods;
        let (alt, ctrl, shift, sup) = (m.alt_key(), m.control_key(), m.shift_key(), m.super_key());
        // In a popped-out window: back in, close, copy and paste; the
        // rest are the program's.
        if let Some(wid) = self.focused_popout {
            match (code, alt, ctrl, shift) {
                (KeyCode::KeyO, true, false, true) => self.pop_in(wid),
                (KeyCode::KeyW, false, true, false) => {
                    if let Some(id) = self.focused() {
                        self.close(id, event_loop);
                    }
                }
                (KeyCode::KeyC, false, true, true) => self.copy(false),
                (KeyCode::KeyV, false, true, true) | (KeyCode::Insert, false, false, true) => self.paste(false),
                (KeyCode::Insert, false, true, false) => self.copy(false),
                _ => return false,
            }
            return true;
        }
        // Alt ↑ at a shell prompt with nothing typed: the last command in
        // the long-command editor (promptchips.rs); elsewhere it sizes the
        // pane, as the other arrows do.
        if alt && !ctrl && !sup && !shift && code == KeyCode::ArrowUp && self.last_in_editor_key() {
            return true;
        }
        if alt && !ctrl && !sup {
            match (code, shift) {
                // The pane you are in scrolled, the hand on its keys: Alt h j
                // k l go to another pane, Alt Shift K and J scroll this one a
                // line, U and D half its height, G back to the bottom.
                (KeyCode::KeyK | KeyCode::KeyJ | KeyCode::KeyU | KeyCode::KeyD | KeyCode::KeyG, true) => self.scroll_keys(code),
                (KeyCode::KeyS, false) => self.split(Dir::Down),
                (KeyCode::KeyV, false) => self.split(Dir::Across),
                (KeyCode::KeyS, true) => self.split_side(Dir::Down, true),
                (KeyCode::KeyV, true) => self.split_side(Dir::Across, true),
                (KeyCode::KeyH, false) => self.focus_dir(-1, 0),
                (KeyCode::KeyJ, false) => self.focus_dir(0, 1),
                (KeyCode::KeyK, false) => self.focus_dir(0, -1),
                (KeyCode::KeyL, false) => self.focus_dir(1, 0),
                (KeyCode::KeyX, false) => {
                    self.close_pane(event_loop);
                }
                (KeyCode::KeyF, true) => {
                    let ws = self.here_mut();
                    ws.zoom = if ws.zoom.is_some() { None } else { Some(ws.focus) };
                    self.changed();
                }
                (KeyCode::Equal, false) => {
                    self.here_mut().root.equalize();
                    self.changed();
                }
                (KeyCode::ArrowLeft | KeyCode::ArrowRight | KeyCode::ArrowUp | KeyCode::ArrowDown, _) => {
                    let (dir, by) = match code {
                        KeyCode::ArrowLeft => (Dir::Across, -0.05),
                        KeyCode::ArrowRight => (Dir::Across, 0.05),
                        KeyCode::ArrowUp => (Dir::Down, 0.05),
                        _ => (Dir::Down, -0.05),
                    };
                    let focus = self.here().focus;
                    if self.here_mut().root.grow(focus, dir, by) {
                        self.changed();
                    }
                }
                (KeyCode::Digit1 | KeyCode::Digit2 | KeyCode::Digit3 | KeyCode::Digit4 | KeyCode::Digit5 | KeyCode::Digit6 | KeyCode::Digit7 | KeyCode::Digit8 | KeyCode::Digit9, false) => {
                    // The nth of the workspaces the bar shows: its machine's.
                    let n = code as usize - KeyCode::Digit1 as usize;
                    self.go_nth(n);
                }
                // The workspace before or after, as the sidebar lists them.
                (KeyCode::PageUp, false) => self.go_step(-1),
                (KeyCode::PageDown, false) => self.go_step(1),
                // As screen's Ctrl a p and Ctrl a n: the pane given the terminal
                // before, or after, of those no pane shows.
                (KeyCode::Comma, _) => self.step_terminal(-1),
                (KeyCode::Period, _) => self.step_terminal(1),
                // As Ctrl a ": the picker.
                (KeyCode::Quote, false) => self.terminal_picker(),
                (KeyCode::KeyN, true) => self.new_workspace(),
                // As screen's Ctrl a c: a new terminal in this pane.
                (KeyCode::KeyN, false) => self.new_terminal_here(),
                (KeyCode::KeyM, true) => self.toggle_broadcast(),
                (KeyCode::KeyO, true) => self.pop_out(event_loop),
                (KeyCode::KeyP, true) => self.paste(false),
                (KeyCode::KeyP, false) => self.open_copy_mode(),
                (KeyCode::Backquote, false) => self.toggle_roam(),
                (KeyCode::Backquote, true) => self.next_roam_side(),
                (KeyCode::KeyR, true) => self.promote(),
                (KeyCode::Semicolon, false) => self.toggle_bar(),
                _ => return false,
            }
            return true;
        }
        if sup && !alt && !ctrl && code == KeyCode::KeyK {
            self.open_palette();
            return true;
        }
        // Ctrl R, as a browser reloads: the running command stopped and run
        // again, Ctrl Shift R killing it outright first; at a prompt, the
        // last one run again. Under a full-screen program (vim's redo) the
        // key is the program's.
        if ctrl && !alt && code == KeyCode::KeyR && self.reload_key(shift) {
            return true;
        }
        // Shift Insert pastes the clipboard and Ctrl Insert copies, as in
        // most terminals and editors.
        if code == KeyCode::Insert && !alt && !sup && shift != ctrl {
            if shift {
                self.paste(false);
            } else {
                self.copy(false);
            }
            return true;
        }
        if ctrl && shift && !alt {
            match code {
                KeyCode::KeyC => self.copy(false),
                KeyCode::KeyV => self.paste(false),
                // As a browser's tabs: the workspace closed last back.
                KeyCode::KeyT => self.reopen_workspace(),
                KeyCode::Tab => self.go_step(-1),
                // The clipboard history (clips.rs).
                KeyCode::KeyH => self.toggle_clips(),
                // As a browser's new window: another view of the session's
                // workspaces.
                KeyCode::KeyN => self.new_window(),
                // The pane you are in alone, its text larger, smaller, the
                // window's again (Ctrl = and − are the window's): textsize.rs.
                KeyCode::Equal | KeyCode::NumpadAdd => self.pane_text_step(Some(1)),
                KeyCode::Minus | KeyCode::NumpadSubtract => self.pane_text_step(Some(-1)),
                KeyCode::Digit0 | KeyCode::Numpad0 => self.pane_text_step(None),
                KeyCode::ArrowUp => self.jump_prompt(-1),
                KeyCode::ArrowDown => self.jump_prompt(1),
                KeyCode::KeyE => self.open_editor(),
                // The pane's Tools (tools/), as DevTools' Ctrl Shift I (and J):
                // open at the tab last used, or shut.
                KeyCode::KeyI | KeyCode::KeyJ => {
                    if let Some(id) = self.focused() {
                        self.tools_toggle(id, None, true);
                    }
                }
                // The pane's quick bar shown or hidden (quickbar.rs).
                KeyCode::KeyB => {
                    if let Some(id) = self.focused() {
                        self.toggle_qbar(id);
                    }
                }
                KeyCode::KeyO => {
                    if let Some(id) = self.focused() {
                        self.tools_show(id, tools::Tab::Outline);
                        self.outline_to_end(id);
                    }
                }
                // The workspace saved as it is (draft.rs); not Ctrl S, which
                // a terminal's programs have.
                KeyCode::KeyS => self.save_workspace(self.current),
                // The layout saved before the last change (draft.rs).
                KeyCode::KeyZ => self.undo_layout(self.current),
                _ => return false,
            }
            return true;
        }
        if ctrl && !shift && !alt && code == KeyCode::KeyK {
            self.open_palette();
            return true;
        }
        if ctrl && !shift && !alt && code == KeyCode::KeyP {
            self.open_palette_with("> ");
            return true;
        }
        if ctrl && !shift && !alt && code == KeyCode::Comma {
            self.open_settings();
            return true;
        }
        if ctrl && !shift && !alt && code == KeyCode::KeyF {
            // Find, in the pane's Tools (tools/).
            match self.focused() {
                Some(id) => self.tools_show(id, tools::Tab::Find),
                None => self.open_find(),
            }
            return true;
        }
        // As a browser's tabs, the workspaces up top: Ctrl W closes the one
        // you are in (its terminals run on, Ctrl Shift T brings it back),
        // Ctrl T makes one, in this pane's folder. Ctrl N, a new pane.
        if ctrl && !shift && !alt && code == KeyCode::KeyW {
            // The quake window's one workspace, and the roaming pane over
            // the workspace, are not closed so: the pane is.
            if crate::quake_mode() || self.in_roamer() {
                self.close_pane(event_loop);
            } else {
                self.delete_workspace(self.current, event_loop);
            }
            return true;
        }
        // Ctrl Tab and Ctrl Shift Tab: the workspace tab after and before,
        // round the end, as a browser's tabs.
        if ctrl && !alt && code == KeyCode::Tab {
            self.go_step(if shift { -1 } else { 1 });
            return true;
        }
        if ctrl && !shift && !alt && code == KeyCode::KeyT {
            self.new_workspace();
            return true;
        }
        if ctrl && !shift && !alt && code == KeyCode::KeyN {
            self.new_pane();
            return true;
        }
        if ctrl && !alt {
            match code {
                KeyCode::Equal => self.set_font_size(self.font_size + 1.0),
                KeyCode::Minus => self.set_font_size(self.font_size - 1.0),
                KeyCode::Digit0 => self.set_font_size(self.config.font_size),
                _ => return false,
            }
            return true;
        }
        if shift && !ctrl && !alt && matches!(code, KeyCode::PageUp | KeyCode::PageDown) {
            if let Some(p) = self.focused().and_then(|f| self.panes.get_mut(&f)) {
                let page = p.rows as isize - 1;
                p.term.scroll(if code == KeyCode::PageUp { -page } else { page });
                self.redraw();
            }
            return true;
        }
        false
    }

    fn key(&mut self, event: winit::event::KeyEvent, event_loop: &ActiveEventLoop) {
        // On a phone: back, and a letter with the key row's Ctrl.
        if self.phone_key_event(&event) {
            return;
        }
        let PhysicalKey::Code(code) = event.physical_key else { return };
        // A key typed (not a modifier alone): a selection's copy button goes.
        let modifier = matches!(code, KeyCode::ShiftLeft | KeyCode::ShiftRight | KeyCode::ControlLeft | KeyCode::ControlRight | KeyCode::AltLeft | KeyCode::AltRight | KeyCode::SuperLeft | KeyCode::SuperRight);
        if event.state == ElementState::Pressed && !modifier && self.sel_copy.is_some() {
            self.sel_copy_off();
        }
        // A chip menu's QR code or picture up: a key puts it away.
        if event.state == ElementState::Pressed && !modifier && self.close_chip_panel() {
            return;
        }
        if self.settings.is_some() {
            if event.state == ElementState::Pressed {
                self.settings_key(&event);
            }
            return;
        }
        if self.palette.is_some() {
            if event.state == ElementState::Pressed {
                self.palette_key(&event, event_loop);
            }
            return;
        }
        // A prompt chip's flyout open (promptchips.rs): the keys are its,
        // a modifier alone aside.
        if self.flyout_open() {
            if event.state == ElementState::Pressed && !modifier {
                self.flyout_key(&event);
            }
            return;
        }
        // Path mode on a prompt's path (pathmode.rs): its keys first; one
        // it does not take goes on to the shell.
        if self.path_open() && event.state == ElementState::Pressed && !modifier && self.path_key(&event) {
            return;
        }
        // A name being edited where it is: the keys are its.
        if self.inline.is_some() {
            if event.state == ElementState::Pressed {
                self.inline_key(&event);
            }
            return;
        }
        // A pane's command line open: the keys are its, all but its own key
        // and the other bindings, which shut it or act over it.
        // Without the keys (a click went to the pane), it lets them by:
        // the pane is typed into, the line staying open.
        if self.bar.as_ref().is_some_and(|b| b.focused) && self.editor().is_none() && event.state == ElementState::Pressed {
            if self.mods.alt_key() && code == KeyCode::Semicolon {
                self.toggle_bar();
                return;
            }
            let word_key = matches!(code, KeyCode::Backspace | KeyCode::Delete | KeyCode::ArrowLeft | KeyCode::ArrowRight | KeyCode::KeyB | KeyCode::KeyF | KeyCode::KeyD);
            if !(self.mods.alt_key() || self.mods.super_key()) || (self.mods.alt_key() && word_key && !self.mods.shift_key()) {
                self.bar_key(&event, event_loop);
                return;
            }
        }
        // The pane you are in has an editor: the keys are its, but for those
        // that go about the window.
        if self.editor().is_some() && (event.state != ElementState::Pressed || self.editor_key(&event)) {
            return;
        }
        if self.copy_mode.is_some() && self.palette.is_none() && self.settings.is_none() {
            if event.state == ElementState::Pressed {
                self.copy_mode_key(&event);
            }
            return;
        }
        if self.find.is_some() && self.palette.is_none() && self.settings.is_none() {
            if event.state == ElementState::Pressed {
                self.find_key(&event);
            }
            return;
        }
        if self.switcher.is_some() && event.state == ElementState::Pressed && self.switcher_key(code) {
            return;
        }
        // The machine chip's panel up: the keys are its.
        if self.hosts.is_some() {
            if event.state == ElementState::Pressed {
                self.hosts_key(&event, event_loop);
            }
            return;
        }
        // A key: a running command's card goes (jobcard.rs).
        if event.state == ElementState::Pressed {
            self.close_job_card();
            self.close_split_pop();
        }
        // The history under a header's ⌄ up: the keys are its.
        if self.histpop.is_some() {
            if event.state == ElementState::Pressed {
                self.histpop_key(&event);
            }
            return;
        }
        if self.menu.is_some() && event.state == ElementState::Pressed {
            self.close_overlay();
            if code == KeyCode::Escape {
                return;
            }
        }
        // The sidebar's field with the keys (sidelist.rs): typed there.
        if self.side_list.typing {
            if event.state == ElementState::Pressed {
                self.side_find_key(&event);
            }
            return;
        }
        // A pane's Tools with the keys (its field): typed there, Esc back.
        if self.tools_focus.is_some() {
            if event.state == ElementState::Pressed && self.tools_key(&event) {
                return;
            }
            if event.state == ElementState::Released {
                return;
            }
        }
        if event.state == ElementState::Pressed && self.binding(code, event_loop) {
            return;
        }
        let Some(id) = self.focused() else { return };
        let action = match (event.state, event.repeat) {
            (ElementState::Released, _) => sys::GHOSTTY_KEY_ACTION_RELEASE,
            (_, true) => sys::GHOSTTY_KEY_ACTION_REPEAT,
            _ => sys::GHOSTTY_KEY_ACTION_PRESS,
        };
        let m = self.mods;
        let mut mods = 0u16;
        for (on, bit) in [(m.shift_key(), sys::GHOSTTY_MODS_SHIFT), (m.control_key(), sys::GHOSTTY_MODS_CTRL), (m.alt_key(), sys::GHOSTTY_MODS_ALT), (m.super_key(), sys::GHOSTTY_MODS_SUPER)] {
            if on {
                mods |= bit as u16;
            }
        }
        // On Android winit gives the key only as pressed.
        #[cfg(target_os = "android")]
        let unmodified = event.logical_key.clone();
        #[cfg(not(target_os = "android"))]
        let unmodified = event.key_without_modifiers();
        let unshifted = match unmodified {
            winit::keyboard::Key::Character(s) => s.chars().next().map_or(0, |c| c as u32),
            _ => 0,
        };
        // An input method can drop the text of a key held with Alt; the
        // key's own character stands in for it, so Alt b is still Esc b.
        let logical = match &event.logical_key {
            winit::keyboard::Key::Character(s) => s.as_str(),
            _ => "",
        };
        let text = event.text.as_deref().filter(|t| !t.is_empty()).unwrap_or(if m.alt_key() { logical } else { "" });
        // Enter while a file dropped here is still coming waits for it
        // (ghost.rs).
        if event.state == ElementState::Pressed && self.ghost_key(id, code, m) {
            return;
        }
        // An @ where a word starts at a prompt, and its list, see the key
        // first; then a chip on the line (promptchips.rs): at its edge,
        // the keys for all of it.
        if event.state == ElementState::Pressed && !modifier && self.slash.is_none() {
            let listing = self.pchips.at.is_some();
            if self.at_key(id, code, text) || (!listing && self.prompt_key(id, code)) {
                return;
            }
        }
        // Typed while a command that only prints runs: the command line,
        // with the key in it (jobrow.rs).
        if event.state == ElementState::Pressed && (self.tab_to_bar(id, code) || self.catch_key(id, text)) {
            return;
        }
        // Slash commands at a prompt see the key first.
        if event.state == ElementState::Pressed && self.slash_key(id, code, text, event_loop) {
            return;
        }
        // Broadcasting, every pane in the workspace gets the key, each as
        // its own program would have it.
        if event.state == ElementState::Pressed {
            self.note_typing(id);
            // Typing: a link's card goes.
            if self.card.is_some() || self.card_due.is_some() {
                self.close_card();
            }
            // Typed into, a pane shown for a look is kept (draft.rs): text,
            // or Enter; not a key that only moves about or scrolls.
            if !text.is_empty() || matches!(code, KeyCode::Enter | KeyCode::NumpadEnter) {
                self.keep_pane(id);
            }
            // Typing is beginning fresh: the offer of the last session goes.
            self.dismiss_offer();
        }
        // Ctrl Backspace at a shell prompt: a word rubbed out, as Alt
        // Backspace (Esc DEL) is to tcsh, bash and zsh. In programs it is
        // left as it is.
        let word_back = code == KeyCode::Backspace && m.control_key() && !m.alt_key() && !m.shift_key() && event.state != ElementState::Released;
        for target in self.input_targets(id) {
            let Some(p) = self.panes.get_mut(&target) else { continue };
            let bytes = if word_back && p.shell.at_prompt { b"\x1b\x7f".to_vec() } else { p.term.encode_key(crate::keys::ghostty(code), mods, action, text, unshifted) };
            // Ctrl C to a command running: stopped by hand, so what is
            // queued behind it goes on (told to the session first).
            if bytes == [0x03] {
                self.meant_end(target);
            }
            let Some(p) = self.panes.get_mut(&target) else { continue };
            if crate::debug() && event.state == ElementState::Pressed && target == id {
                eprintln!("key {code:?} mods {m:?} text {:?} logical {logical:?} unshifted {unshifted:#x} -> {bytes:?}", event.text.as_deref());
            }
            if !bytes.is_empty() {
                if event.state == ElementState::Pressed {
                    p.guess_key(guess::typed(&bytes));
                }
                p.pty.write(&bytes);
                if !p.term.at_bottom() {
                    p.term.scroll_to_bottom();
                    self.full = true;
                }
            }
        }
        self.redraw();
    }

    /// The pane under a point, and the cell in it.
    /// The divider under the pointer: grabbed anywhere within 6 px of its
    /// line either side, though the line is drawn 1 px.
    fn divider_at(&self, x: i32, y: i32) -> Option<&Divider> {
        let g = self.px(6.0);
        // Over the panes, the roamer hides the lines under it.
        let covered = self.roam_over() && self.roam_covers(x, y);
        self.all_dividers().filter(|d| !covered || self.roamer.dividers.iter().any(|e| e.span == d.span)).find(|d| Rect { x: d.rect.x - g, y: d.rect.y - g, w: d.rect.w + 2 * g, h: d.rect.h + 2 * g }.contains(x, y))
    }

    fn pane_at(&self, x: i32, y: i32) -> Option<(PaneId, (u16, u16))> {
        // The roamer's, where it is: over the panes, it hides theirs.
        let in_it = self.roam_beside() && self.roam_rect().contains(x, y) || self.roam_over() && self.roam_covers(x, y);
        let ids = if in_it { self.roam_drawn() } else { roamer::drawn_in(self.ws()) };
        ids.into_iter().find_map(|id| {
            let p = self.panes.get(&id)?;
            p.rect.contains(x, y).then(|| {
                let (cw, ch) = self.cell_for(p);
                let cx = ((x - p.content.x).max(0) / cw).min(p.cols as i32 - 1) as u16;
                let cy = ((y - p.content.y).max(0) / ch).min(p.rows as i32 - 1) as u16;
                (id, (cx, cy))
            })
        })
    }

    /// The cell of pane `p`'s text nearest a point: its column, and its row
    /// of the scrollback and screen together. Those from the scrollback that
    /// fill a pane taller than its terminal (see place) are in it too.
    fn text_cell(&self, p: &Pane, x: i32, y: i32) -> (u16, u64) {
        let (cw, ch) = self.cell_for(p);
        let (_, offset, _) = p.term.scrollbar();
        let above = ((p.content.y - p.view.y).max(0) / ch) as i64;
        let row = (y - p.content.y).div_euclid(ch) as i64;
        let row = row.clamp(-above, p.rows as i64 - 1);
        (((x - p.content.x) / cw).clamp(0, p.cols as i32 - 1) as u16, offset.saturating_add_signed(row))
    }

    /// The pane at a point of the window, and the cell of its text there.
    pub(super) fn text_at(&self, (x, y): (i32, i32)) -> Option<(PaneId, (u16, u64))> {
        let (id, _) = self.pane_at(x, y)?;
        Some((id, self.text_cell(self.panes.get(&id)?, x, y)))
    }

    /// What is selected in a pane changed: the rows over its terminal's top
    /// are not its to say so of.
    fn selection_moved(&mut self, id: PaneId) {
        if let Some(p) = self.panes.get_mut(&id).filter(|p| p.content.y > p.view.y) {
            p.full = true;
        }
        self.redraw();
    }

    fn mouse_press(&mut self, button: MouseButton, event_loop: &ActiveEventLoop) {
        // A press off the sidebar lets its field go.
        if self.pointer.0 >= self.sidebar_w() || self.pointer.1 < self.title_h() {
            self.side_find_off();
        }
        // A press off a pane's Tools gives the keys back to the pane.
        if self.tools_focus.is_some() && self.tools_at(self.pointer.0, self.pointer.1).is_none() {
            if let Some(id) = self.tools_focus {
                self.todo_edit_end(id);
            }
            self.tools_focus = None;
            self.tools_dirty = true;
        }
        self.tip_quiet = Some(self.pointer);
        // A chip's flyout up: a press on it is its; anywhere else lets it
        // go, and @'s list.
        if self.flyout_click() {
            return;
        }
        self.prompt_unpick();
        self.close_at();
        // A chip menu's QR code or picture up: a press puts it away.
        if self.close_chip_panel() {
            return;
        }
        // The machine chip's panel up: a press is its (outside it, it shuts;
        // on the chip again, it shuts too).
        if self.hosts.is_some() {
            if button == MouseButton::Left {
                self.hosts_click(event_loop);
            } else {
                self.close_hosts();
            }
            return;
        }
        // Restart to update's card: its Restart (update.rs).
        if button == MouseButton::Left && self.update_card_click() {
            return;
        }
        // The split button's row up: a press on it is its; elsewhere it goes.
        if self.split_pop.is_some() {
            if button == MouseButton::Left && self.split_pop_click(event_loop) {
                return;
            }
            self.close_split_pop();
        }
        // A running command's card up: a press on it is its; elsewhere it
        // goes, and the press goes on (jobcard.rs).
        if self.job_card.is_some() {
            if button == MouseButton::Left && self.job_card_click() {
                return;
            }
            self.close_job_card();
        }
        // The history under a header's ⌄ up: a press is its (outside, it shuts).
        if self.histpop.is_some() {
            if button == MouseButton::Left {
                self.histpop_click();
            } else {
                self.close_histpop();
            }
            return;
        }
        // The workspace switcher up: a press is its (outside it, it shuts).
        if self.switcher.is_some() {
            if button == MouseButton::Left {
                self.switcher_click();
            } else {
                self.close_switcher();
            }
            return;
        }
        // A link's card, over all else: a click on it is its (card.rs).
        // A selection's copy button: a click on it copies; anywhere else, it goes.
        if self.sel_copy.is_some() {
            if button == MouseButton::Left && self.sel_copy_click() {
                return;
            }
            self.sel_copy_off();
        }
        if button == MouseButton::Left && self.transfers_click() {
            return;
        }
        if button == MouseButton::Left && self.card_click() {
            return;
        }
        self.tip_quiet_at = None;
        // A name being edited: a press in it moves the cursor; elsewhere it
        // keeps the name, and goes on to what it is on.
        if self.inline.is_some() {
            if button == MouseButton::Left && self.inline_press() {
                return;
            }
            self.inline_done(true);
        }
        // The command line open: a press in it gives it the keys; one
        // anywhere else gives them back to the pane, the line staying open
        // (its suggestions go), and goes on to what it is on.
        if button == MouseButton::Left && self.menu.is_none() {
            let inside = self.bar_area.is_some_and(|r| r.contains(self.pointer.0, self.pointer.1));
            if let Some(b) = self.bar.as_mut().filter(|b| b.focused != inside) {
                b.focused = inside;
                b.pick = None;
                let id = b.pane;
                if let Some(p) = self.panes.get_mut(&id) {
                    p.full = true;
                }
                self.full = true;
                self.redraw();
            }
        }
        // A side of the quake window: held to drag, or double-clicked.
        if button == MouseButton::Left && self.menu.is_none() && self.quake_side_press() {
            return;
        }
        // A menu open takes the click first: on a row it runs it, elsewhere
        // it goes, whatever was under it.
        if (self.menu.is_some() && self.overlay_click(button, event_loop)) || (button == MouseButton::Left && (self.quake_bar_click() || self.offer_click(event_loop) || self.toast_click(event_loop) || self.mini_click() || self.editor_run_click() || self.editor_press() || self.bar_field_press() || self.bar_click())) || self.settings_click(event_loop) || self.overlay_click(button, event_loop) || (button == MouseButton::Left && self.find_click()) {
            return;
        }
        // A pane's quick bar: a press on a chip is its (quickbar.rs).
        if matches!(button, MouseButton::Left | MouseButton::Right) && self.qbar_click(button == MouseButton::Right) {
            return;
        }
        // The line between a pane and its Tools: held, to drag (tools/).
        if button == MouseButton::Left && self.tools_drag_start(self.pointer.0, self.pointer.1) {
            return;
        }
        // A pane's Tools: a press in it is its (tools/).
        if matches!(button, MouseButton::Left | MouseButton::Right) && self.tools_click(self.pointer.0, self.pointer.1, button == MouseButton::Right) {
            return;
        }
        // A tab middle clicked: closed, as a browser's is.
        if button == MouseButton::Middle && self.quake_bar_middle(event_loop) {
            return;
        }
        if button == MouseButton::Middle && self.title_middle(event_loop) {
            return;
        }
        if button == MouseButton::Left {
            let x = self.pointer.0;
            // The window's edge or corner, within reach: resized from it.
            if self.edge_press() {
                return;
            }
            if self.title_press(event_loop) {
                return;
            }
            // A workspace's dot on the project bar (which runs under the
            // sidebar too), or its machine.
            if self.foot_click() {
                return;
            }
            if self.sidebar_edge_at(x) {
                self.drag = Some(Drag::Sidebar);
                return;
            }
            // A sidebar scrollbar, its thumb held (or brought where pressed).
            if self.side_bar_press(x, self.pointer.1) {
                return;
            }
            if self.side_split_at(x, self.pointer.1) {
                self.drag = Some(Drag::SideSplit);
                return;
            }
            // A pane's scrollbar.
            // A pane's ↓, scrolled back: to the bottom.
            if self.scroll_down_press() {
                return;
            }
            if self.scroll_press() {
                return;
            }
            if self.side_kill_click(event_loop) {
                return;
            }
            if self.sidebar_click() {
                return;
            }
        }
        let (x, y) = self.pointer;
        if button == MouseButton::Left && self.mods.control_key() && self.open_link() {
            return;
        }
        // A pane's corner handle takes it, to drop somewhere else.
        if button == MouseButton::Left {
            if let Some(pane) = self.handle_at(x, y) {
                self.drag = Some(Drag::Pane(dnd::Carry { pane, from: (x, y), moving: false, over: None }));
                if let Some(w) = &self.window {
                    w.set_cursor(CursorIcon::Grabbing);
                }
                return;
            }
        }
        // A tag on a caption: MULTI takes the pane in or out of typing into
        // several; TEE and FILTER stop. Without captions, there being no
        // tags, a click anywhere on a pane takes it in or out.
        if button == MouseButton::Left {
            let tag = self.multi_tags.iter().find(|(r, _, _)| r.contains(x, y)).map(|(_, id, kind)| (*id, *kind));
            let bare = if self.config.captions { None } else { self.pane_at(x, y).map(|(id, _)| id).filter(|id| self.typed_into(*id).is_some()).map(|id| (id, watch::Tag::Multi)) };
            if let Some((id, kind)) = tag.or(bare) {
                match kind {
                    watch::Tag::Port(port) => self.open_port(port),
                    // The command group: its card at once while it runs (as
                    // resting on it opens it); else the pane's commands.
                    watch::Tag::Job => {
                        self.set_focus(id);
                        let r = self.multi_tags.iter().find(|(_, p, k)| *p == id && *k == watch::Tag::Job).map(|(r, ..)| *r).unwrap_or_default();
                        if !self.open_job_card_now(id, r) {
                            self.open_histpop(id, r);
                        }
                    }
                    // ⌄, beside the group: the pane's commands (histpop.rs).
                    watch::Tag::History => {
                        self.set_focus(id);
                        let r = self.multi_tags.iter().find(|(_, p, k)| *p == id && *k == watch::Tag::History).map(|(r, ..)| *r).unwrap_or_default();
                        self.open_histpop(id, r);
                    }
                    watch::Tag::Stop if self.mods.shift_key() => self.kill_job(id),
                    watch::Tag::Stop => self.stop_job(id),
                    watch::Tag::Bell => {
                        let on = self.panes.get(&id).is_some_and(|p| p.shell.notify);
                        self.set_notify(id, !on);
                    }
                    watch::Tag::Multi => self.toggle_multi_pane(id),
                    watch::Tag::Tee => self.open_tag_menu(id, kind),
                    watch::Tag::TeeStop => self.stop_tee(id),
                    watch::Tag::Minimize => self.minimize(id),
                    watch::Tag::Keep => self.keep_pane(id),
                    watch::Tag::TextSize => {
                        self.set_focus(id);
                        self.pane_text_step(None);
                    }
                    watch::Tag::Pin => {
                        self.set_focus(id);
                        self.open_roam_menu();
                    }
                    watch::Tag::PaneCog => {
                        self.set_focus(id);
                        let r = self.multi_tags.iter().find(|(_, p, k)| *p == id && *k == watch::Tag::PaneCog).map(|(r, ..)| *r).unwrap_or_default();
                        self.open_pane_menu(id, (r.x, r.y + r.h + self.px(2.0)));
                    }
                    watch::Tag::Project => {
                        self.set_focus(id);
                        let r = self.multi_tags.iter().find(|(_, p, k)| *p == id && *k == watch::Tag::Project).map(|(r, ..)| *r).unwrap_or_default();
                        self.open_project_menu(id, (r.x, r.y + r.h + self.px(2.0)));
                    }
                    watch::Tag::Close => {
                        self.set_focus(id);
                        self.close_pane(event_loop);
                    }
                    watch::Tag::Focus => {
                        self.set_focus(id);
                        let ws = self.here_mut();
                        ws.zoom = if ws.zoom.is_some() { None } else { Some(id) };
                        self.changed();
                    }
                    watch::Tag::Split => {
                        self.set_focus(id);
                        self.close_split_pop();
                        let dir = self.split_way(id);
                        self.split(dir);
                    }
                    watch::Tag::Filter => self.stop_filter(id),
                    watch::Tag::Notify => self.set_notify(id, false),
                }
                return;
            }
        }
        // A divider, within reach of its line: before the pane it reaches
        // into gets the press (its program, its caption, its text).
        if button == MouseButton::Left {
            if self.roam_edge_press() || self.roam_press() {
                return;
            }
            if let Some(d) = self.divider_at(x, y).cloned() {
                // Twice on the same line: what is either side of it swapped.
                let again = self.divider_click.take().is_some_and(|(at, path, gap)| at.elapsed() < Duration::from_millis(400) && path == d.path && gap == d.gap);
                if again {
                    self.split_in(&d.span).root.swap_at(&d.path, d.gap);
                    self.changed();
                    return;
                }
                self.divider_click = Some((Instant::now(), d.path.clone(), d.gap));
                self.drag = Some(Drag::Divider(d));
                return;
            }
        }
        if let (Some((id, _)), Some(b)) = (self.pane_at(x, y), App::button_of(button)) {
            // (A left click on a link lit is the link's, as its chip and hand say.)
            let on_link = button == MouseButton::Left && self.link.as_ref().is_some_and(|l| l.pane == id);
            if button != MouseButton::Right && self.mouse_to_program(id) && !self.mods.control_key() && !on_link && self.caption_at(x, y).is_none() {
                self.set_focus(id);
                self.mouse_held = Some((id, b));
                self.send_mouse(id, sys::GHOSTTY_MOUSE_ACTION_PRESS, Some(b));
                return;
            }
        }
        // The command line's text, right clicked: a text box's menu.
        if button == MouseButton::Right && (self.quake_bar_menu() || self.title_menu() || self.sidebar_menu() || self.editor_menu() || self.bar_field_menu() || self.mini_menu() || self.space_menu() || self.foot_menu()) {
            return;
        }
        // A tag on a caption, right clicked: what can be done with it.
        if button == MouseButton::Right {
            if let Some((id, kind)) = self.multi_tags.iter().find(|(r, _, _)| r.contains(x, y)).map(|(_, id, kind)| (*id, *kind)) {
                return self.open_tag_menu(id, kind);
            }
        }
        if button == MouseButton::Right {
            if let Some((id, _)) = self.pane_at(x, y) {
                self.set_focus(id);
            }
            // On a chip: its own menu; anywhere else the pane's.
            if let Some(link) = self.link_at_point((x, y)) {
                return self.open_chip_menu(link);
            }
            self.open_menu();
            return;
        }
        if button == MouseButton::Left {
            if let Some(pane) = self.caption_at(x, y) {
                // Twice on the header: the pane renamed in place (G1: no
                // pencil; Rename is the ⋮ menu's first item too).
                if self.caption_click.take().is_some_and(|(p, t)| p == pane && t.elapsed() < Duration::from_millis(400)) {
                    self.set_focus(pane);
                    self.rename_pane(pane);
                    return;
                }
                self.caption_click = Some((pane, Instant::now()));
                self.drag = Some(Drag::Pane(dnd::Carry { pane, from: (x, y), moving: false, over: None }));
                return;
            }
            if let Some(&(_, i)) = self.tabs.iter().find(|(r, _)| r.contains(x, y)) {
                self.go_to(i);
                return;
            }
        }
        let Some((id, _)) = self.pane_at(x, y) else { return };
        self.set_focus(id);
        match button {
            MouseButton::Left => {
                let Some((_, cell)) = self.text_at((x, y)) else { return };
                // One click, two (a word), three (the line), then round again.
                // The third may land anywhere on the row the second did.
                let n = match self.last_click {
                    Some((t, c, n)) if t.elapsed() < Duration::from_millis(400) && (c == cell || (n == 2 && c.1 == cell.1)) => n % 3 + 1,
                    _ => 1,
                };
                self.last_click = Some((Instant::now(), cell, n));
                // A link, a path, a hash...: one click copies it (let go
                // where pressed, below), two open it (as Ctrl click does).
                let on_link = self.link.clone().filter(|l| l.pane == id);
                if let (2, Some(link)) = (n, on_link.clone()) {
                    self.link = Some(link);
                    self.drag = None;
                    self.close_card();
                    self.open_link();
                    return;
                }
                let Some(p) = self.panes.get_mut(&id) else { return };
                if n > 1 {
                    if n == 2 {
                        p.term.select_word(cell);
                    } else {
                        p.term.select_line(cell);
                    }
                    self.drag = None;
                    self.selected();
                } else {
                    p.term.clear_selection();
                    self.drag = Some(Drag::Select { pane: id, from: cell });
                    // On a link: let go here, and it is copied.
                    self.link_press = on_link.map(|l| ((x, y), l));
                }
                self.selection_moved(id);
            }
            MouseButton::Middle => self.paste(true),
            _ => {}
        }
    }

    /// The divider to light: the one dragged, else the one in reach of the
    /// pointer (when nothing floats over the panes).
    fn divider_to_light(&self, x: i32, y: i32) -> Option<Rect> {
        match &self.drag {
            Some(Drag::Divider(d)) => self.all_dividers().find(|e| e.path == d.path && e.gap == d.gap && e.span == d.span).map(|e| e.rect),
            Some(_) => None,
            None if self.menu.is_some() || self.palette.is_some() || self.settings.is_some() || self.switcher.is_some() || self.histpop.is_some() || self.hosts.is_some() => None,
            None => self.divider_at(x, y).map(|d| d.rect),
        }
    }

    /// The band a lit divider is drawn as: 3 px across its 1 px line,
    /// centered on it (a pixel into each pane), as thick as a sash is to be
    /// seen as something to grab, no thicker.
    fn divider_band(&self, r: Rect) -> Rect {
        let t = self.px(3.0).max(3);
        if r.w <= r.h {
            Rect { x: r.x + r.w / 2 - t / 2, w: t, ..r }
        } else {
            Rect { y: r.y + r.h / 2 - t / 2, h: t, ..r }
        }
    }

    /// A divider lit (its band in the accent, see draw_divider_lit) or no
    /// longer: its line the ground again, the panes the band ran over drawn
    /// again.
    fn light_divider(&mut self, lit: Option<Rect>) {
        if lit == self.divider_lit {
            return;
        }
        if let Some(old) = self.divider_lit.take() {
            // The line as it was; the panes it ran over, drawn again.
            self.canvas.fill(old, self.card_ground());
            self.damage.push(old);
            let band = self.divider_band(old);
            for p in self.panes.values_mut() {
                let r = p.rect;
                if r.x < band.x + band.w && band.x < r.x + r.w && r.y < band.y + band.h && band.y < r.y + r.h {
                    p.full = true;
                }
            }
        }
        self.divider_lit = lit;
        self.redraw();
    }

    fn draw_divider_lit(&mut self) {
        // The layout moved under it (the line dragged, a pane split): the
        // line where it is now, or none if it is gone.
        self.divider_lit = match &self.drag {
            Some(Drag::Divider(d)) => self.all_dividers().find(|e| e.path == d.path && e.gap == d.gap && e.span == d.span).map(|e| e.rect),
            _ => self.divider_lit.filter(|r| self.all_dividers().any(|d| d.rect == *r)),
        };
        if let Some(r) = self.divider_lit {
            let r = self.divider_band(r);
            self.canvas.fill(r, self.cur_accent);
            self.damage.push(r);
        }
    }

    fn mouse_move(&mut self, x: i32, y: i32) {
        self.pointer = (x, y);
        self.float_track(x, y);
        // The sidebar tucked away: shown over the panes from the left edge.
        self.peek_track(x, y);
        self.roam_track(x, y);
        if self.histpop.is_some() {
            return self.histpop_hover(x, y);
        }
        // Restart to update's card, up: the pointer on it is its (an
        // arrow, not the terminal's text cursor under it).
        if self.update_card_track(x, y) {
            return;
        }
        // A narrow pane's header under the pointer shows its buttons: drawn
        // again as the pointer comes and goes.
        let narrow = self.px(500.0);
        let cap = self.caption_h();
        let over = self.panes.iter().find(|(_, p)| p.rect.w < narrow && Rect { h: cap, ..p.rect }.contains(x, y)).map(|(id, _)| *id);
        if over != self.hdr_over {
            for id in [self.hdr_over, over].into_iter().flatten() {
                if let Some(p) = self.panes.get_mut(&id) {
                    p.full = true;
                }
            }
            self.hdr_over = over;
            self.redraw();
        }
        // The split button's row, up or due (splitpop.rs).
        if self.split_pop_track(x, y) {
            return;
        }
        // A pane's quick bar: its chip lit (quickbar.rs).
        if self.qbar_hover(x, y) {
            return;
        }
        // A waiting command's item held: dragged to another place (bar.rs).
        if self.queue_drag_move(y) {
            return;
        }
        // The line between a pane and its Tools: dragged, or the pointer for it.
        if self.tools_drag_move(x, y) {
            return;
        }
        // A pane's Tools: what the pointer is on lit; the move its there.
        if self.tools_hover(x, y) {
            // (Come straight from the title bar: its button let go.)
            self.title_leave();
            return;
        }
        // A running command's card, up or due (jobcard.rs).
        if self.job_card_track(x, y) {
            return;
        }
        // The workspace switcher up: the pointer is its.
        if self.hosts.is_some() {
            return self.hosts_hover(x, y);
        }
        if self.switcher.is_some() {
            return self.switcher_hover(x, y);
        }
        // A workspace's tab held: the move is its (titlebar.rs).
        if self.title_drag_move(x) {
            return;
        }
        let lit = self.divider_to_light(x, y);
        self.light_divider(lit);
        // Onto a caption or off it: its pencil and cog come or go.
        let cap = if self.menu.is_some() || self.drag.is_some() { self.caption_hover } else { self.caption_at(x, y) };
        if cap != self.caption_hover {
            for id in [self.caption_hover, cap].into_iter().flatten() {
                if let Some(p) = self.panes.get_mut(&id) {
                    p.full = true;
                }
            }
            self.caption_hover = cap;
            self.redraw();
        }
        if self.tip_quiet_at.is_some_and(|r| !r.contains(x, y)) {
            self.tip_quiet = None;
            self.tip_quiet_at = None;
        }
        let on_foot = self.foot_hover();
        if self.offer_hover(x, y) || self.find_hover(x, y) || self.settings_hover(x, y) || self.overlay_hover(x, y) {
            // The arrow over them all, as Chrome's own menus have it.
            if let Some(w) = &self.window {
                w.set_cursor(CursorIcon::Default);
            }
            return;
        }
        // Over a toast: its buttons lit, the pointer theirs.
        if self.drag.is_none() && self.toast_hover(x, y) {
            return;
        }
        // On the project bar: its pointer, set; not the pane's behind it.
        if self.drag.is_none() && on_foot {
            return;
        }
        if matches!(self.drag, Some(Drag::Sidebar)) {
            return self.sidebar_drag_to(x);
        }
        if matches!(self.drag, Some(Drag::SideBar { .. })) {
            return self.side_bar_drag(y);
        }
        if matches!(self.drag, Some(Drag::SideSplit)) {
            return self.side_split_drag_to(y);
        }
        if self.drag.is_none() && (self.quake_side_hover(x, y) || self.sidebar_hover(x, y) || self.scroll_hover(x, y)) {
            return;
        }
        match &self.drag {
            Some(Drag::Divider(d)) => {
                let fraction = match d.dir {
                    Dir::Across => (x - d.span.x) as f32 / d.span.w.max(1) as f32,
                    Dir::Down => (y - d.span.y) as f32 / d.span.h.max(1) as f32,
                };
                let (path, gap, span) = (d.path.clone(), d.gap, d.span);
                self.split_in(&span).root.drag(&path, gap, fraction);
                self.changed();
            }
            Some(Drag::Pane(_)) => self.carry_move(x, y),
            Some(Drag::Roam) => self.roam_edge_drag(x, y),
            Some(Drag::Sidebar | Drag::SideSplit | Drag::SideBar { .. }) => {}
            Some(Drag::QuakeGrip) => self.quake_grip_move(),
            Some(Drag::Scroll { .. }) => self.scroll_drag(y),
            Some(Drag::QuakeSide(_)) => self.quake_side_move(),
            Some(Drag::Side(_)) => self.side_drag_move(x, y),
            None if self.mouse_held.is_some() => {
                let (id, b) = self.mouse_held.unwrap();
                self.send_mouse(id, sys::GHOSTTY_MOUSE_ACTION_MOTION, Some(b));
            }
            Some(Drag::Select { .. }) if self.carried.is_some() => self.redraw(),
            // Pressed on a chip and moved past a few pixels: the chip is
            // carried, not text selected (chipdrag.rs).
            Some(Drag::Select { .. }) if self.link_press.as_ref().is_some_and(|((px, py), _)| (x - px).abs().max((y - py).abs()) > self.px(5.0)) => {
                if let Some((_, link)) = self.link_press.take() {
                    self.chip_drag_start(link);
                }
            }
            Some(Drag::Select { pane, from }) => {
                let (pane, from) = (*pane, *from);
                let to = self.panes.get(&pane).map(|p| self.text_cell(p, x, y));
                if let (Some(p), Some(to)) = (self.panes.get_mut(&pane), to.filter(|to| *to != from)) {
                    p.term.select_rows(from, to);
                    self.selection_moved(pane);
                }
            }
            None => {
                // On the card of a link: its buttons, the card kept (card.rs).
                if self.transfers_hover(x, y) || self.sel_copy_hover(x, y) || self.card_hover(x, y) {
                    return;
                }
                if self.quake_bar_hover(x, y) || self.mini_hover(x, y) || self.editor_drag(x, y) || self.edge_hover(x, y) || self.title_hover(x, y) || self.editor_run_hover(x, y) || self.editor_hover(x, y) || self.bar_field_drag(x, y) || self.bar_field_hover(x, y) || self.bar_hover(x, y) || self.multi_hover(x, y) || self.handle_hover(x, y) {
                    return;
                }
                // The link under the pointer looked for again only as the
                // pointer goes to another cell (a path is looked for on disk).
                let cell = self.text_at((x, y));
                if cell != self.link_cell {
                    self.link_cell = cell;
                    self.update_link();
                }
                // With Ctrl held, a link's: a program following the mouse is
                // not told of it.
                if self.link.is_some() && self.mods.control_key() {
                    return;
                }
                // A program that follows every move of the mouse is told of it.
                if let Some((id, _)) = self.pane_at(x, y).filter(|(id, _)| self.mouse_to_program(*id)) {
                    self.send_mouse(id, sys::GHOSTTY_MOUSE_ACTION_MOTION, None);
                }
                let on_divider = self.roam_edge(x, y).or_else(|| self.divider_at(x, y).map(|d| d.dir));
                // On a pane's caption, the hand: it is clicked, and dragged to
                // carry the pane. On empty space, the arrow: no text there.
                let cap = self.caption_h();
                let on_caption = self.pane_at(x, y).and_then(|(id, _)| self.panes.get(&id)).is_some_and(|p| y < p.rect.y + cap);
                let on_space = self.ws().spaces.iter().any(|s| self.panes.get(s).is_some_and(|p| p.rect.contains(x, y)));
                if let Some(w) = &self.window {
                    w.set_cursor(match on_divider {
                        Some(Dir::Across) => CursorIcon::ColResize,
                        Some(_) => CursorIcon::RowResize,
                        // As Chrome: the hand for a link only; its own buttons and
                        // headers the arrow.
                        None if self.link_clicks() => CursorIcon::Pointer,
                        None if on_caption => CursorIcon::Default,
                        None if on_space => CursorIcon::Default,
                        None => CursorIcon::Text,
                    });
                }
            }
        }
    }

    fn mouse_release(&mut self) {
        if self.queue_drag_end() {
            return;
        }
        if self.tools_drag_end() {
            return;
        }
        if self.title_drag_end() {
            return;
        }
        if matches!(self.drag, Some(Drag::QuakeSide(_))) {
            return self.quake_side_end();
        }
        if self.scroll_release() {
            return;
        }
        if let Some(Drag::Side(c)) = self.drag {
            self.drag = None;
            return self.side_drag_drop(c);
        }
        if matches!(self.drag, Some(Drag::QuakeGrip)) {
            return self.quake_grip_end();
        }
        if matches!(self.drag, Some(Drag::Roam)) {
            self.drag = None;
            return;
        }
        if matches!(self.drag, Some(Drag::Sidebar)) {
            self.drag = None;
            return;
        }
        if matches!(self.drag, Some(Drag::SideBar { .. })) {
            self.drag = None;
            self.side_dirty = true;
            return self.redraw();
        }
        if matches!(self.drag, Some(Drag::SideSplit)) {
            self.drag = None;
            if !crate::quake_mode() {
                persist::save_sidebar(self.sidebar_open, self.sidebar_width, self.side_ws_frac);
            }
            return;
        }
        self.bar_field_release();
        self.editor_release();
        if let Some((id, b)) = self.mouse_held.take() {
            self.send_mouse(id, sys::GHOSTTY_MOUSE_ACTION_RELEASE, Some(b));
            return;
        }
        if let Some(Drag::Pane(c)) = self.drag {
            self.ghost = None;
            self.drag = None;
            self.carry_drop(c);
            self.full = true;
            return self.redraw();
        }
        self.settings_release();
        let pressed = self.link_press.take();
        // A chip carried: dropped where it is let go (chipdrag.rs).
        if self.carried.is_some() {
            self.drag = None;
            return self.carried_drop();
        }
        if let Some(Drag::Select { .. }) = self.drag.take() {
            // A click on a link, let go where it was pressed: it is copied.
            // Dragged away from it, the press selected. The link is the one
            // pressed: the press, starting a selection, put out the lit one.
            let reach = self.px(4.0);
            if let Some((_, link)) = pressed.filter(|((px, py), _)| (self.pointer.0 - px).abs().max((self.pointer.1 - py).abs()) <= reach) {
                self.copy_link(link);
                return;
            }
            self.selected();
        }
    }

    /// Text selected with the mouse: the selection a middle click pastes
    /// at once; for the clipboard, a copy button by the pointer (card.rs),
    /// as Google Docs and Notion have it.
    fn selected(&mut self) {
        let some = self.focused().and_then(|f| self.panes.get(&f)).and_then(|p| p.term.selection_text()).is_some_and(|t| !t.is_empty());
        if some {
            self.copy(true);
            self.sel_copy_at(self.pointer);
        }
    }

    /// Alt Shift K J U D G: the pane you are in scrolled back a line, on a
    /// line, up or down half its height, or to the bottom. (A program on
    /// the whole screen, vim's, has nothing to scroll back to.)
    fn scroll_keys(&mut self, code: KeyCode) {
        let Some(p) = self.focused().and_then(|f| self.panes.get_mut(&f)) else { return };
        let half = (p.rows as isize / 2).max(1);
        match code {
            KeyCode::KeyK => p.term.scroll(-1),
            KeyCode::KeyJ => p.term.scroll(1),
            KeyCode::KeyU => p.term.scroll(-half),
            KeyCode::KeyD => p.term.scroll(half),
            _ => p.term.scroll_to_bottom(),
        }
        self.redraw();
    }

    fn scroll(&mut self, lines: isize) {
        if self.histpop.is_some() {
            return self.histpop_wheel(lines);
        }
        let (x, y) = self.pointer;
        let Some((id, _)) = self.pane_at(x, y) else { return };
        if self.mouse_to_program(id) {
            let wheel = if lines < 0 { sys::GHOSTTY_MOUSE_BUTTON_FOUR } else { sys::GHOSTTY_MOUSE_BUTTON_FIVE };
            // One wheel event a notch, a notch being three lines.
            for _ in 0..lines.unsigned_abs().div_ceil(3).min(10) {
                self.send_mouse(id, sys::GHOSTTY_MOUSE_ACTION_PRESS, Some(wheel));
            }
            return;
        }
        let Some(p) = self.panes.get_mut(&id) else { return };
        // On the alternate screen (a pager, an editor) there is nothing
        // to scroll back to: the wheel moves the cursor, as arrows do.
        if p.term.alternate_screen() {
            let key = if lines < 0 { sys::GHOSTTY_KEY_ARROW_UP } else { sys::GHOSTTY_KEY_ARROW_DOWN };
            for _ in 0..lines.unsigned_abs() {
                let b = p.term.encode_key(key, 0, sys::GHOSTTY_KEY_ACTION_PRESS, "", 0);
                p.pty.write(&b);
            }
        } else {
            p.term.scroll(lines);
        }
        self.redraw();
    }

    /// Reads in what the panes wrote.
    fn drain(&mut self, event_loop: &ActiveEventLoop) {
        self.woken.store(false, Ordering::Release);
        self.replay_held();
        while let Ok(req) = self.requests.try_recv() {
            self.answer(req, event_loop);
        }
        // Sessions reached again: what each holds, taken up once the rest of
        // what came is (see below), unless what a session says next needs it
        // first.
        let mut back: Vec<(usize, Vec<crate::mux::Held>)> = Vec::new();
        let mut exited = Vec::new();
        // Panes a session did not give back on reconnecting (see taken_back).
        let mut lost: Vec<PaneId> = Vec::new();
        let mut shown: Option<Vec<PaneId>> = None;
        let mut any = false;
        let searched = self.find.as_ref().map(|f| f.pane);
        let mut search_again = false;
        while let Ok(out) = self.rx.try_recv() {
            crate::debuglog::count(match &out {
                Output::Bytes(..) => "heard output",
                Output::Exit(..) => "heard exit",
                Output::Mode(..) => "heard mode",
                Output::Ran(..) => "heard ran",
                Output::TeeLines(..) | Output::TeeEnd(..) => "heard tee",
                Output::Proc(..) => "heard proc",
                Output::Back(..) => "heard back",
                Output::Failed(..) => "heard failed",
                Output::Listing(..) => "heard listing",
                Output::Taken(..) => "heard taken",
                Output::Workspaces(..) => "heard workspaces",
                Output::Numbers(..) => "heard numbers",
                Output::Size(..) => "heard size",
                Output::Restarting(..) => "heard restarting",
                Output::Reopen(..) => "heard reopen",
                Output::Projects(..) => "heard projects",
                Output::Gone(..) => "heard gone",
            });
            match out {
                // What a terminal printed, to each pane showing it.
                Output::Bytes(id, mut bytes) => {
                    let shown_list = shown.get_or_insert_with(|| {
                        let mut v = Vec::new();
                        if let Some(ws) = self.workspaces.get(self.current) {
                            ws.root.panes(&mut v);
                        }
                        v.extend(self.roam_all());
                        v
                    });
                    let views = self.views(id);
                    let single = views.len() == 1;
                    for (n, id) in views.into_iter().enumerate() {
                        let watched = self.panes.get(&id).is_some_and(|p| p.filter.is_some());
                        let owned: Option<Vec<u8>> = if watched {
                            let input = if single { std::mem::take(&mut bytes) } else { bytes.clone() };
                            Some(self.watch_output(id, input))
                        } else {
                            None
                        };
                        let slice: &[u8] = owned.as_deref().unwrap_or(&bytes);
                        // Printed below a view scrolled back: the pane drawn
                        // again once, for the dot on its ↓ (scrollbar.rs).
                        let news = self.scrollbars.get(&id).is_some_and(|b| !b.news_seen()) && self.scrolled_back(id);
                        if let Some(p) = self.panes.get_mut(&id) {
                            p.term.write(slice);
                            p.printed = Instant::now();
                            p.full |= news;
                            search_again |= searched == Some(id);
                            if !p.has_images && has_kitty_graphics(slice) {
                                p.has_images = true;
                            }
                            if !shown_list.contains(&id) && !p.activity && p.started.elapsed() > Duration::from_secs(3) && p.resized.elapsed() > Duration::from_secs(2) {
                                p.activity = true;
                                self.full = true;
                            }
                            any = true;
                        }
                        // Once for the terminal, not each pane showing it.
                        if n == 0 {
                            self.check_triggers(id, slice);
                        }
                        if self.is_minimized(id) {
                            self.note_last_line(id, slice);
                        }
                        self.shell_events(id);
                        if let Some(p) = self.panes.get_mut(&id) {
                            p.guess_heard();
                        }
                        if n == 0 {
                            self.queue_tick(id);
                        }
                        if let Some(i) = self.popout_of(id) {
                            self.popouts[i].window.request_redraw();
                        }
                    }
                }
                Output::Exit(id) => exited.extend(self.views(id)),
                Output::Mode(id, raw) => {
                    let views = self.views(id);
                    for v in &views {
                        if let Some(p) = self.panes.get_mut(v) {
                            p.pty.raw = raw;
                        }
                    }
                    if let (true, Some(v)) = (raw, views.first()) {
                        self.queue_tick(*v);
                    }
                }
                // The size its program writes for now: another window's, when
                // that one was typed into last. Drawn at that size here too, so
                // what the program draws for it (as Claude Code redraws its
                // foot) lands where it should.
                Output::Size(id, cols, rows) => {
                    let (cw, ch) = self.pane_cell(id);
                    let (cw, ch) = (cw as u32, ch as u32);
                    // Answering for it while it is at this window's size.
                    // Any of its views here: one in a workspace not shown
                    // keeps an old size.
                    let views = self.views(id);
                    let ours = views.iter().filter_map(|v| self.panes.get(v)).any(|p| (cols, rows) == p.want);
                    if let Some(p) = views.first().and_then(|v| self.panes.get(v)) {
                        p.pty.speaks.set(ours);
                    }
                    for id in self.views(id) {
                        if let Some(p) = self.panes.get_mut(&id) {
                            p.theirs = (cols, rows) != p.want;
                        }
                        if let Some(p) = self.panes.get_mut(&id).filter(|p| (p.cols, p.rows) != (cols, rows)) {
                            crate::debuglog::log(format!("pane {id:x}: the session says {cols}x{rows}"));
                            p.resized = Instant::now();
                            p.term.resize(cols, rows, cw, ch);
                            p.cols = cols;
                            p.rows = rows;
                            p.lines.clear();
                            p.full = true;
                            self.redraw();
                        }
                    }
                }
                Output::Ran(id, cmd) => {
                    if let Some(v) = self.views(id).first() {
                        self.queue_ran(*v, cmd);
                    }
                }
                Output::Proc(id, proc) => {
                    let mut proc_changed = false;
                    for v in self.views(id) {
                        if let Some(p) = self.panes.get_mut(&v) {
                            let changed = p.pty.proc != proc || p.fg_since.0 != proc.pgrp;
                            // Another program in front, or the shell again: its
                            // header says so now, and its clock starts.
                            if p.fg_since.0 != proc.pgrp || p.pty.proc.busy != proc.busy || p.pty.proc.fg != proc.fg {
                                p.caption_due = true;
                            }
                            if p.fg_since.0 != proc.pgrp {
                                p.fg_since = (proc.pgrp, Instant::now());
                            }
                            p.pty.proc = proc.clone();
                            // An ssh begun or ended: its rows are elsewhere.
                            Self::follow_logins(p);
                            proc_changed |= changed;
                        }
                    }
                    if proc_changed {
                        self.redraw();
                    }
                }
                Output::TeeLines(id, n) => self.views(id).into_iter().for_each(|v| self.tee_lines(v, n)),
                Output::TeeEnd(id, n, e) => self.views(id).into_iter().for_each(|v| self.tee_ended(v, n, e.clone())),
                // Another machine's connection dropped: reached again unseen,
                // the window as it was meanwhile. Gone for good (this
                // machine's session ended, or the other runs another jot): the
                // window goes.
                // Its server swapped for a newer one (`jot restart`): this
                // machine's too, reached again by its socket; nothing is said.
                Output::Restarting(k) => {
                    if let Some(m) = self.machines.get_mut(k) {
                        m.restarting = true;
                    }
                }
                // `jot restart`: this window closed and opened again as
                // the jot installed now, as it was.
                // Its own session's jot restart only: another machine's restarts
                // there, and is reached again (Gone).
                Output::Reopen(0, exe) => self.reopen_as(&exe),
                Output::Reopen(k, _) => crate::debuglog::log(format!("machine {k}: jot restart there; this window stays")),
                // Another machine's terminals in its projects, with their names
                // there (each machine keeps its own).
                Output::Projects(k, list) => {
                    if projects::take_told(k, list) {
                        self.full = true;
                        self.side_dirty = true;
                    }
                }
                Output::Gone(k) if self.machines.get(k).is_some_and(|m| m.restarting) => {
                    crate::debuglog::log(format!("machine {k}: its server is restarting, reaching it again"));
                    self.machines[k].restarting = false;
                    self.machines[k].client.reconnect();
                }
                Output::Gone(k) if self.machines.get(k).is_some_and(|m| m.host.is_some() && m.client.connected()) => {
                    crate::debuglog::log(format!("machine {k}: link lost, reaching it again"));
                    self.machines[k].client.reconnect();
                    self.set_title();
                }
                // Another machine that cannot be talked to again: said; its
                // panes stay as they were.
                Output::Gone(k) if k > 0 => {
                    let host = self.machines.get(k).and_then(|m| m.host.clone()).unwrap_or_default();
                    self.toast_with(&format!("Lost {host}"), "Its panes run on there", Some(0xE5484D), None, Some(("Reconnect", crate::palette::Action::Reconnect(k))));
                }
                Output::Gone(_) => {
                    match &self.mux.host {
                        Some(h) => eprintln!("jot: lost {h} (its panes run on there; jot ssh {h} takes them up again)"),
                        None => eprintln!("jot: the session ended"),
                    }
                    self.mux.detach();
                    event_loop.exit();
                    return;
                }
                Output::Back(k, held) => back.push((k, held)),
                Output::Failed(k, why) => self.not_reached(k, &why),
                Output::Listing(k, mut l, procs, titles) => {
                    if let Some(m) = self.machines.get_mut(k) {
                        m.procs = procs.into_iter().map(|(p, fg, busy, cwd)| (p, (fg, busy, cwd))).collect();
                        m.titles = titles.into_iter().collect();
                    }
                    // Terminals let go of here a moment ago, which a list asked
                    // for before then leaves out: kept, until the session lists
                    // them itself, so that their rows do not blink out.
                    self.let_go_at.retain(|(_, _, at)| at.elapsed() < Duration::from_secs(5));
                    let shown_here: Vec<u64> = self.panes.keys().map(|id| crate::mux::split_id(*id)).filter(|t| t.0 == k).map(|t| t.1).collect();
                    if let Some(m) = self.machines.get(k) {
                        for (_, sid, _) in self.let_go_at.iter().filter(|t| t.0 == k) {
                            let listed = l.iter().any(|x| x.panes.contains(sid));
                            if !listed && !shown_here.contains(sid) {
                                if let Some(old) = m.listing.iter().find(|x| !x.label.is_empty() && x.panes == [*sid]) {
                                    l.push(old.clone());
                                }
                            }
                        }
                    }
                    // Drawn again only when what it lists changed.
                    let changed = self.machines.get(k).is_some_and(|m| m.listing.len() != l.len() || m.listing.iter().zip(&l).any(|(a, b)| a.spec != b.spec || a.label != b.label || a.running != b.running));
                    if let Some(m) = self.machines.get_mut(k) {
                        if changed || m.listing_meta.len() != l.len() {
                            m.listing_meta = l.iter().map(|entry| ListedMeta::parse(&entry.spec)).collect();
                        }
                        m.listing = l;
                    }
                    if changed {
                        crate::debuglog::log(format!("machine {k}: its listing changed ({} entries)", self.machines.get(k).map_or(0, |m| m.listing.len())));
                        self.full = true;
                        self.redraw();
                    }
                }
                Output::Taken(k, held) => self.taken(k, held),
                Output::Workspaces(k, specs, held) => {
                    // Its shared workspaces come after what it holds: that
                    // first, or their terminals would be taken for gone.
                    if let Some(i) = back.iter().position(|(m, _)| *m == k) {
                        let (k, held) = back.remove(i);
                        lost.extend(self.taken_back(k, held));
                        self.connected(k);
                    }
                    self.sync_workspaces(k, specs, held)
                }
                // Its terminals' numbers, the same in every window.
                Output::Numbers(k, numbers) => {
                    self.session_numbers.insert(k, numbers.into_iter().map(|(p, n)| (p, n as usize)).collect());
                    self.number_terminals();
                    self.full = true;
                    self.redraw();
                }
            }
        }
        if let (true, Some(id)) = (search_again, searched) {
            self.find_output(id);
        }
        for (k, held) in back {
            lost.extend(self.taken_back(k, held));
            self.connected(k);
        }
        // Not given back when the session was reached again: closed here,
        // but never ended there. Its shell may well be running (a session
        // that gave back less than it has, a window that lost track of it);
        // ending it would kill what runs in it (jot restart did, once). Let
        // go instead (Release): still running, listed in the sidebar.
        for id in lost {
            if self.panes.contains_key(&id) && !self.is_space(id) {
                crate::debuglog::log(format!("pane {id:x}: not given back on reconnecting; let go, not ended"));
                if let Some(p) = self.panes.get_mut(&id) {
                    p.pty.end = false;
                }
                if !self.back_under(id) {
                    self.close(id, event_loop);
                }
            }
        }
        if !exited.is_empty() {
            for id in exited {
                // Empty space's shell was ended on purpose: the space stays.
                if self.panes.contains_key(&id) && !self.is_space(id) {
                    // Exited (exit, Ctrl D): ended, not to be listed as running
                    // on; what the pane showed before back in it (A|B|C, Alt N
                    // in A, exit: A|B|C again), else the pane closed.
                    if let Some(p) = self.panes.get_mut(&id) {
                        p.pty.end = true;
                    }
                    if !self.back_under(id) {
                        self.close(id, event_loop);
                    }
                }
            }
            pty::reap();
        }
        if any {
            self.redraw();
        }
    }

    /// The captions: the title the program set, else the folder and
    /// what is running in it.
    fn refresh_captions(&mut self) {
        if self.captions_at.elapsed() < Duration::from_millis(500) {
            return;
        }
        self.captions_at = Instant::now();
        let mut changed = false;
        for p in self.panes.values_mut() {
            let raw_title = p.term.title();
            let title = plain_title(&raw_title).to_string();
            let caption = if !title.trim().is_empty() {
                title
            } else {
                let folder = p.pty.cwd().map(|c| folder_name(&c)).unwrap_or_default();
                match p.pty.foreground() {
                    Some(fg) if p.pty.busy() => format!("{folder}: {fg}"),
                    _ => folder,
                }
            };
            // Set by a program running in it (the shell not at its prompt):
            // its name for the terminal, in the sidebar and on the quake bar
            // as in its caption.
            let running = !p.shell.at_prompt && (p.shell.running.is_some() || p.pty.busy());
            let titled = (running && !raw_title.trim().is_empty()).then(|| caption.clone());
            if titled != p.program_title {
                p.program_title = titled;
                changed = true;
            }
            if caption != p.caption {
                p.caption = caption;
                changed = true;
            }
        }
        let now = clock();
        if now != self.clock {
            self.clock = now;
            changed = true;
        }
        if changed {
            self.full = true;
        }
    }

    /// The accent and theme now, and every pane in its workspace's theme.
    /// Each workspace's accent, and whether it was given one rather than
    /// choosing it.
    pub(super) fn ws_accents(&self) -> Vec<(u32, bool)> {
        let named: Vec<(&str, Option<&str>)> = self.workspaces.iter().map(|w| (w.name.as_str(), w.accent.as_deref())).collect();
        let by_place = crate::theme::workspace_accents(&named, self.accent, self.config.workspace_colors);
        // The color given it and kept (looks.rs), unless it chose one or
        // workspaces are not colored.
        self.workspaces
            .iter()
            .zip(by_place)
            .map(|(w, placed)| match w.tint.as_deref() {
                Some(t) if w.accent.is_none() && self.config.workspace_colors => (self.tint_color(t), t != "default"),
                _ => placed,
            })
            .collect()
    }

    pub(super) fn retint(&mut self) {
        let ws = self.workspaces.get(self.current);
        self.cur_theme = ws.and_then(|w| w.theme.as_deref()).map(Theme::by_name).unwrap_or(self.theme);
        self.cur_accent = self.ws_accents().get(self.current).map_or(self.accent, |a| a.0);
        let mut wanted: Vec<(PaneId, &'static Theme)> = Vec::new();
        for ws in &self.workspaces {
            let t = ws.theme.as_deref().map(Theme::by_name).unwrap_or(self.theme);
            let mut ids = Vec::new();
            ws.root.panes(&mut ids);
            // Its own theme, else its project's, else its workspace's; its
            // project's tint over that.
            wanted.extend(ids.into_iter().map(|id| (id, self.pane_theme(id, t))));
        }
        wanted.extend(self.roam_all().into_iter().map(|r| (r, self.pane_theme(r, self.theme))));
        for (id, t) in wanted {
            if let Some(p) = self.panes.get_mut(&id) {
                if !std::ptr::eq(p.theme, t) {
                    p.term.set_theme(t);
                    p.theme = t;
                    p.full = true;
                    self.full = true;
                }
            }
        }
    }

    fn draw(&mut self) {
        let t0 = Instant::now();
        self.take_resize();
        let meta_due = self.full || self.side_dirty || self.theme_preview.is_some() || self.captions_at.elapsed() >= Duration::from_millis(500);
        if meta_due {
            self.retint();
        }
        self.refresh_captions();
        if meta_due || self.full {
            self.number_terminals();
        }
        self.note_focus();
        self.set_title();
        // Toasts and the tooltip float: taken off at the start of each
        // frame (what they covered put back) and drawn again at its end,
        // over whatever changed, so that one up does not have every frame
        // draw the whole window again.
        if self.tip_shown.is_some() {
            self.tip_last = Some(Instant::now());
        }
        let raw_tip = self.tooltip();
        let had_raw_tip = raw_tip.is_some();
        self.tip_shown = raw_tip;
        // No tooltip on what was just clicked (its menu opened and shut,
        // say), until the pointer has left it.
        if let (Some(q), Some((r, _))) = (self.tip_quiet, &self.tip_shown) {
            if r.contains(q.0, q.1) {
                self.tip_quiet_at = Some(*r);
                self.tip_shown = None;
            } else {
                self.tip_quiet = None;
            }
        }
        // Not at once: after the pointer rests on it a moment, as Chrome's
        // and Claude Code's (tooltip.rs); at once again while one was just up.
        match (&self.tip_shown, self.tip_wait) {
            (Some((r, _)), Some((wr, at, now))) if wr == *r => {
                if !now && at.elapsed() < tooltip::TIP_DELAY {
                    self.tip_shown = None;
                }
            }
            (Some((r, _)), _) => {
                let warm = self.tip_last.is_some_and(|t| t.elapsed() < tooltip::TIP_WARM);
                self.tip_wait = Some((*r, Instant::now(), warm));
                if !warm {
                    self.tip_shown = None;
                }
            }
            (None, _) => {
                if !had_raw_tip {
                    self.tip_wait = None;
                }
            }
        }
        // If any floating overlay, tooltip, toast, or CPU fallback is active,
        // materialize any panes whose CPU canvas pixels were deferred during GPU
        // VRAM scroll-blitting before `floats_off` / overlays blend over them.
        if self.has_any_overlay() {
            for p in self.panes.values_mut() {
                if p.canvas_stale {
                    p.full = true;
                    p.canvas_stale = false;
                }
            }
        }
        let asked = std::mem::take(&mut self.full);
        // The sidebar alone drawn again would go over the palette, a menu
        // or the settings, when one is up: the window then.
        let over = self.palette.is_some() || self.menu.is_some() || self.settings.is_some();
        // So too a menu from a link's strip: the strip under the menu, which
        // is no float, and neither over the other.
        let held = self.menu.is_some() && self.card.as_ref().is_some_and(|c| c.held.is_some());
        // And one over what floats over the panes itself, drawn every frame: the
        // sidebar slid in, the roamer. It went under them.
        let floats = self.menu.is_some() && (self.peek_moving() || self.roam_over());
        let full = asked || (self.side_dirty && over) || held || floats;
        crate::debuglog::count(match (full, asked) {
            (false, _) => "frame partial",
            (true, true) => "frame full (asked)",
            _ => "frame full (an overlay up)",
        });
        self.floats_off(full);
        if full {
            // The sidebar's button, tucked away, is placed again this frame.
            self.side_toggle = None;
        }
        let mut ids: Vec<PaneId> = if let Some(z) = self.ws().zoom {
            vec![z]
        } else {
            let mut v = Vec::new();
            self.ws().root.panes(&mut v);
            v
        };
        // The roamer beside them: its panes as the others'.
        if self.roam_beside() {
            ids.extend(self.roam_drawn());
        }
        if full {
            // The ground, but where a pane paints its own (all of it under
            // its caption, a full frame drawing every pane).
            let cap_h = self.caption_h();
            let holes: Vec<Rect> = ids
                .iter()
                .filter(|id| !self.ws().spaces.contains(id) && !self.ws().minimized.contains(id))
                .filter_map(|id| self.panes.get(id).map(|p| p.rect))
                .filter(|r| r.h > cap_h && r.w > 0)
                .map(|r| Rect { x: r.x, y: r.y + cap_h, w: r.w, h: r.h - cap_h })
                .collect();
            let whole = Rect { x: 0, y: 0, w: self.canvas.width, h: self.canvas.height };
            let ground = self.card_ground();
            self.canvas.fill_except(whole, &holes, ground);
            self.damage.push(whole);
        }
        let focus = self.focused();
        // Under the palette or the menu, panes are
        // drawn only when all of it is, so that what they write does not
        // land on top.
        let floating = self.palette.is_some() || self.menu.is_some() || self.settings.is_some();
        // Panes drawn again this frame: their editors go over them again.
        let mut drawn: Vec<PaneId> = Vec::new();
        // A phone on its list: the list alone, no terminal under it.
        if (full || !floating) && !self.phone_list() {
            for (n, id) in ids.iter().enumerate() {
                // Empty space: plain ground, no more.
                if self.ws().spaces.contains(id) {
                    if full {
                        if let Some(r) = self.panes.get(id).map(|p| p.rect) {
                            self.canvas.fill(r, mix(self.cur_theme.bg, 0x000000, 70));
                            self.damage.push(r);
                        }
                    }
                    continue;
                }
                // A minimized pane is its row, drawn apart; its number kept.
                if self.ws().minimized.contains(id) {
                    continue;
                }
                let before = self.damage.len();
                // Its number, its terminal's: the same in the sidebar.
                let number = self.term_number(*id).unwrap_or(n + 1);
                let is_focus = Some(*id) == focus;
                self.draw_pane(*id, number, full, is_focus);
                if self.damage.len() > before {
                    drawn.push(*id);
                    self.card_edge(*id, is_focus);
                }
            }
        }
        if full {
            self.draw_roam_tab();
        }
        // Each pane's Tools, beside it (tools/).
        self.draw_tools(full);
        if full || self.side_dirty || self.peek_moving() {
            self.draw_sidebar();
        }
        self.side_dirty = false;
        self.draw_divider_lit();
        self.draw_titlebar(full);
        self.quake_bar_frame(full || self.quake_dirty);
        self.quake_dirty = false;
        self.draw_quake_sides();
        if full || self.mini_dirty {
            self.draw_minimized();
        }
        self.mini_dirty = false;
        if full && self.config.status_line {
            self.draw_status();
        }
        self.draw_foot(full);
        // The roamer, floaty or looked at from its tab: over the panes.
        self.draw_roam_over();
        // A pane carried floats (see floats_off): drawn every frame, over
        // what changed under it, the window not drawn whole for each move.
        self.draw_carry();
        if full {
            self.draw_side_carry();
        }
        self.draw_editors(full, &drawn);
        // Floats (see floats_off): drawn again every frame, over whatever
        // changed under them.
        if self.find.is_some() {
            self.draw_find();
        }
        if self.copy_mode.is_some() {
            self.draw_scroll_hint();
        }
        // The command line over a program that takes the keyboard.
        self.draw_bar_float();
        // The overlays float too (see floats_off): each drawn every frame
        // over what changed, none making the window draw whole. The menu
        // has its own way (draw_menu).
        self.draw_palette();
        if held {
            self.draw_card();
        }
        if full {
            self.draw_menu(true);
        } else if self.menu_relit {
            self.draw_menu(false);
        }
        self.draw_settings();
        self.draw_offer();
        self.draw_slash();
        self.draw_flyout();
        self.draw_path_tag();
        self.draw_at();
        self.draw_bar_list();
        self.menu_relit = false;
        if self.menu.is_none() {
            self.menu_under = None;
        }
        // Last, over all else: the toasts, then the tooltip (see floats_off).
        self.draw_toasts();
        if !held {
            self.draw_card();
        }
        self.draw_chip_panel();
        self.draw_transfers();
        self.draw_carried();
        self.draw_copied();
        self.draw_sel_copy();
        self.draw_switcher();
        self.draw_hosts();
        self.draw_histpop();
        self.draw_job_card();
        self.draw_split_pop();
        self.draw_update_card();
        self.draw_tooltip();
        self.appear_frame_end();
        let drawn = t0.elapsed();
        self.poll_gpu_ready();
        coalesce_damage(&mut self.damage, self.canvas.width, self.canvas.height);
        // How much is sent to the screen.
        let sent: i64 = self.damage.iter().map(|d| d.w.max(0) as i64 * d.h.max(0) as i64).sum();
        self.present();
        if crate::debug() {
            eprintln!("frame: drawn {:.2} ms, shown {:.2} ms, sent {} kpx", drawn.as_secs_f64() * 1000.0, (t0.elapsed() - drawn).as_secs_f64() * 1000.0, sent / 1000);
        }
        // Start background GPU discovery right after frame #1 is on screen so
        // Vulkan driver loading never contends with startup rendering.
        if let Some(display) = self.gpu_display.take() {
            let (tx, rx) = channel();
            let proxy = self.proxy.clone();
            crate::gpu::init_async(display, move |ready| {
                let _ = tx.send(ready);
                let _ = proxy.send_event(());
            });
            self.gpu_rx = Some(rx);
        }
    }

    /// Where a pane's grid goes (its `content`), and how many rows from
    /// its scrollback fill the pane over it. Its terminal is one size, the
    /// one its program writes for, though windows on this machine and
    /// others show it, each its own size (see mux server's size_for); each
    /// fills its pane with it all the same, as if its own:
    /// - taller: the rows over its top, from the scrollback, above it (not
    ///   for a full-screen program, whose screen has none);
    /// - shorter: the rows down to its last with text in it or its cursor,
    ///   whichever is lower, its cursor kept in view;
    /// - narrower: moved left only as far as its cursor needs, to be seen.
    fn place(p: &Pane, cursor: &vt::Cursor, cw: i32, ch: i32) -> (Rect, i32) {
        let view = p.view;
        let (vcols, vrows) = ((view.w / cw.max(1)).max(1), (view.h / ch.max(1)).max(1));
        let (cols, rows) = (p.cols as i32, p.rows as i32);
        let (mut sx, mut sy, mut above) = (0, 0, 0);
        if vrows > rows {
            if !p.term.alt_screen() {
                let (_, offset, _) = p.term.scrollbar();
                above = (vrows - rows).min(offset.min(i32::MAX as u64) as i32);
                sy = above;
            }
        } else if vrows < rows {
            let last = p.lines.iter().rposition(|l| l.iter().any(|c| *c != ' ')).map_or(0, |i| i as i32 + 1);
            let end = if cursor.visible { last.max(cursor.y as i32 + 1) } else { last };
            let mut start = (end - vrows).clamp(0, rows - vrows);
            if cursor.visible && (cursor.y as i32) < start {
                start = cursor.y as i32;
            }
            sy = -start;
        }
        if vcols < cols && cursor.visible && cursor.x as i32 >= vcols {
            sx = -(cursor.x as i32 - vcols + 1).min(cols - vcols);
        }
        (Rect { x: view.x + sx * cw, y: view.y + sy * ch, w: view.w - sx * cw, h: view.h - sy * ch }, above)
    }

    /// A pane drawn: at its own text size, its fonts in the window's place
    /// while it is (textsize.rs).
    fn draw_pane(&mut self, id: PaneId, n: usize, full: bool, focused: bool) {
        let swapped = self.swap_pane_fonts(id);
        self.draw_pane_inner(id, n, full, focused);
        if let Some(step) = swapped {
            self.unswap_pane_fonts(step);
        }
    }

    fn draw_pane_inner(&mut self, id: PaneId, n: usize, full: bool, focused: bool) {
        let (cw, ch) = (self.fonts.cell_w, self.fonts.cell_h);
        // Fast idle early-exit BEFORE querying overlays, find spans, link spans,
        // prompt chips, or scrollbars (avoids per-frame work for untouched split panes).
        let stale_bar = self.panes.get(&id).is_some_and(|p| p.canvas_stale) && (self.scroll_up(id) || self.scrolled_back(id));
        // Path mode draws its own cursor on the path (pathmode.rs).
        let path_hides = self.path_hides_cursor(id);
        let (mut full, dirty, cursor, guessed, guess_was, guess_stale, content, above, caption_due, rows, cols) = {
            let Some(p) = self.panes.get_mut(&id) else { return };
            let mut full = full || p.full || stale_bar;
            p.full = false;
            if full {
                p.canvas_stale = false;
            }
            let dirty = p.term.update();
            // The cursor moved with nothing written, as a shell moves it back
            // a word with backspaces: its old row and its new are drawn again.
            let mut cursor = p.term.cursor();
            if path_hides {
                cursor.visible = false;
            }
            let guessed = p.guess_drawn(&mut cursor);
            let guess_was = p.guess.drawn.take();
            p.guess.drawn = guessed.as_ref().map(|g| g.y);
            let guess_stale = std::mem::take(&mut p.guess.stale) || guess_was != p.guess.drawn;
            let cursor_now = cursor.visible.then_some((cursor.x, cursor.y));
            // Where its grid goes in the pane: moved when its terminal is
            // another window's size and that changed what of it is in view.
            let (content, above) = Self::place(p, &cursor, cw, ch);
            if content != p.content {
                p.content = content;
                full = true;
            }
            // Its header alone due (its clock): drawn here when nothing else
            // is, else with the rest below.
            let caption_due = std::mem::take(&mut p.caption_due) && !full;
            if dirty == 0 && !full && cursor_now == p.cursor_was && !guess_stale {
                if caption_due {
                    self.draw_caption_of(id, n, focused, true);
                }
                return;
            }
            (full, dirty, cursor, guessed, guess_was, guess_stale, content, above, caption_due, p.rows, p.cols)
        };
        let _ = &mut full;
        let cap_h = self.caption_h();
        let (sel, tfg) = (self.cur_theme.selection, self.cur_theme.fg);
        let min_contrast = self.config.min_contrast;
        let (hl_all, hl_pick) = self.find_spans(id, rows, cols);
        let (link_sp, link_color) = (self.link_spans(id), self.cur_accent);
        let color_marks = links::ColorMarks::from(self.config.color_marks.as_str());
        let (chip_pad, chip_radius) = (self.px(2.0), self.px(4.0));
        let copy_cur = self.copy_cursor(id);
        // The paths and links on the line typed at its prompt (promptchips.rs).
        let prompt_sp = self.prompt_chip_spans(id);
        let ring_w = self.px(1.5).max(1);
        // Path mode's cursor: a block, or thin while typing (pathmode.rs).
        let path_cur = self.path_cursor(id);
        let path_ring = self.path_ring(id);
        let beam_w = self.px(2.0).max(2);
        let card_radius = self.card_radius();
        let has_float_btn = self.float_pane == Some(id);
        let has_cmd_bars = self.config.command_bars;
        let prev_bar = self.scrollbars.get(&id).map(|b| (b.shown, b.down));
        let bar_will_draw = stale_bar || self.scroll_up(id) || self.scrolled_back(id);
        let gpu_only_scroll = !self.has_any_overlay() && !bar_will_draw;
        let Some(p) = self.panes.get_mut(&id) else { return };
        let cursor_now = cursor.visible.then_some((cursor.x, cursor.y));
        let (dfg, dbg) = p.term.colors();
        let rect = p.rect;
        let view = p.view;
        let prior_damage_overlaps = !full && self.damage.iter().any(|d| d.x < rect.x + rect.w && d.x + d.w > rect.x && d.y < rect.y + rect.h && d.y + d.h > rect.y);
        if full {
            let whole = Rect { x: rect.x, y: rect.y + cap_h, w: rect.w, h: rect.h - cap_h };
            self.canvas.fill(whole, dbg);
            // On screen too, past its rows (the bit under the last row,
            // where a scrollbar's foot or its ↓ was drawn).
            self.damage.push(whole);
        }
        let prev_cursor_was = p.cursor_was;
        let mut extra_buf = [0u16; 4];
        let mut extra_len = 0usize;
        if let Some((_, y)) = prev_cursor_was {
            extra_buf[extra_len] = y;
            extra_len += 1;
        }
        if cursor.visible {
            extra_buf[extra_len] = cursor.y;
            extra_len += 1;
        }
        if guess_stale || guessed.is_some() {
            if let Some(y) = guess_was {
                extra_buf[extra_len] = y;
                extra_len += 1;
            }
            if let Some(y) = p.guess.drawn {
                extra_buf[extra_len] = y;
                extra_len += 1;
            }
        }
        let extra = &extra_buf[..extra_len];
        p.cursor_was = cursor_now;
        let mut row = Vec::new();
        // With pictures in it, the pane is drawn whole, pictures over text.
        let mut placements = if p.has_images { p.term.placements() } else { Vec::new() };
        placements.sort_by_key(|pl| pl.z);
        let canvas = &mut self.canvas;
        let fonts = &mut self.fonts;
        let damage = &mut self.damage;
        let scroll_copies = &mut self.scroll_copies;
        let cols_n = p.cols as usize;
        let lines = &mut p.lines;
        if lines.len() != p.rows as usize {
            lines.resize(p.rows as usize, Vec::new());
        }
        use crate::font::LIG_SYM;
        // A row drawn with its top at `top`: row `y` of the grid, or one
        // from the scrollback over it (below 0, as vt::Span has it).
        let has_hl = !hl_all.is_empty() || !hl_pick.is_empty();
        let mut joined_buf: Vec<char> = Vec::new();
        let mut over_buf: Vec<Option<u32>> = Vec::new();
        let mut hide_buf: Vec<bool> = Vec::new();
        let mut ligs_buf: Vec<u16> = Vec::with_capacity(cols_n);
        let mut run_buf: String = String::with_capacity(cols_n);
        let mut paint = |canvas: &mut Canvas, top: i32, y: i32, cells: &[Cell], row_chars: &[char], prev: Option<&[char]>, next: Option<&[char]>, wrapped_any: &mut bool| {
            if top < view.y || top + ch > view.y + view.h.max(ch) || top + ch > rect.y + rect.h {
                return;
            }
            // The row across the whole pane, so its edges match. On a full
            // frame the whole pane was already filled with `dbg` above.
            let line = Rect { x: rect.x, y: top, w: rect.w, h: ch };
            if !full {
                canvas.fill(line, dbg);
            }
            // Columns moved off its left (the pane narrower than its
            // terminal) are not drawn over the room beside the text.
            let left_edge = if content.x < view.x { view.x } else { rect.x };
            let right_edge = rect.x + rect.w;
            let clip = Rect { x: left_edge, y: top, w: right_edge - left_edge, h: ch };
            let raw_colors = |c: &Cell, x: u16, y: i32| -> (u32, u32) {
                let (mut fg, mut bg) = (c.fg.unwrap_or(dfg), c.bg.unwrap_or(dbg));
                if c.flags & vt::INVERSE != 0 {
                    std::mem::swap(&mut fg, &mut bg);
                }
                if c.selected {
                    bg = sel;
                }
                if c.flags & vt::FAINT != 0 {
                    fg = mix(bg, fg, 150);
                }
                if has_hl {
                    App::match_colors(&hl_all, &hl_pick, x, y, fg, bg)
                } else {
                    (fg, bg)
                }
            };
            // Coalesce contiguous cells with the same non-default bg into one fill,
            // while recording `has_color_trigger` and `active_len` in the same pass
            // so later passes skip redundant full-row scans and trailing empty cells.
            let mut row_uniform_bg = true;
            let mut has_color_trigger = false;
            let mut active_len = 0usize;
            let mut run_bg = dbg;
            let mut run_x0 = 0i32;
            let mut run_w = 0i32;
            for (x, c) in cells.iter().enumerate() {
                if c.ch == '#' || c.ch == '(' {
                    has_color_trigger = true;
                }
                if (c.ch != '\0' && c.ch != ' ') || c.underline() || c.flags & vt::STRIKE != 0 {
                    active_len = x + 1;
                }
                let (_, bg) = raw_colors(c, x as u16, y);
                let cx = content.x + x as i32 * cw;
                if bg != dbg && cx >= left_edge && cx + cw <= right_edge {
                    row_uniform_bg = false;
                    if bg == run_bg && run_w > 0 && cx == run_x0 + run_w {
                        run_w += cw;
                    } else {
                        if run_w > 0 {
                            canvas.fill(Rect { x: run_x0, y: top, w: run_w, h: ch }, run_bg);
                        }
                        run_bg = bg;
                        run_x0 = cx;
                        run_w = cw;
                    }
                } else if run_w > 0 {
                    canvas.fill(Rect { x: run_x0, y: top, w: run_w, h: ch }, run_bg);
                    run_w = 0;
                }
            }
            if run_w > 0 {
                canvas.fill(Rect { x: run_x0, y: top, w: run_w, h: ch }, run_bg);
            }
            // Colours written in the row (#3E63DD, rgb(), hsl()) shown as the
            // setting has it (links::ColorMarks): their text drawn over what
            // is drawn here, in the colour of over and not at all where hide.
            over_buf.clear();
            hide_buf.clear();
            let joins_prev = prev.is_some();
            let joins_next = next.is_some();
            let may_have_color = color_marks != links::ColorMarks::Off
                && (has_color_trigger
                    || (joins_prev && prev.is_some_and(|p| p.contains(&'#') || p.contains(&'(')))
                    || (joins_next && next.is_some_and(|n| n.contains(&'#') || n.contains(&'('))));
            if may_have_color {
                let row_len = row_chars.len();
                let (scan_slice, off): (&[char], usize) = if joins_prev || joins_next {
                    joined_buf.clear();
                    if let (true, Some(p)) = (joins_prev, prev) {
                        joined_buf.extend_from_slice(&p[..p.len().min(cols_n)]);
                    }
                    let off = joined_buf.len();
                    joined_buf.extend_from_slice(row_chars);
                    if let (true, Some(n)) = (joins_next, next) {
                        joined_buf.extend_from_slice(&n[..n.len().min(cols_n)]);
                    }
                    (&joined_buf, off)
                } else {
                    (&row_chars[..active_len.min(row_len)], 0)
                };
                let cspans = links::color_spans(scan_slice);
                if !cspans.is_empty() {
                    over_buf.resize(cells.len(), None);
                    hide_buf.resize(cells.len(), false);
                    for (s, e, rgb, alpha) in cspans {
                        if e <= off || s >= off + row_len {
                            continue;
                        }
                        // Its part on this row, and whether it begins here.
                        let (x0, x1, starts_here) = (s.saturating_sub(off), (e - off).min(row_len), s >= off);
                        if !starts_here || e > off + row_len {
                            *wrapped_any = true;
                        }
                        let cell = |x: usize| Rect { x: content.x + x as i32 * cw, y: top, w: cw, h: ch };
                        let span = Rect { x: content.x + x0 as i32 * cw, y: top, w: (x1 - x0) as i32 * cw, h: ch };
                        if span.x < left_edge || span.x + span.w > right_edge {
                            continue;
                        }
                        // A see-through colour over a small checkerboard.
                        let checker = |canvas: &mut Canvas, r: Rect| {
                            let s = (ch / 4).max(2);
                            let mut yy = r.y;
                            while yy < r.y + r.h {
                                let mut xx = r.x;
                                while xx < r.x + r.w {
                                    let odd = ((xx - r.x) / s + (yy - r.y) / s) % 2 == 1;
                                    canvas.fill(Rect { x: xx, y: yy, w: s.min(r.x + r.w - xx), h: s.min(r.y + r.h - yy) }, if odd { 0x5A5A5A } else { 0x8A8A8A });
                                    xx += s;
                                }
                                yy += s;
                            }
                        };
                        let seen = if alpha < 255 { mix(0x727272, rgb, alpha as u32) } else { rgb };
                        let radius = (ch / 5).max(2);
                        let pill = Rect { x: span.x - 1, y: top + 1, w: span.w + 2, h: ch - 2 };
                        let underline = |canvas: &mut Canvas| canvas.fill(Rect { x: span.x, y: top + ch - (ch / 7).max(3), w: span.w, h: (ch / 7).max(3) }, seen);
                        let square = |canvas: &mut Canvas, at: Rect| {
                            let s = (ch * 11 / 20).min(cw).max(4);
                            let r = Rect { x: at.x + (at.w - s) / 2, y: at.y + (at.h - s) / 2, w: s, h: s };
                            canvas.round_fill(r, (s / 4).max(1), mix(dbg, tfg, 70), 255);
                            let inner = Rect { x: r.x + 1, y: r.y + 1, w: r.w - 2, h: r.h - 2 };
                            canvas.round_fill(inner, (s / 4).max(1), seen, 255);
                        };
                        let space_before = starts_here && x0 > 0 && row_chars[x0 - 1] == ' ' && content.x + (x0 as i32 - 1) * cw >= left_edge;
                        match color_marks {
                            links::ColorMarks::Background => {
                                if alpha < 255 {
                                    checker(canvas, Rect { x: span.x, y: top + 1, w: span.w, h: ch - 2 });
                                }
                                canvas.round_fill(pill, radius, rgb, alpha as u32);
                                // One close to the pane's own ground (#111 on a
                                // dark theme): a faint edge, so it shows.
                                if crate::canvas::contrast(seen, dbg) < 1.4 {
                                    canvas.ring(pill, radius, 1, mix(dbg, tfg, 70));
                                }
                                for o in over_buf.iter_mut().take(x1).skip(x0) {
                                    *o = Some(crate::canvas::on(seen));
                                }
                            }
                            links::ColorMarks::Soft => {
                                canvas.round_fill(pill, radius, rgb, (alpha as u32 * 85 / 255).max(20));
                                canvas.fill(Rect { x: span.x, y: top + ch - 3, w: span.w, h: 2 }, seen);
                            }
                            links::ColorMarks::Underline => underline(canvas),
                            // The square marks where it begins; the row it runs
                            // on to has none of its own.
                            links::ColorMarks::Square => {
                                if space_before {
                                    square(canvas, cell(x0 - 1));
                                }
                            }
                            links::ColorMarks::Mixed => {
                                // Marked where it begins by a square (a space before
                                // it, or its own #): nothing on the row it runs on to.
                                let squared = (s > 0 && scan_slice[s - 1] == ' ') || scan_slice[s] == '#';
                                if !starts_here && squared {
                                } else if space_before {
                                    square(canvas, cell(x0 - 1));
                                } else if starts_here && row_chars[x0] == '#' {
                                    // The hex's own # drawn as its colour.
                                    square(canvas, cell(x0));
                                    hide_buf[x0] = true;
                                } else {
                                    underline(canvas);
                                }
                            }
                            links::ColorMarks::Off => {}
                        }
                    }
                }
            }
            // The link lit: a chip behind its cells on this row, the text's
            // color faint, a little past them each side (the grid can't
            // make room), kept in the pane.
            let mut row_has_chips = false;
            for s in link_sp.iter().filter(|s| s.y == y) {
                row_has_chips = true;
                let x0 = (content.x + s.x0 as i32 * cw - chip_pad).max(left_edge);
                let x1 = (content.x + (s.x1 as i32 + 1) * cw + chip_pad).min(right_edge);
                if x1 > x0 {
                    canvas.round_fill(Rect { x: x0, y: top + 1, w: x1 - x0, h: ch - 2 }, chip_radius, tfg, 34);
                }
            }
            // A chip on the line typed at the prompt: the same, always there;
            // ringed when picked, its flyout open.
            for (s, ring) in prompt_sp.iter().filter(|(s, _)| s.y == y) {
                row_has_chips = true;
                let x0 = (content.x + s.x0 as i32 * cw - chip_pad).max(left_edge);
                let x1 = (content.x + (s.x1 as i32 + 1) * cw + chip_pad).min(right_edge);
                if x1 > x0 {
                    let r = Rect { x: x0, y: top + 1, w: x1 - x0, h: ch - 2 };
                    canvas.round_fill(r, chip_radius, tfg, 34);
                    if *ring {
                        canvas.ring(r, chip_radius, ring_w, mix(dbg, tfg, 210));
                    }
                }
            }
            // Path mode's path (pathmode.rs): a chip, ringed, wherever hover
            // found it.
            for s in path_ring.iter().filter(|s| s.y == y as i32) {
                row_has_chips = true;
                let x0 = (content.x + s.x0 as i32 * cw - chip_pad).max(left_edge);
                let x1 = (content.x + (s.x1 as i32 + 1) * cw + chip_pad).min(right_edge);
                if x1 > x0 {
                    let r = Rect { x: x0, y: top + 1, w: x1 - x0, h: ch - 2 };
                    canvas.round_fill(r, chip_radius, tfg, 34);
                    canvas.ring(r, chip_radius, ring_w, mix(dbg, tfg, 210));
                }
            }
            if let Some((py, px_, beam)) = path_cur.filter(|c| c.0 == y as i32) {
                let cx = content.x + px_ as i32 * cw;
                if beam {
                    canvas.fill(Rect { x: cx, y: top + 1, w: beam_w, h: ch - 2 }, tfg);
                } else {
                    canvas.round_fill(Rect { x: cx, y: top + 1, w: cw, h: ch - 2 }, 2, tfg, 120);
                }
                let _ = py;
            }
            // Ligatures: each run of symbols, as => or !=, shaped, and the
            // cells whose glyph that changes drawn with the shaped one.
            ligs_buf.clear();
            let mut any_lig = false;
            if fonts.ligatures && active_len >= 2 {
                let mut stack_run = [0u8; 256];
                let mut i = 0;
                while i < active_len {
                    if !cells[i].ch.is_ascii_graphic() {
                        i += 1;
                        continue;
                    }
                    let bold = cells[i].flags & vt::BOLD != 0;
                    let mut j = i;
                    let mut has_sym = false;
                    let mut prev_w = false;
                    while j < active_len && cells[j].ch.is_ascii_graphic() && (cells[j].flags & vt::BOLD != 0) == bold {
                        let b = cells[j].ch as u8;
                        if LIG_SYM[b as usize] {
                            has_sym = true;
                        } else if b == b'w' {
                            if prev_w {
                                has_sym = true;
                            }
                            prev_w = true;
                        } else {
                            prev_w = false;
                        }
                        j += 1;
                    }
                    // Shaped only when there are symbols (or "ww") in it to join.
                    let rlen = j - i;
                    if rlen >= 2 && has_sym {
                        let run_str: &str = if rlen <= stack_run.len() {
                            for k in 0..rlen {
                                stack_run[k] = cells[i + k].ch as u8;
                            }
                            // SAFETY: every char in `cells[i..j]` passed `is_ascii_graphic()`.
                            unsafe { std::str::from_utf8_unchecked(&stack_run[..rlen]) }
                        } else {
                            run_buf.clear();
                            for c in &cells[i..j] {
                                run_buf.push(c.ch);
                            }
                            run_buf.as_str()
                        };
                        if let Some(diffs) = fonts.shape(run_str, bold) {
                            if !any_lig {
                                ligs_buf.resize(cells.len(), 0);
                                any_lig = true;
                            }
                            for &(k, id) in diffs {
                                ligs_buf[i + k as usize] = id;
                            }
                        }
                    }
                    i = j;
                }
            }
            let on_dbg = if row_has_chips { crate::canvas::on(dbg) } else { 0 };
            let mut last_pair: (u32, u32, u32) = (u32::MAX, u32::MAX, 0);
            let cursor_block_y = cursor.visible && focused && cursor.y as i32 == y && cursor.style == sys::GHOSTTY_CURSOR_STYLE_BLOCK;
            let draw_len = if cursor_block_y { active_len.max((cursor.x as usize + 1).min(cells.len())) } else { active_len };
            let row_solid_ok = !row_has_chips && over_buf.is_empty();
            let font_gen = fonts.cache_gen;
            let mut prev_right = i32::MIN;
            for (x, c) in cells[..draw_len].iter().enumerate() {
                let left = content.x + x as i32 * cw;
                if left < left_edge {
                    continue;
                }
                let on_cursor = cursor_block_y && cursor.x as usize == x;
                let has_glyph = c.flags & vt::INVISIBLE == 0 && c.ch != '\0' && c.ch != ' ';
                let has_deco = c.underline() || c.flags & vt::STRIKE != 0;
                if !has_glyph && !has_deco && !on_cursor {
                    continue;
                }
                let (raw_fg, bg) = raw_colors(c, x as u16, y);
                let mut fg = if min_contrast <= 1.0 {
                    raw_fg
                } else if last_pair.0 == raw_fg && last_pair.1 == bg {
                    last_pair.2
                } else {
                    let r = crate::canvas::readable(raw_fg, bg, min_contrast);
                    last_pair = (raw_fg, bg, r);
                    r
                };
                // A colour's text on its own colour: black or white.
                if let Some(Some(f)) = over_buf.get(x) {
                    fg = *f;
                }
                // A link's text, on its chip, brighter.
                if row_has_chips && link_sp.iter().chain(prompt_sp.iter().map(|(s, _)| s)).any(|s| s.y == y && (x as u16) >= s.x0 && (x as u16) <= s.x1) {
                    fg = mix(fg, on_dbg, 110);
                }
                // A hex's # drawn as its colour (Mixed): no glyph of its own.
                let hidden = hide_buf.get(x).copied().unwrap_or(false);
                if on_cursor {
                    canvas.fill(Rect { x: left, y: top, w: cw, h: ch }, cursor.color.unwrap_or(tfg));
                    fg = bg;
                    prev_right = prev_right.max(left + cw);
                }
                if has_glyph && !hidden {
                    let chr = c.ch;
                    // An emoji, or a symbol wider than a cell, has two
                    // cells unless the next has text in it (a space is
                    // none).
                    let narrow = cells.get(x + 1).is_some_and(|n| n.ch != '\0' && n.ch != ' ') || x + 1 == cells.len();
                    let vs = match c.vs {
                        vt::EMOJI => 8,
                        vt::TEXT => 16,
                        _ => 0,
                    };
                    let style = (c.flags & vt::BOLD != 0) as u8 | (((c.flags & vt::ITALIC != 0) as u8) << 1) | ((narrow as u8) << 2) | vs;
                    let lig_id = if any_lig { ligs_buf[x] } else { 0 };
                    let g = if lig_id != 0 { fonts.glyph_id(lig_id, style) } else { fonts.glyph(chr, style) };
                    let gx = left + g.left;
                    let fits_vert = g.top >= 0 && g.top + g.height as i32 <= ch;
                    let bg_clean = row_uniform_bg || (g.left >= 0 && g.left + g.width as i32 <= cw);
                    if row_solid_ok && !on_cursor && fits_vert && bg_clean && gx >= prev_right && g.color.is_none() {
                        canvas.glyph_solid(g, left, top, fg, bg, font_gen, clip);
                    } else {
                        canvas.glyph(g, left, top, fg, clip);
                    }
                    if g.width > 0 {
                        prev_right = prev_right.max(gx + g.width as i32);
                    }
                }
                if c.underline() {
                    canvas.fill(Rect { x: left, y: top + ch - (ch / 10).max(2), w: cw, h: (ch / 16).max(1) }, fg);
                    prev_right = prev_right.max(left + cw);
                }
                if c.flags & vt::STRIKE != 0 {
                    canvas.fill(Rect { x: left, y: top + ch / 2, w: cw, h: (ch / 16).max(1) }, fg);
                    prev_right = prev_right.max(left + cw);
                }
            }
            if let Some((cx, _)) = copy_cur.filter(|(_, cy)| *cy as i32 == y) {
                let left = content.x + cx as i32 * cw;
                canvas.fill(Rect { x: left, y: top, w: cw, h: 2 }, link_color);
                canvas.fill(Rect { x: left, y: top + ch - 2, w: cw, h: 2 }, link_color);
                canvas.fill(Rect { x: left, y: top, w: 2, h: ch }, link_color);
                canvas.fill(Rect { x: left + cw - 2, y: top, w: 2, h: ch }, link_color);
            }
            if cursor.visible && cursor.y as i32 == y && copy_cur.is_none() {
                let left = content.x + cursor.x as i32 * cw;
                let color = cursor.color.unwrap_or(tfg);
                let t = (cw / 8).max(1);
                if !focused || cursor.style == sys::GHOSTTY_CURSOR_STYLE_BLOCK_HOLLOW {
                    canvas.fill(Rect { x: left, y: top, w: cw, h: t }, color);
                    canvas.fill(Rect { x: left, y: top + ch - t, w: cw, h: t }, color);
                    canvas.fill(Rect { x: left, y: top, w: t, h: ch }, color);
                    canvas.fill(Rect { x: left + cw - t, y: top, w: t, h: ch }, color);
                } else if cursor.style == sys::GHOSTTY_CURSOR_STYLE_BAR {
                    canvas.fill(Rect { x: left, y: top, w: (cw / 6).max(2), h: ch }, color);
                } else if cursor.style == sys::GHOSTTY_CURSOR_STYLE_UNDERLINE {
                    canvas.fill(Rect { x: left, y: top + ch - (ch / 8).max(2), w: cw, h: (ch / 8).max(2) }, color);
                }
            }
            damage.push(line);
        };
        // A colour found wrapped over rows: drawn as the rows next to it were
        // last drawn, which may be older than this frame's.
        let mut wrapped = false;
        let prev_bar_too_big = prev_bar.and_then(|b| b.0).is_some_and(|sr| sr.h * 2 > view.h);
        let can_scroll = !prior_damage_overlaps
            && above == 0
            && content.x == view.x
            && content.y == view.y
            && placements.is_empty()
            && !p.has_images
            && hl_all.is_empty()
            && hl_pick.is_empty()
            && link_sp.is_empty()
            && prompt_sp.is_empty()
            && copy_cur.is_none()
            && !has_float_btn
            && !has_cmd_bars
            && !prev_bar_too_big
            && p.rows >= 4;
        let pane_rows = p.rows;
        let mut scrolled_gpu_only = false;
        p.term.rows_smart(full || !placements.is_empty(), can_scroll, dirty, &extra, &mut p.scroll_cache, &mut row, |ev, invalidated| match ev {
            vt::RowEvent::Scroll(delta) => {
                let scroll_h = (pane_rows as i32 * ch).min(rect.y + rect.h - content.y);
                let scroll_area = Rect { x: rect.x, y: content.y, w: rect.w, h: scroll_h };
                let dy_px = -(delta as i32) * ch;
                if gpu_only_scroll {
                    scrolled_gpu_only = true;
                } else {
                    canvas.scroll_rect(scroll_area, dy_px);
                }
                scroll_copies.push(crate::gpu::ScrollCopy { rect: scroll_area, dy: dy_px });
                // Keep cached row chars in lockstep with the shifted canvas rows.
                let d = delta.unsigned_abs();
                if d < lines.len() {
                    if delta > 0 {
                        lines.rotate_left(d);
                        let start = lines.len() - d;
                        for l in &mut lines[start..] {
                            l.clear();
                        }
                    } else {
                        lines.rotate_right(d);
                        for l in &mut lines[..d] {
                            l.clear();
                        }
                    }
                }
                // Repaint shifted old-cursor row so the previous cursor disappears cleanly.
                if let Some((_, old_cy)) = prev_cursor_was {
                    let new_cy = old_cy as isize - delta;
                    if new_cy >= 0 && new_cy < pane_rows as isize {
                        invalidated.push(new_cy as u16);
                    }
                }
                // Repaint any shifted rows that previously carried scrollbar thumb or ↓ button pixels.
                for ov in [prev_bar.and_then(|b| b.0), prev_bar.and_then(|b| b.1)].into_iter().flatten() {
                    for old_y in 0..pane_rows {
                        let old_top = content.y + old_y as i32 * ch;
                        if old_top < ov.y + ov.h && old_top + ch > ov.y {
                            let new_y = old_y as isize - delta;
                            if new_y >= 0 && new_y < pane_rows as isize {
                                invalidated.push(new_y as u16);
                            }
                        }
                    }
                }
                // Repaint any row that carried (or now carries) bottom rounded card corners.
                let corner_y = rect.y + rect.h - card_radius;
                for old_y in 0..pane_rows {
                    let old_top = content.y + old_y as i32 * ch;
                    if old_top + ch > corner_y {
                        let new_y = old_y as isize - delta;
                        if new_y >= 0 && new_y < pane_rows as isize {
                            invalidated.push(new_y as u16);
                        }
                        if delta < 0 {
                            // Bottom row now receives interior content and needs rounded corners repainted + uploaded.
                            invalidated.push(old_y);
                        }
                    }
                }
            }
            vt::RowEvent::Row { y, cells, wraps: (wraps, goes_on) } => {
                // With what was typed and not answered yet, as if it was.
                let with = guessed.as_ref().filter(|g| g.y == y).map(|g| g.cells(cells));
                let cells = with.as_deref().unwrap_or(cells);
                // The row's characters, one a column, for finding links in.
                if let Some(l) = lines.get_mut(y as usize) {
                    l.clear();
                    l.extend(cells.iter().take(cols_n).map(|c| if c.ch == '\0' { ' ' } else { c.ch }));
                }
                let rows_now: &Vec<Vec<char>> = lines;
                let cur_chars = rows_now.get(y as usize).map(|r| r.as_slice()).unwrap_or(&[]);
                // The rows it is one line with, as the terminal wrapped it.
                let prev = (goes_on && y > 0).then(|| rows_now.get(y as usize - 1)).flatten().map(|r| r.as_slice());
                let next = wraps.then(|| rows_now.get(y as usize + 1)).flatten().map(|r| r.as_slice());
                paint(canvas, content.y + y as i32 * ch, y as i32, cells, cur_chars, prev, next, &mut wrapped);
            }
        });
        if scrolled_gpu_only {
            p.canvas_stale = true;
        }
        // The pane taller than its terminal (another window's size): the
        // rows from over its top, from the scrollback, fill it above.
        if above == 0 {
            p.above.clear();
        }
        if above > 0 && (full || dirty != 0) {
            let (_, offset, _) = p.term.scrollbar();
            let mut hist = Vec::new();
            p.above.clear();
            for i in 0..above {
                let y = offset - (above - i) as u64;
                p.term.screen_row(y, p.cols, &mut hist);
                p.term.mark_selected(y, &mut hist);
                let chars: Vec<char> = hist.iter().map(|c| if c.ch == '\0' { ' ' } else { c.ch }).collect();
                paint(canvas, view.y + i * ch, i - above, &hist, &chars, None, None, &mut wrapped);
                p.above.push(chars);
            }
        }
        // A wrapped colour drawn in part of the rows: all of them again next
        // frame, each then knowing its neighbours as they are now (once: a
        // whole frame asks no more).
        if wrapped && !full {
            p.full = true;
            if let Some(w) = &self.window {
                w.request_redraw();
            }
        }
        // What of it is in view follows its last rows, as just drawn (only
        // when the pane is shorter than its terminal can `lines` change `place`).
        if (p.view.h / ch.max(1)).max(1) < p.rows as i32 && Self::place(p, &cursor, cw, ch).0 != content {
            p.full = true;
            if let Some(w) = &self.window {
                w.request_redraw();
            }
        }
        // Pictures, over the text, each scaled into the cells it covers.
        for pl in &placements {
            let key = (id, pl.image);
            let stale = self.pictures.get(&key).is_none_or(|(g, _)| *g != pl.generation);
            if stale {
                if let Some(pic) = p.term.picture(pl.image) {
                    self.pictures.insert(key, (pl.generation, std::rc::Rc::new(pic)));
                }
            }
            let Some((_, pic)) = self.pictures.get(&key).cloned() else { continue };
            let dest = Rect { x: content.x + pl.col * cw + pl.offset.0 as i32, y: content.y + pl.row * ch + pl.offset.1 as i32, w: pl.size.0 as i32, h: pl.size.1 as i32 };
            let src = if pl.source.2 == 0 { (0, 0, pic.width, pic.height) } else { pl.source };
            self.canvas.picture(&pic.pixels, pic.width, src, dest, view);
            self.damage.push(dest);
        }
        // The caption: the name given to its terminal, if one was, over the
        // title its program sets; alone, its clock having moved on.
        if full || caption_due {
            self.draw_caption_of(id, n, focused, !full);
        }
        if full {
            self.draw_qbar(id);
            self.draw_handle(id);
            self.draw_bar(id);
            self.draw_job_thread(id);
        }
        self.draw_blocks(id);
        // Files still coming to it, their paths as ghost chips (ghost.rs).
        self.draw_ghosts(id);
        self.draw_float(id);
        // Its scrollbar, over all of it.
        self.draw_scroll_bar(id);
    }

    /// The caption along the top of a pane, as Chrome draws its tabs: the
    /// focused pane's a lighter surface, a touch of the accent in it, the
    /// others a quiet step off the pane. In it, the number and title; then
    /// the pane's tags, each a dot and a word; then restart (while a
    /// command runs), minimize and focus.
    #[allow(clippy::too_many_arguments)]
    /// Pane `id`'s header drawn, as it is now; `damage`: drawn alone (its
    /// clock, once a second), the strip said changed, not the pane.
    fn draw_caption_of(&mut self, id: PaneId, n: usize, focused: bool, damage: bool) {
        if !self.config.captions || self.phone.is_some() {
            return;
        }
        let Some(p) = self.panes.get(&id) else { return };
        let (rect, activity, caption) = (p.rect, p.activity, p.caption.clone());
        let (k, sid) = crate::mux::split_id(id);
        let caption = self.given_name(k, sid).unwrap_or(caption);
        let into = self.typed_into(id);
        self.draw_caption(id, rect, n, &caption, focused, activity, into);
        if damage {
            self.damage.push(Rect { x: rect.x, y: rect.y, w: rect.w, h: self.caption_h() });
        }
    }

    fn draw_caption(&mut self, id: PaneId, rect: Rect, n: usize, caption: &str, focused: bool, activity: bool, into: Option<bool>) {
        let h = self.caption_h();
        let bar = Rect { x: rect.x, y: rect.y, w: rect.w, h };
        let t = self.cur_theme;
        let (white, black) = (0xFFFFFF, 0x000000);
        let (bg, fg, dim, num) = match (focused, t.dark) {
            // The pane you are in: a neutral step lighter, never tinted; the
            // others a breath off the terminal, as the cards' heads.
            (true, true) => (mix(t.bg, white, 14), 0xF2F2F3, 0xA9ABB2, 0xA9ABB2),
            (true, false) => (mix(t.bg, black, 8), 0x17181B, 0x5C5F66, 0x5C5F66),
            (false, true) => (mix(t.bg, white, 6), if activity { ACTIVITY } else { 0xA9ABB2 }, 0x6E7077, 0x6E7077),
            (false, false) => (mix(t.bg, black, 4), if activity { ACTIVITY } else { 0x5C5F66 }, 0x8A8D94, 0x8A8D94),
        };
        let lift = if t.dark { white } else { black };
        self.canvas.fill(bar, bg);
        let ty = bar.y + (h - self.fonts.ui.height) / 2;
        let pad = self.px(10.0);
        let b = h - self.px(6.0);
        let icon = self.px(16.0);
        self.multi_tags.retain(|(_, p, _)| *p != id);
        // The buttons, from the right: focus, minimize, restart.
        let mut right = bar.x + bar.w - self.px(4.0);
        let roams = self.roam_holds(id);
        let zoomed = self.tree_of(id).is_some_and(|w| w.zoom.is_some());
        let in_layout = n > 0 && self.tree_of(id).is_some();
        // On the pane you are in only, from the right: close, this pane
        // alone, split down, split right (P5a's cards). Restart and
        // minimize are in its menu.
        let mut buttons_buf = [(watch::Tag::Close, '\0'); 3];
        let mut buttons_len = 0usize;
        // From the right (PC11, G1): close, ⋮ (the pane's menu), one split (the longer way; rested on,
        // the rest: splitpop.rs). Tools has no button (Ctrl Shift I, Ctrl F,
        // the pane's menu). A narrow pane shows its × alone until the pointer
        // is on its header; a pane with this one alone shows the way back in
        // the split's place.
        if in_layout && focused {
            buttons_buf[0] = (watch::Tag::Close, crate::canvas::icons::CLOSE);
            buttons_buf[1] = (watch::Tag::PaneCog, crate::canvas::icons::MORE);
            buttons_len = 2;
            let narrow = bar.w < self.px(500.0) && !bar.contains(self.pointer.0, self.pointer.1);
            if !narrow {
                buttons_buf[2] = if zoomed {
                    (watch::Tag::Focus, crate::canvas::icons::UNFOCUS)
                } else {
                    (watch::Tag::Split, '\0')
                };
                buttons_len = 3;
            }
        }
        for &(kind, glyph) in &buttons_buf[..buttons_len] {
            let r = Rect { x: right - b, y: bar.y + (h - b) / 2, w: b, h: b };
            let lit = self.multi_lit == Some((id, kind));
            if lit {
                self.canvas.round_fill(r, self.px(5.0), lift, 24);
            }
            let ink = if lit { fg } else { dim };
            match kind {
                // The one split button, the way it would split (Solar's
                // columns-2 and rows-2).
                watch::Tag::Split => {
                    let glyph = if self.split_way(id) == Dir::Across { crate::canvas::icons::SPLIT_RIGHT } else { crate::canvas::icons::SPLIT_DOWN };
                    self.canvas.icon_in(glyph, r, icon, ink);
                }
                _ => self.canvas.icon_in(glyph, r, icon, ink),
            }
            self.multi_tags.push((r, id, kind));
            right = r.x - self.px(2.0);
        }
        // The pane's tags: scroll mode, typing into several, its watchers,
        // each a colored dot and a word; a click stops or toggles it.
        let copying = self.copy_mode.as_ref().is_some_and(|c| self.panes.get(&c.pane).is_some_and(|p| p.rect == rect));
        let (tee, filter) = self.panes.get(&id).map_or((None, None), |p| (p.tee.as_ref().map(|t| format!("{} ({})", t.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), t.lines)), p.filter.as_ref().map(|f| (f.text.clone(), f.armed))));
        let mut tags: Vec<(Option<watch::Tag>, String, u32)> = Vec::new();
        // Shown for a look (draft.rs): a click keeps it.
        if self.is_peek(id) && self.ws().root.contains(id) {
            tags.push((Some(watch::Tag::Keep), "keep".into(), 0x8B8D98));
        }
        // Its own text size, a step or more off the window's (textsize.rs).
        if let Some(s) = self.pane_step_label(id) {
            tags.push((Some(watch::Tag::TextSize), s, 0x8B8D98));
        }
        if copying {
            tags.push((None, "scroll".into(), 0xFFC53D));
        }
        if let Some(included) = into {
            tags.push((Some(watch::Tag::Multi), if included { "multi" } else { "skipped" }.into(), if included { 0xE5484D } else { 0x6F6F6F }));
        }
        if let Some(name) = tee {
            tags.push((Some(watch::Tag::Tee), format!("tee {name}"), 0x12A594));
        }
        // (While a command runs, its bell in the chip says it.)
        if self.panes.get(&id).is_some_and(|p| p.shell.notify && (p.shell.at_prompt || p.shell.running.is_none())) {
            tags.push((Some(watch::Tag::Notify), "notify".into(), 0xFFC53D));
        }
        if let Some((text, armed)) = filter {
            tags.push((Some(watch::Tag::Filter), if armed { format!("next: {text}") } else { format!("filter {text}") }, 0x8E4EC6));
        }
        right -= self.px(4.0);
        let small = self.fonts.small.height;
        let dot = self.px(6.0);
        for (kind, label, color) in tags.into_iter().rev() {
            let lit = kind.is_some_and(|k| self.multi_lit == Some((id, k)));
            // A tee has a stop button after its word.
            let stop = if kind == Some(watch::Tag::Tee) { b } else { 0 };
            let gap = self.px(6.0);
            let w = (gap + dot + gap + self.fonts.small.width(&label) + gap + stop).min(bar.w / 3);
            let r = Rect { x: right - w, y: bar.y + (h - b) / 2, w, h: b };
            if lit {
                self.canvas.round_fill(Rect { w: r.w - stop, ..r }, self.px(5.0), lift, 24);
            }
            self.canvas.round_fill(Rect { x: r.x + gap, y: bar.y + (h - dot) / 2, w: dot, h: dot }, self.px(2.0), color, 255);
            self.canvas.text_fit(&mut self.fonts.small, &label, r.x + gap + dot + gap, bar.y + (h - small) / 2, r.w - dot - gap * 3 - stop, if lit { fg } else { dim }, r);
            if stop > 0 {
                let x = Rect { x: r.x + r.w - stop, ..Rect { w: stop, ..r } };
                let x_lit = self.multi_lit == Some((id, watch::Tag::TeeStop));
                if x_lit {
                    self.canvas.round_fill(x, self.px(5.0), lift, 24);
                }
                self.canvas.icon_in(crate::canvas::icons::CLOSE, x, icon, if x_lit { fg } else { dim });
                self.multi_tags.push((x, id, watch::Tag::TeeStop));
            }
            if let Some(k) = kind {
                self.multi_tags.push((Rect { w: r.w - stop, ..r }, id, k));
            }
            right = r.x - self.px(2.0);
        }
        // A file on its way to it, its path to be pasted here when all of it
        // is (transfers.rs): "↓ name · 43%", and a thin bar along the foot.
        let coming = self.transfers.list.lock().ok().and_then(|l| l.iter().rev().find(|t| t.paste == Some(id) && t.state == transfers::XState::Going).map(|t| (t.name.clone(), t.pct.unwrap_or(0))));
        if let Some((name, pct)) = &coming {
            let label = if self.enter_waits(id) { format!("↓ {name} · {pct}% · Enter waits") } else { format!("↓ {name} · {pct}%") };
            let w = (self.px(14.0) + self.fonts.ui.width(&label)).min(bar.w / 2);
            let r = Rect { x: right - w, y: bar.y + (h - b) / 2, w, h: b };
            self.canvas.round_fill(r, self.px(5.0), lift, 18);
            let (lx, room) = (r.x + self.px(7.0), w - self.px(14.0));
            self.canvas.text_fit(&mut self.fonts.ui, &label, lx, ty, room, mix(dim, fg, 140), r);
            right = r.x - self.px(4.0);
        }
        // The ports its programs listen on, two at most: a quiet chip each,
        // ":5173" and the open mark, a click opening it (ports.rs).
        let ports: Vec<u16> = self.panes.get(&id).map(|p| p.ports.iter().take(2).copied().collect()).unwrap_or_default();
        for port in ports.into_iter().rev() {
            let label = format!(":{port}");
            let (gap, iw) = (self.px(5.0), self.px(10.0));
            let w = self.px(7.0) + self.fonts.ui.width(&label) + gap + iw + self.px(6.0);
            let r = Rect { x: right - w, y: bar.y + (h - b) / 2, w, h: b };
            if r.x < bar.x + bar.w / 2 {
                break;
            }
            let lit = self.multi_lit == Some((id, watch::Tag::Port(port)));
            self.canvas.round_fill(r, self.px(5.0), lift, if lit { 36 } else { 18 });
            let tx = (r.x + self.px(7.0)) as f32;
            let end = self.canvas.text(&mut self.fonts.ui, &label, tx, ty, if lit { fg } else { mix(dim, fg, 120) }, bar);
            self.canvas.icon_in(crate::canvas::icons::OPEN, Rect { x: end + gap, y: bar.y + (h - iw) / 2, w: iw, h: iw }, iw, dim);
            self.multi_tags.push((r, id, watch::Tag::Port(port)));
            right = r.x - self.px(4.0);
        }
        // What it is doing, before the buttons: the program running and for
        // how long, or, back at the prompt, the last command, ✓ or ✗, and
        // the time it took (the T6 header on the "jot: quake bar" canvas).
        // A program running has its mark before the name, at the left (P5a's
        // cards), and its name there too when the title says nothing more
        // than the project; at the right, its time, and its name only when
        // the title is something else.
        let project = self.badge_of(id);
        let title_rest = match &project {
            Some((pr, _)) => projects::without_project(caption, &pr.name).to_string(),
            None => caption.to_string(),
        };
        let bare_title = title_rest.is_empty() || project.as_ref().is_some_and(|(pr, _)| title_rest == pr.name);
        let mut lead: (Option<char>, Option<String>) = (None, None);
        let doing = self.pane_doing(id).map(|mut d| {
            if d.ok.is_none() && d.program {
                lead.0 = d.mark.take();
                if bare_title {
                    lead.1 = Some(std::mem::take(&mut d.words));
                } else if caption.split_whitespace().any(|w| w == d.words) {
                    d.words.clear();
                }
            }
            d
        });
        // A shell at its prompt, or running a command (a script, echo): a
        // terminal's mark where a program's goes, the command at the right;
        // a title that is only that command (the shell puts it there) not
        // said again at the left.
        let mut title_is_command = false;
        if let Some(d) = doing.as_ref().filter(|d| !d.program) {
            lead.0 = Some(crate::canvas::icons::TERMINAL);
            let first = d.words.split_whitespace().next().unwrap_or_default();
            fn base(w: &str) -> &str {
                w.rsplit('/').next().unwrap_or(w)
            }
            title_is_command = !first.is_empty() && title_rest.split_whitespace().next().map(base) == Some(base(first));
        } else if doing.is_none() && self.at_shell(id) {
            lead.0 = Some(crate::canvas::icons::TERMINAL);
        }
        // Hoist `panes_area`, `host`, and badge text widths once instead of repeating below.
        let panes_area = self.panes_area();
        let m = crate::mux::split_id(id).0;
        let host = match self.login_badge(id) {
            Some((name, key)) => Some((name.clone(), name, true, (self.host_color(&key), self.host_mark(&key)))),
            None => self.machines.get(m).filter(|_| m > 0).map(|mach| {
                let host = mach.host.clone().unwrap_or_default();
                let look = (self.host_color(&host), self.host_mark(&host));
                let shown = self.config.machine.iter().find(|s| s.host == host).map(|s| s.shown().to_string()).unwrap_or_else(|| host.clone());
                if mach.client.connected() {
                    (shown.clone(), shown, true, look)
                } else {
                    (shown.clone(), format!("{shown} · reconnecting"), false, look)
                }
            }),
        };
        let host_badge_w = host.as_ref().map_or(0, |(_, label, _, _)| self.fonts.ui.width(label));
        let host_need_w = host.as_ref().map_or(0, |(shown, label, _, _)| {
            if shown == label { host_badge_w } else { self.fonts.ui.width(shown) }
        });
        let proj_badge_w = project.as_ref().map_or(0, |(pr, _)| self.fonts.ui.width(&pr.name));
        let folder = self.panes.get(&id).and_then(|p| p.pty.cwd()).map(|c| persist::shorten(&c));
        let left_need = {
            let (blk, p6, p7) = (self.px(18.0), self.px(6.0), self.px(7.0));
            let mut w = pad;
            if !crate::quake_mode() && self.phone.is_none() && !self.sidebar_open && self.title_h() == 0 && bar.x == panes_area.x && bar.y == panes_area.y && n > 0 {
                w += b + self.px(8.0);
            }
            if roams {
                w += b - self.px(2.0);
            }
            let mut parts = 0;
            if host.is_some() {
                parts += blk + p6 + host_need_w + p7;
            }
            if project.is_some() {
                parts += blk + p6 + proj_badge_w + p7;
            }
            if parts > 0 {
                w += parts + self.px(8.0);
            }
            if lead.0.is_some() {
                w += self.px(16.0) + self.px(7.0);
            }
            // (A long name or folder is cut, not waited for: each counts
            // for a fifth of the header at most.)
            let cap = bar.w / 5;
            let name = lead.1.as_deref().filter(|_| title_rest.is_empty() || bare_title).unwrap_or(&title_rest);
            if !name.is_empty() && !title_is_command {
                w += self.fonts.ui.width(name).min(cap) + self.px(10.0);
            }
            if let Some(dir) = &folder {
                w += self.fonts.ui.width(dir).min(cap);
            }
            bar.x + w
        };
        let listed = self.has_history(id) || self.running_job(id).is_some();
        let chip_end = (listed || doing.is_some()).then(|| {
            let cv = self.px(12.0);
            // ⌄ a button of its own, apart from the command's group: the
            // pane's commands (the group's own popover is its card).
            if listed {
                let r = Rect { x: right - b, y: bar.y + (h - b) / 2, w: b, h: b };
                let on = self.multi_lit == Some((id, watch::Tag::History));
                if on {
                    self.canvas.round_fill(r, self.px(5.0), lift, 24);
                }
                self.canvas.icon_in(crate::canvas::icons::CHEVRON_DOWN, r, cv, if on { fg } else { dim });
                self.multi_tags.push((r, id, watch::Tag::History));
                right = r.x - self.px(8.0);
            }
            let end = right;
            right -= self.px(4.0);
            if doing.is_none() && self.last_failed(id) {
                let iw = self.px(12.0);
                self.canvas.icon_in(crate::canvas::icons::CLOSE, Rect { x: right - iw, y: bar.y + (h - iw) / 2, w: iw, h: iw }, iw, mix(dim, fg, 140));
                right -= iw + self.px(4.0);
            }
            // A command running, told of when it ends: the bell, once Notify is on
            // (the chip's ⌄ menu); never on hover alone, so the chip keeps its
            // width (HD2, N3). A click turns it off.
            let running = doing.as_ref().is_some_and(|d| d.ok.is_none());
            let armed = self.panes.get(&id).is_some_and(|p| p.shell.notify);
            if running && armed {
                let bb = b - self.px(4.0);
                let r = Rect { x: right - bb, y: bar.y + (h - bb) / 2, w: bb, h: bb };
                let on = self.multi_lit == Some((id, watch::Tag::Bell));
                if on || armed {
                    self.canvas.round_fill(r, self.px(5.0), lift, if on { 36 } else { 22 });
                }
                let iw = self.px(14.0);
                self.canvas.icon_in(crate::canvas::icons::BELL, r, iw, if armed || on { fg } else { dim });
                self.multi_tags.push((r, id, watch::Tag::Bell));
                right = r.x - self.px(4.0);
            }
            // Running: Stop beside its clock (the job row's, now here: the
            // foot is the line to type the next one).
            if running {
                let bb = b - self.px(4.0);
                let r = Rect { x: right - bb, y: bar.y + (h - bb) / 2, w: bb, h: bb };
                // Solar's stop-circle, as the header's other buttons: no
                // ground until the pointer is on it.
                let on = self.multi_lit == Some((id, watch::Tag::Stop));
                if on {
                    self.canvas.round_fill(r, self.px(5.0), lift, 36);
                }
                self.canvas.icon_in(crate::canvas::icons::STOP, r, self.px(14.0), if on { fg } else { dim });
                self.multi_tags.push((r, id, watch::Tag::Stop));
                right = r.x - self.px(4.0);
            }
            end
        });
        if let Some(doing) = doing.filter(|d| !d.words.is_empty() || d.mark.is_some() || !d.took.is_empty() || d.ok.is_some()) {
            let (gap, iw) = (self.px(6.0), self.px(12.0));
            let took_w = if doing.took.is_empty() { 0 } else { gap + self.fonts.ui.width(&doing.took) };
            // Heavy (its memory, or its CPU kept up): said before the clock,
            // in amber; nothing while it is not (jobrow.rs heavy).
            let heavy = if doing.ok.is_none() { self.heavy(id) } else { None };
            let heavy_w = heavy.as_ref().map_or(0, |s| gap + self.fonts.ui.width(s));
            let worded = !doing.words.is_empty();
            let fixed = doing.mark.map_or(0, |_| iw + if worded { gap } else { 0 }) + doing.ok.map_or(0, |_| gap + iw) + took_w + heavy_w;
            let full_w = self.fonts.ui.width(&doing.words);
            let words_w = full_w.min((bar.w / 3 - fixed).max(0));
            let start = right - self.px(8.0) - fixed - words_w;
            // Words cut to under 24 px say nothing; a short word (vim) whole
            // is fine.
            if (!worded || words_w >= full_w.min(self.px(24.0))) && start > (bar.x + bar.w / 3).max(left_need) {
                let mut cx = start;
                if let Some(m) = doing.mark {
                    self.canvas.icon_in(m, Rect { x: cx, y: bar.y + (h - iw) / 2, w: iw, h: iw }, iw, dim);
                    cx += iw + if worded { gap } else { 0 };
                }
                let ink = mix(dim, fg, 110);
                self.canvas.text_fit(&mut self.fonts.ui, &doing.words, cx, ty, words_w, ink, bar);
                cx += words_w;
                if let Some(ok) = doing.ok {
                    // A glyph, gray: no status colors (DESIGN.md).
                    let glyph = if ok { crate::canvas::icons::CHECK } else { crate::canvas::icons::CLOSE };
                    self.canvas.icon_in(glyph, Rect { x: cx + gap, y: bar.y + (h - iw) / 2, w: iw, h: iw }, iw, if ok { dim } else { mix(dim, fg, 140) });
                    cx += gap + iw;
                }
                if let Some(s) = &heavy {
                    cx = self.canvas.text(&mut self.fonts.ui, s, (cx + gap) as f32, ty, mix(dim, 0xFFB37A, 200), bar);
                }
                if !doing.took.is_empty() {
                    self.canvas.text(&mut self.fonts.ui, &doing.took, (cx + gap) as f32, ty, dim, bar);
                }
                right = start - self.px(4.0);
            }
        }
        // The command's group (command, clock, Stop): its card on the
        // pointer, or a click; a right click what can be done to it. Lit
        // while the pointer is anywhere on it, Stop and the bell included,
        // so it does not blink going across them.
        if let Some(end) = chip_end.filter(|e| *e > right) {
            let r = Rect { x: right, y: bar.y + (h - b) / 2, w: end - right, h: b };
            if matches!(self.multi_lit, Some((p, watch::Tag::Job | watch::Tag::Stop | watch::Tag::Bell)) if p == id) {
                self.canvas.round_fill(r, self.px(5.0), lift, 24);
            }
            self.multi_tags.push((Rect { y: bar.y, h, ..r }, id, watch::Tag::Job));
            right -= self.px(2.0);
        }
        // The project and the title, in what room is left (no number: P5a's
        // cards); the sidebar's button first, tucked away, in the pane at
        // the top left (not in the quake window: its header is the
        // standalone one, as it is).
        let _ = num;
        let mut x = bar.x + pad;
        if !crate::quake_mode() && self.phone.is_none() && !self.sidebar_open && self.title_h() == 0 && bar.x == panes_area.x && bar.y == panes_area.y && n > 0 {
            x = self.draw_side_button(bar);
        }
        // Each of the roamer's panes starts with a pin, before its machine's
        // badge, its headers a step lighter: never taken for one of the
        // workspace's own (the user, 2026-12-16: an ssh pane second in it
        // showed skyfall's badge and no pin). The pin is where it is
        // docked, floated or put away from.
        if roams {
            let r = Rect { x: x - self.px(6.0), y: bar.y + (h - b) / 2, w: b, h: b };
            let on = self.multi_lit == Some((id, watch::Tag::Pin));
            if on {
                self.canvas.round_fill(r, self.px(5.0), lift, 24);
            }
            self.canvas.icon_in(crate::canvas::icons::PIN, r, self.px(14.0), if on { fg } else { dim });
            self.multi_tags.push((r, id, watch::Tag::Pin));
            x = r.x + b + self.px(4.0);
        }
        // Its machine, when another, and its project: one badge (L1 on the
        // "jot: pane header badge" canvas). Slim: 10px short of the
        // caption, 5px of air above and below; the outer corners alone
        // rounded, the parts butted. Each a mark on a deep shade and a name,
        // dark, on the color itself: the machine in amber, Solar's server
        // its mark, faded while it is being reached again, said; then the
        // project in its color, a little lighter under the pointer, where a
        // click opens the projects. A pane here has the project alone.
        let mut caption = if title_is_command { String::new() } else { caption.to_string() };
        if host.is_some() || project.is_some() {
            enum Part {
                Mark(char),
                Name(String),
            }
            // As tall as it was in the 26 px caption, whatever the caption's.
            let (bh, r, ih, blk) = (self.fonts.ui.height - self.px(1.0), self.px(4.0), self.px(12.0), self.px(18.0));
            let (p6, p7) = (self.px(6.0), self.px(7.0));
            // Each part: its width, fill, mark or name, ink; and whether it is
            // the project's.
            let mut parts: Vec<(i32, u32, Part, u32, bool)> = Vec::with_capacity(4);
            if let Some((_, name, connected, (tint, mark))) = &host {
                let tint = *tint;
                parts.push((blk, mix(tint, black, 97), Part::Mark(*mark), mix(tint, white, 140), false));
                let fill = if *connected { tint } else { mix(tint, bg, 110) };
                // Dark words on a light color, light on a dark one.
                let ink = if crate::theme::luma(tint) > 0.45 { mix(tint, black, 215) } else { mix(tint, white, 230) };
                parts.push((p6 + host_badge_w + p7, fill, Part::Name(name.clone()), ink, false));
            }
            let lit = self.multi_lit == Some((id, watch::Tag::Project));
            if let Some((pr, _)) = &project {
                if pr.colored {
                    parts.push((blk, mix(pr.color, black, 97), Part::Mark(pr.icon), mix(pr.color, white, 140), true));
                    let solid = if lit { mix(pr.color, white, 36) } else { pr.color };
                    parts.push((p6 + proj_badge_w + p7, solid, Part::Name(pr.name.clone()), mix(pr.color, black, 215), true));
                } else {
                    // No color of its own (the workspace has the color): the
                    // same two steps in gray, off the caption.
                    let name_fill = mix(bg, lift, if lit { 52 } else { 34 });
                    parts.push((blk, mix(bg, lift, 18), Part::Mark(pr.icon), dim, true));
                    parts.push((p6 + proj_badge_w + p7, name_fill, Part::Name(pr.name.clone()), fg, true));
                }
            }
            let total: i32 = parts.iter().map(|p| p.0).sum();
            // Whole while it fits, the name and folder giving way first;
            // narrower, cut from its end (the project's half before the
            // machine's).
            let badge = Rect { x, y: bar.y + (h - bh) / 2, w: total.min(right - self.px(8.0) - x).max(0), h: bh };
            let end = badge.x + badge.w;
            // The last part's fill under it all, rounded; the others over it,
            // the first rounded at its left only.
            if let Some(last) = parts.last() {
                self.canvas.round_fill(badge, r, last.1, 255);
            }
            let (count, mut px_, mut theirs) = (parts.len(), badge.x, None::<i32>);
            for (i, (w, fill, part, ink, its)) in parts.into_iter().enumerate() {
                let seg = Rect { x: px_, y: badge.y, w: w.min(end - px_).max(0), h: bh };
                if seg.w == 0 {
                    break;
                }
                if i + 1 < count {
                    if i == 0 && seg.w > r {
                        self.canvas.round_fill(seg, r, fill, 255);
                        self.canvas.fill(Rect { x: seg.x + seg.w - r, w: r, ..seg }, fill);
                    } else {
                        self.canvas.fill(seg, fill);
                    }
                }
                match part {
                    Part::Mark(glyph) => self.canvas.icon_in(glyph, Rect { x: seg.x + (blk - ih) / 2, y: badge.y + (bh - ih) / 2, w: ih, h: ih }, ih, ink),
                    Part::Name(name) => {
                        self.canvas.text_fit(&mut self.fonts.ui, &name, seg.x + p6, ty, (seg.w - p6 - p7).max(0), ink, seg);
                    }
                }
                if its && theirs.is_none() {
                    theirs = Some(seg.x);
                }
                px_ += seg.w;
            }
            if let Some(from) = theirs {
                self.multi_tags.push((Rect { x: from, w: end - from, ..badge }, id, watch::Tag::Project));
            }
            x = end + self.px(6.0);
        }
        if let Some((pr, differs)) = project {
            // A pane with a look of its own (not its project's): a dot of
            // its color at the badge's end, as Settings › Workspaces says.
            if differs {
                let (d, end) = (self.px(5.0), x - self.px(6.0));
                let bh = self.fonts.ui.height - self.px(1.0);
                let top = bar.y + (h - bh) / 2;
                self.canvas.disc((end + self.px(1.0)) as f32 - d as f32 / 2.0, (top + self.px(1.0)) as f32, d as f32 / 2.0 + 0.5, if pr.colored { mix(pr.color, white, 150) } else { fg });
            }
            // A name that is only the project's says nothing more.
            let rest = projects::without_project(&caption, &pr.name).to_string();
            caption = if rest == pr.name { String::new() } else { rest };
            x += self.px(2.0);
        }
        // The program running: its mark, and its name when the title said
        // nothing more (worked out with what it is doing, above).
        if let Some(name) = lead.1.take().filter(|n| !n.is_empty()) {
            if caption.is_empty() {
                caption = name;
            }
        }
        if let Some(m) = lead.0 {
            let iw = self.px(16.0);
            self.canvas.icon_in(m, Rect { x, y: bar.y + (h - iw) / 2, w: iw, h: iw }, iw, if focused { mix(dim, fg, 140) } else { dim });
            x += iw + self.px(7.0);
        }
        // Under the pointer: a pencil to rename the pane and a cog for its
        // own settings after its name, room kept for them.
        // Being renamed: the field where the name goes (inline.rs), typed
        // into in place; no pencil meanwhile.
        let (tk, tsid) = crate::mux::split_id(id);
        let renaming = self.inline.as_ref().is_some_and(|i| i.target == inline::Target::Pane(tk, tsid));
        let hovered = self.caption_hover == Some(id) && n > 0 && !renaming;
        let tools = if hovered { 2 * b + self.px(6.0) } else { 0 };
        let room = right - self.px(8.0) - x - tools;
        if renaming {
            let w = (room.max(0)).min(self.px(260.0));
            let _ = self.draw_inline(inline::Target::Pane(tk, tsid), x, ty, w, false, bar);
            x += w + self.px(10.0);
            caption = String::new();
        }
        let end = self.canvas.text_fit(&mut self.fonts.ui, &caption, x, ty, room.max(0), fg, bar);
        let after = if caption.is_empty() { x } else { end + self.px(10.0) };
        // (No pencil or cog under the pointer, G1: Rename and the rest are
        // the ⋮ menu by its ×; a double click on the header renames it.)
        // Its folder, dim, after its name: unless the name says it already.
        if let Some(dir) = folder {
            let room = right - self.px(8.0) - after;
            if !caption.contains(&dir) && room > self.px(40.0) {
                self.canvas.text_fit(&mut self.fonts.ui, &dir, after, ty, room, dim, bar);
            }
        }
        // How far along its program says it is (OSC 7501): a thin bar along
        // the header's foot, gray, as far across as it is done.
        if let Some(pct) = coming.as_ref().map(|c| c.1).or_else(|| self.panes.get(&id).and_then(|p| p.shell.progress)) {
            let t = self.px(2.0).max(2);
            let track = Rect { x: bar.x, y: bar.y + h - t, w: bar.w, h: t };
            self.canvas.fill(track, mix(bg, lift, 14));
            self.canvas.fill(Rect { w: bar.w * pct as i32 / 100, ..track }, mix(dim, fg, 100));
        }
        self.damage.push(bar);
    }

    /// A pane drawn: its card's rounded corners on the ground and its edge,
    /// a step lighter round the one you are in.
    fn card_edge(&mut self, id: PaneId, focused: bool) {
        let Some(r) = self.panes.get(&id).map(|p| p.rect) else { return };
        let t = self.cur_theme;
        let lift = if t.dark { 0xFFFFFF } else { 0x000000 };
        let edge = mix(t.bg, lift, if focused { 36 } else { 16 });
        let (radius, ground) = (self.card_radius(), self.card_ground());
        // With its Tools: one card round both, a line where they meet.
        match self.tools_card(id) {
            Some((card, seam)) => {
                self.canvas.card(card, radius, ground, edge);
                self.canvas.fill(seam, mix(t.bg, lift, 16));
                self.damage.push(card);
            }
            None => self.canvas.card(r, radius, ground, edge),
        }
    }

    /// What a pane is doing, for its header: the program running, its mark,
    /// its name and how long, to the second, whatever its row does (a
    /// click opening the row no longer took the clock away); at the
    /// prompt, nothing.
    fn pane_doing(&self, id: PaneId) -> Option<Doing> {
        let p = self.panes.get(&id)?;
        let s = &p.shell;
        // A program the pane is takes the keyboard (vim, claude, a REPL);
        // one that only prints is run by the terminal (as the job row has
        // them, jobrow.rs).
        let program = p.term.alt_screen() || p.pty.raw;
        if !s.at_prompt {
            if let Some((since, _, cmd)) = s.running.as_ref().filter(|_| s.marked) {
                // "cd ~ && python3": the program is python3.
                let cmd = commands::without_cd(cmd).trim();
                let word = commands::program_word(cmd)?;
                let mut took = jobrow::clock(since.elapsed());
                // What waits behind it, said here when its row is not
                // (a program that takes the keyboard, or the row hidden).
                let waiting = s.queue.len() + s.after.len();
                if waiting > 0 && !self.job_row_shown(id) {
                    took = format!("{took} · {waiting} next");
                }
                let words = if program { word } else { cmd.to_string() };
                return Some(Doing { mark: crate::canvas::icons::program_mark(cmd), words, ok: None, took, program });
            }
            let fg = p.pty.foreground().filter(|_| p.pty.busy())?;
            let took = jobrow::clock(p.fg_since.1.elapsed());
            return Some(Doing { mark: crate::canvas::icons::program_mark(&fg), words: fg, ok: None, took, program });
        }
        // Back at the prompt: for a moment (DONE_FOR), ✓ or ✗ and how long
        // it took; then nothing, the ⌄ alone (the last command named for
        // good read as if it still ran).
        let last = s.blocks.last().filter(|b| b.at.elapsed() < DONE_FOR)?;
        let took = if last.took.as_secs() == 0 { String::new() } else { jobrow::clock(last.took) };
        Some(Doing { mark: None, words: String::new(), ok: Some(last.exit.unwrap_or(0) == 0), took, program: false })
    }

    /// Whether the pane has commands to list under its header's ⌄.
    pub(super) fn has_history(&self, id: PaneId) -> bool {
        self.panes.get(&id).is_some_and(|p| !p.shell.blocks.is_empty() || !p.shell.history.is_empty())
    }

    /// Whether the pane's last command failed, for the ✗ by its ⌄.
    fn last_failed(&self, id: PaneId) -> bool {
        self.panes.get(&id).and_then(|p| p.shell.blocks.last()).is_some_and(|b| b.exit.is_some_and(|e| e != 0))
    }

    /// Whether the pane is a shell with nothing of its own running: at its
    /// prompt, or no prompt marks and nothing in front of the shell.
    fn at_shell(&self, id: PaneId) -> bool {
        self.panes.get(&id).is_some_and(|p| if p.shell.marked { p.shell.at_prompt } else { !p.pty.busy() })
    }

    fn draw_status(&mut self) {
        let h = self.status_h();
        let bar = Rect { x: 0, y: self.canvas.height - h, w: self.canvas.width, h };
        self.canvas.fill(bar, STATUS_BG);
        let ty = bar.y + (h - self.fonts.ui.height) / 2;
        let pad = self.px(8.0);
        let mut x = 0;
        let badge = |canvas: &mut Canvas, fonts: &mut Fonts, x: i32, text: &str, bg: u32, fg: u32| -> i32 {
            let w = fonts.ui.width(text) + 2 * pad;
            let r = Rect { x, y: bar.y, w, h };
            canvas.fill(r, bg);
            canvas.text(&mut fonts.ui, text, (x + pad) as f32, ty, fg, r);
            x + w
        };
        x = badge(&mut self.canvas, &mut self.fonts, x, &hostname(), BADGE_BG, BADGE_FG);
        self.tabs.clear();
        for i in 0..self.workspaces.len() {
            let mut ids = Vec::new();
            self.workspaces[i].root.panes(&mut ids);
            let busy = i != self.current && ids.iter().any(|id| self.panes.get(id).is_some_and(|p| p.activity));
            let label = format!("{} {}{}", i + 1, self.workspaces[i].name, if busy { "@" } else { "" });
            let (bg, fg) = if i == self.current { (CURRENT_BG, CURRENT_FG) } else { (STATUS_BG, if busy { ACTIVITY } else { STATUS_FG }) };
            let start = x;
            x = badge(&mut self.canvas, &mut self.fonts, x, &label, bg, fg);
            self.tabs.push((Rect { x: start, y: bar.y, w: x - start, h }, i));
        }
        if self.roamer.ws.is_some() {
            let on = self.in_roamer();
            badge(&mut self.canvas, &mut self.fonts, x, "~ roam", if on { ROAM_BG } else { STATUS_BG }, if on { 0xFFFFFF } else { STATUS_FG });
        }
        let _ = BELL;
        let clock = self.clock.clone();
        let w = self.fonts.ui.width(&clock) + 2 * pad;
        let right = self.canvas.width - w;
        badge(&mut self.canvas, &mut self.fonts, right, &clock, BADGE_BG, BADGE_FG);
        self.damage.push(bar);
    }

    /// True when any floating UI overlay, tooltip, toast, drag, or CPU fallback
    /// may read back pixels from `self.canvas` (disabling GPU-only deferred scroll).
    fn has_any_overlay(&self) -> bool {
        self.gpu.is_none()
            || self.gpu_settle.is_some()
            || !self.toasts.is_empty()
            || self.tip_shown.is_some()
            || self.palette.is_some()
            || self.menu.is_some()
            || self.settings.is_some()
            || self.roam_over()
            || self.find.is_some()
            || self.copy_mode.is_some()
            || self.switcher.is_some()
            || self.histpop.is_some()
            || self.hosts.is_some()
            || self.slash.is_some()
            || self.bar.is_some()
            || self.float_pane.is_some()
            || self.drag.is_some()
            || !self.editors.is_empty()
            || self.card.is_some()
            || self.pchips.picked.is_some()
            || self.pchips.at.is_some()
            || self.chip_panel.is_some()
            || self.copied_flash.is_some()
            || self.sel_copy.is_some()
            || self.offered.is_some()
            || self.carried.is_some()
            || !self.floats_under.is_empty()
            || self.side_peek.is_some()
            || !self.carry_under.is_empty()
    }

    fn present(&mut self) {
        let mut damage = std::mem::take(&mut self.damage);
        let scrolls = std::mem::take(&mut self.scroll_copies);
        // Mid-resize, the CPU's way, as without a GPU.
        let settling = self.gpu_settle.is_some();
        if let Some(g) = self.gpu.as_mut().filter(|_| !settling) {
            if g.present(&self.canvas, &damage, &scrolls) {
                return;
            }
            // Not drawn this time: all of it goes up the other way.
            let whole = Rect { x: 0, y: 0, w: self.canvas.width, h: self.canvas.height };
            if let (Some(surface), Some(window)) = (self.surface.as_mut(), self.window.as_ref()) {
                present_frame(surface, window, &self.canvas, vec![whole]);
            }
            return;
        }
        // CPU softbuffer has no VRAM texture copy, so include scrolled rects in damage.
        if !scrolls.is_empty() {
            for s in &scrolls {
                damage.push(s.rect);
            }
            coalesce_damage(&mut damage, self.canvas.width, self.canvas.height);
        }
        if let (Some(surface), Some(window)) = (self.surface.as_mut(), self.window.as_ref()) {
            present_frame(surface, window, &self.canvas, damage);
        }
    }

    /// The workspaces as they are now, written out.
    /// Every pane's scrollback kept, by its place: "1-2" for workspace
    /// 1's second pane, "p1" for the first popped out.
    fn collect_scrollback_dumps(&self) -> Option<Vec<(String, String)>> {
        // Kept on the machine the panes are on, by its session; not here.
        if self.mux.host.is_some() {
            return None;
        }
        // The last session is left as it was while it is on offer.
        if self.offered.is_some() {
            return None;
        }
        let mut dumps = Vec::new();
        for (wi, ws) in self.workspaces.iter().enumerate() {
            let mut ids = Vec::new();
            ws.root.panes(&mut ids);
            for (pi, id) in ids.iter().enumerate() {
                if let Some(text) = self.panes.get(id).filter(|p| p.pty.machine == 0).and_then(|p| p.term.dump(5000, p.shell.at_prompt.then_some(p.shell.prompt_row))) {
                    dumps.push((format!("{}-{}", wi + 1, pi + 1), text));
                }
            }
        }
        for (i, po) in self.popouts.iter().enumerate() {
            if let Some(text) = self.panes.get(&po.pane).and_then(|p| p.term.dump(5000, p.shell.at_prompt.then_some(p.shell.prompt_row))) {
                dumps.push((format!("p{}", i + 1), text));
            }
        }
        Some(dumps)
    }

    fn save_scrollback(&mut self) {
        let Some(dumps) = self.collect_scrollback_dumps() else { return };
        persist::save_scrollback(&dumps);
        self.scrollback_at = Instant::now();
    }

    /// Periodic background scrollback save: writes `.vt` files off the main UI thread.
    fn save_scrollback_async(&mut self) {
        let Some(dumps) = self.collect_scrollback_dumps() else { return };
        self.scrollback_at = Instant::now();
        let _ = std::thread::Builder::new().name("scrollback-save".into()).spawn(move || {
            persist::save_scrollback(&dumps);
        });
    }

    /// Where the window is and how large while it is not maximized: kept
    /// for it while it is.
    fn note_normal(&mut self) {
        let Some(w) = &self.window else { return };
        if w.is_maximized() || w.fullscreen().is_some() {
            return;
        }
        if let Ok(p) = w.outer_position() {
            let s = w.inner_size();
            self.normal = Some((p.x, p.y, s.width, s.height));
        }
    }

    /// Where the main window is and how large, for the next start (see
    /// persist::WindowState): maximized, the size it had before. None for
    /// the quake window, which is placed by its settings.
    fn window_state(&self) -> Option<persist::WindowState> {
        if crate::quake_mode() {
            return None;
        }
        let w = self.window.as_ref()?;
        let maximized = w.is_maximized();
        let (x, y, width, height) = match self.normal {
            Some(n) if maximized => n,
            _ => {
                let pos = w.outer_position().ok()?;
                let size = w.inner_size();
                (pos.x, pos.y, size.width, size.height)
            }
        };
        Some(persist::WindowState { x, y, w: width, h: height, maximized, font_size: self.font_size })
    }

    /// The window kept as it is, in the file a new window opens by when the
    /// session has none for it (after the machine restarts, or a first).
    fn save_window(&self) {
        let Some(state) = self.window_state() else { return };
        if persist::load_window() != Some(state) {
            persist::save_window(&state);
        }
    }

    fn save(&mut self) {
        self.save_window();
        if self.offered.is_some() {
            return;
        }
        let panes = &self.panes;
        let spaces: Vec<PaneId> = self.workspaces.iter().flat_map(|w| w.spaces.iter().copied()).collect();
        let spaces = &spaces;
        let machines = &self.machines;
        // Each pane with the machine it is on, as seen from machine `k`'s
        // session (none: that one).
        let describe_for = |k: usize| {
            move |id: PaneId| {
                let m = crate::mux::split_id(id).0;
                // This machine by its name to another's session, a workspace
                // there mixing machines.
                let host = match m {
                    _ if m == k => None,
                    0 => Some(hostname()),
                    _ => machines.get(m).and_then(|x| x.host.clone()),
                };
                // (A saved layout names terminals by base id: any view of one.)
                let pane = panes.get(&id).or_else(|| panes.iter().find(|(p, _)| crate::mux::base_id(**p) == crate::mux::base_id(id)).map(|(_, p)| p));
                match pane {
                    Some(p) => (p.cmd.clone(), p.pty.cwd(), spaces.contains(&id), host),
                    None => (String::new(), None, spaces.contains(&id), host),
                }
            }
        };
        let describe = describe_for(0);
        let spec_of = |ws: &Workspace, d: &dyn Fn(PaneId) -> (String, Option<PathBuf>, bool, Option<String>)| WorkspaceSpec { name: ws.name.clone(), layout: Some(persist::spec(&ws.root, &d)), saved: ws.saved.as_ref().map(|n| persist::spec(n, &d)), accent: ws.accent.clone(), theme: ws.theme.clone(), on_open: ws.on_open.clone(), on_focus: ws.on_focus.clone(), id: Some(ws.id), rev: Some(ws.rev), mark: ws.mark, tint: ws.tint.clone(), focus: Some(crate::mux::split_id(crate::mux::base_id(ws.focus)).1), ..Default::default() };
        // Every one, to be brought back; each marked with its home when it is
        // not this machine (its home's session shares it, not this one).
        let mut workspaces: Vec<WorkspaceSpec> = self
            .workspaces
            .iter()
            .map(|ws| WorkspaceSpec { home: (ws.home != 0).then(|| machines.get(ws.home).and_then(|x| x.host.clone())).flatten(), ..spec_of(ws, &describe) })
            .collect();
        workspaces.extend(self.unreached.iter().cloned());
        // The roamer, as one of them (for every window), after the tabs'.
        workspaces.extend(self.roamer.ws.as_ref().map(|ws| WorkspaceSpec { roamer: Some(self.roam_place()), ..spec_of(ws, &describe) }));
        let roam = self.roam_all().first().and_then(|r| panes.get(r)).and_then(|p| p.pty.cwd()).or(self.roamer.cwd.clone()).map(|p| persist::shorten(&p));
        let popouts = self.popouts.iter().filter(|po| crate::mux::split_id(po.pane).0 == 0).map(|po| persist::spec(&Node::Pane(po.pane), &describe)).collect();
        let session = Session { current: self.current, roam, roamer: None, workspaces, popouts, window: self.window_state(), more: 0, first: false, resume: Default::default(), windows: Vec::new(), current_id: None };
        // The window's machine's session keeps them all, for the next window
        // to take up (reaching the other machines again), and saves every
        // window's together for after a restart. Each other machine's keeps
        // its own, for a window opened on it. Not while the window waits for
        // terminals to take a machine's shared workspaces in (see
        // shared.rs): said once it has them.
        let mut said: Vec<(u64, String)> = Vec::new();
        let waits = |k: usize| self.sync_waiting.contains_key(&k);
        if !waits(0) {
            said.extend(session.workspaces.iter().filter(|w| w.shareable()).filter_map(|w| Some((w.id?, w.shared_shape()))));
            if let Ok(text) = toml::to_string(&session) {
                crate::debuglog::count("layout sent");
                self.mux.layout(text);
            }
        }
        for (k, m) in machines.iter().enumerate().skip(1) {
            if waits(k) {
                continue;
            }
            // Its workspaces: those it is the home of, whatever machines
            // their terminals are on.
            let d = describe_for(k);
            let own: Vec<WorkspaceSpec> = self
                .workspaces
                .iter()
                .filter(|ws| ws.home == k)
                .map(|ws| spec_of(ws, &d))
                .collect();
            said.extend(own.iter().filter(|w| w.shareable()).filter_map(|w| Some((w.id?, w.shared_shape()))));
            if let Ok(text) = toml::to_string(&Session { workspaces: own, ..Default::default() }) {
                m.client.layout(text);
            }
        }
        // The other windows of a session brought back, now that this one's
        // workspaces are the session's.
        if !self.open_later.is_empty() && !waits(0) {
            let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("jot"));
            for path in std::mem::take(&mut self.open_later) {
                open_detached(&exe, &["--restore".as_ref(), path.as_os_str()]);
            }
        }
        for (id, shape) in said {
            self.said_shape(id, shape);
        }
        self.saved_at = Instant::now();
        self.unsaved = !self.sync_waiting.is_empty();
    }

    fn poll_gpu_ready(&mut self) {
        let Some(rx) = &self.gpu_rx else { return };
        match rx.try_recv() {
            Ok(Some(ready)) => {
                self.gpu_rx = None;
                if let Some(window) = &self.window {
                    let size = window.inner_size();
                    self.gpu = unsafe { crate::gpu::Gpu::from_ready(ready, window, size.width, size.height) };
                }
                if crate::debug() {
                    eprintln!("drawn with {}", self.gpu.as_ref().map_or("the CPU".to_string(), |g| format!("the GPU: {}", g.name)));
                }
                if self.gpu.is_some() {
                    self.full = true;
                    self.redraw();
                }
            }
            Ok(None) | Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.gpu_rx = None;
                if crate::debug() {
                    eprintln!("drawn with the CPU");
                }
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
        }
    }
}

impl ApplicationHandler<()> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attrs = if crate::quake_mode() {
            quake::attributes()
        } else {
            let attrs = window_attributes("jot", LogicalSize::new(1400.0, 900.0)).with_decorations(self.config.title_bar.eq_ignore_ascii_case("system"));
            // Where it was left, as large, maximized if it was, its font as
            // zoomed; where it was only if a monitor is still there.
            match self.start_window {
                Some(s) => {
                    let seen = event_loop.available_monitors().any(|m| {
                        let (p, z) = (m.position(), m.size());
                        let (cx, cy) = (s.x + s.w as i32 / 2, s.y + s.h as i32 / 2);
                        cx >= p.x && cy >= p.y && cx < p.x + z.width as i32 && cy < p.y + z.height as i32
                    });
                    let attrs = attrs.with_inner_size(winit::dpi::PhysicalSize::new(s.w, s.h)).with_maximized(s.maximized);
                    if seen { attrs.with_position(winit::dpi::PhysicalPosition::new(s.x, s.y)) } else { attrs }
                }
                None => attrs,
            }
        };
        let window = Rc::new(event_loop.create_window(attrs).expect("failed to create window"));
        // On Android a window has one producer: the GPU's, from the start
        // (the CPU's would keep it, and Vulkan could not have it after).
        if !cfg!(target_os = "android") {
            let context = Context::new(window.clone()).expect("failed to connect to display");
            self.surface = Some(Surface::new(&context, window.clone()).expect("failed to create surface"));
        }
        self.phone_start();
        self.scale = window.scale_factor() as f32;
        if (self.scale - 1.0).abs() > 1e-4 {
            self.fonts = Box::new(Fonts::new(&self.font_choice(), self.scale));
            self.rebuild_pane_fonts();
        }
        let size = window.inner_size();
        self.canvas.resize(size.width as i32, size.height as i32);
        if let Some(s) = self.surface.as_mut() {
            let _ = s.resize(NonZeroU32::new(size.width.max(1)).unwrap(), NonZeroU32::new(size.height.max(1)).unwrap());
        }
        // Defer GPU initialization to a background thread launched right after
        // frame #1 presents, so the window opens immediately (~20-40 ms) instead
        // of blocking ~240 ms on Vulkan adapter/device discovery.
        if self.config.renderer != "cpu" {
            self.gpu_display = Some(event_loop.owned_display_handle());
        } else if crate::debug() {
            eprintln!("drawn with the CPU");
        }
        self.window = Some(window);
        // Its size from before, if it opened maximized; else as it is.
        self.normal = self.start_window.map(|s| (s.x, s.y, s.w, s.h));
        self.note_normal();
        self.start();
        self.open_pending_popouts(event_loop);
        self.load_recent();
        // The folders your shells have been in, for @ (places.rs).
        std::thread::spawn(places::seed_from_history);
        self.set_title();
        self.relayout();
        // Its workspaces said to its sessions at once: shared, every other
        // window has them now, not at the first change or half a minute on.
        self.unsaved = true;
        // The quake window, just started by jot --quake: shown (started
        // again by jot restart while hidden, not until the key asks).
        if crate::quake_mode() {
            if crate::quake_hidden() {
                self.quake_hide();
            } else {
                self.quake_show();
            }
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, _: ()) {
        self.poll_gpu_ready();
        self.poll_ports();
        self.drain(event_loop);
        self.collect_ran();
        // A machine that could not be reached tested fine: tried again.
        let passed: Vec<String> = self.machine_tests.lock().map(|t| t.iter().filter(|(_, s)| s.len() == 4 && s.iter().all(|s| s.ok == Some(true))).map(|(h, _)| h.clone()).collect()).unwrap_or_default();
        for host in passed {
            if let Some(m) = self.machines.iter_mut().find(|m| m.host.as_deref() == Some(host.as_str()) && m.why.is_some()) {
                m.why = None;
                m.client.try_again();
            }
        }
        // A machine's test moved on: Settings shows it.
        if self.settings.is_some() {
            self.full = true;
            self.redraw();
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, wid: WindowId, event: WindowEvent) {
        crate::fsprobe::busy();
        // The last workspace closed: jot is on its way out (event_loop.exit);
        // what the window still says meanwhile has no workspace to go to.
        if self.workspaces.is_empty() {
            return;
        }
        // A popped-out pane's window: its own drawing, mouse and size;
        // its keys go where every key goes, to the pane with the keyboard.
        if self.window.as_ref().is_some_and(|w| w.id() != wid) {
            let keys = matches!(event, WindowEvent::KeyboardInput { .. } | WindowEvent::ModifiersChanged(_));
            if keys || !self.popout_event(wid, &event) {
                if !keys {
                    return;
                }
            } else {
                return;
            }
        }
        match event {

            // A file from the desktop, held over a pane and dropped on it
            // (chipdrag.rs).
            WindowEvent::HoveredFile(path) => self.file_hovered(Some(path)),
            WindowEvent::HoveredFileCancelled => self.file_hovered(None),
            WindowEvent::DroppedFile(path) => self.file_dropped(path),
            WindowEvent::CloseRequested => {
                self.save_scrollback();
                self.save();
                event_loop.exit();
            }
            // Kept for the next start, with the session (see save_window).
            WindowEvent::Moved(_) => {
                self.unsaved = true;
                self.note_normal();
            }
            WindowEvent::Resized(size) => {
                self.unsaved = true;
                self.note_normal();
                // Taken up when the frame is drawn, the last size only.
                self.resized = Some((size.width, size.height));
                self.redraw();
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.scale = scale_factor as f32;
                self.set_font_size(self.font_size);
            }
            WindowEvent::ModifiersChanged(m) => {
                self.mods = m.state();
                self.update_link();
            }
            WindowEvent::KeyboardInput { event, is_synthetic: false, .. } => self.key(event, event_loop),
            // Phone mode tried on the desktop: the left button is a finger.
            WindowEvent::CursorMoved { position, .. } if self.phone_pressed() => self.phone_finger(winit::event::TouchPhase::Moved, 0, position.x, position.y, event_loop),
            WindowEvent::MouseInput { state, button: MouseButton::Left, .. } if self.phone.is_some() => {
                let (x, y) = (self.pointer.0 as f64, self.pointer.1 as f64);
                let phase = if state == ElementState::Pressed { winit::event::TouchPhase::Started } else { winit::event::TouchPhase::Ended };
                self.phone_finger(phase, 0, x, y, event_loop);
            }
            WindowEvent::CursorMoved { position, .. } => self.mouse_move(position.x as i32, position.y as i32),
            WindowEvent::CursorLeft { .. } => {
                self.title_leave();
                self.peek_leave();
                self.roam_leave();
                self.light_divider(None);
                self.float_leave();
            }
            WindowEvent::MouseInput { state: ElementState::Pressed, button, .. } => self.mouse_press(button, event_loop),
            WindowEvent::MouseInput { state: ElementState::Released, .. } => self.mouse_release(),
            // A finger on a phone: a tap, a scroll or a swipe (phone.rs).
            WindowEvent::Touch(t) if self.phone.is_some() => self.phone_touch(t, event_loop),
            // A finger elsewhere (a touch screen): the pointer and its left
            // button.
            WindowEvent::Touch(t) => {
                self.mouse_move(t.location.x as i32, t.location.y as i32);
                match t.phase {
                    winit::event::TouchPhase::Started => self.mouse_press(winit::event::MouseButton::Left, event_loop),
                    winit::event::TouchPhase::Ended | winit::event::TouchPhase::Cancelled => self.mouse_release(),
                    winit::event::TouchPhase::Moved => {}
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let lines = match delta {
                    // Three lines a notch, more the faster the wheel turns: a
                    // flick goes a long way, a slow turn line by line.
                    MouseScrollDelta::LineDelta(_, y) => {
                        let quick = self.wheel_at.elapsed() < Duration::from_millis(60);
                        self.wheel_streak = if quick { (self.wheel_streak + 1).min(8) } else { 0 };
                        self.wheel_at = Instant::now();
                        -(y * 3.0 * (1.0 + self.wheel_streak as f32 / 2.0)) as isize
                    }
                    MouseScrollDelta::PixelDelta(p) => -(p.y / self.fonts.cell_h as f64) as isize,
                };
                if lines != 0 && !self.finder_wheel(lines) && !self.title_wheel(lines) && !self.quake_bar_wheel(lines) && !self.settings_scroll(lines) && !self.tools_wheel(self.pointer.0, self.pointer.1, lines) && !self.sidebar_wheel(lines) && !self.editor_wheel(lines) {
                    self.scroll(lines);
                }
            }
            WindowEvent::Focused(on) => {
                self.focused_window = on;
                if !on {
                    self.quake_blurred();
                }
                if let Some(id) = self.focused() {
                    if let Some(p) = self.panes.get_mut(&id) {
                        p.full = true;
                    }
                }
                self.redraw();
            }
            WindowEvent::RedrawRequested => self.draw(),
            _ => {}
        }
    }

    /// Quitting, by any way: the window kept as it is, for the next start.
    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        self.save_window();
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        // Before the window (Android gives it only with its surface, after
        // the loop starts): nothing to look after yet.
        if self.workspaces.is_empty() {
            return;
        }
        // Busy until it waits for events again: the watchdog (fsprobe.rs)
        // tells a stall from a rest by this.
        crate::fsprobe::busy();
        crate::fsprobe::watch();
        if !self.probe_waker {
            self.probe_waker = true;
            let proxy = self.proxy.clone();
            crate::fsprobe::set_waker(Box::new(move || {
                let _ = proxy.send_event(());
            }));
        }
        // A network path's answer came: the link under the pointer, and
        // what was drawn from such paths, looked at again.
        if crate::fsprobe::take_changed() {
            self.update_link();
            // (And a selection's strip, its path known now.)
            self.sel_refresh();
            self.full = true;
            self.redraw();
        }
        self.about_to_wait_inner(event_loop);
        crate::fsprobe::idle();
    }
}

impl App {
    fn about_to_wait_inner(&mut self, event_loop: &ActiveEventLoop) {
        // Debugging: what happened this last second, counted.
        if self.dbg_at.elapsed() >= Duration::from_secs(1) {
            self.dbg_at = Instant::now();
            crate::debuglog::summary();
        }
        // Queues changed by what was done: told to the session.
        self.sync_queues();
        self.hosts_go();
        // The sidebar drawn again when what it shows changed by itself.
        if self.sidebar_moved() {
            crate::debuglog::count("sidebar changed");
            self.side_dirty = true;
            self.redraw();
        }
        // What the machines hold that this window does not show, for the
        // sidebar, the picker and Alt , and Alt ., every few seconds.
        if self.listed_at.elapsed() > Duration::from_secs(3) {
            self.listed_at = Instant::now();
            // Names given in another window, taken up here too (stat-gated).
            if let Some(names) = persist::load_term_names_if_changed(&mut self.term_names_mtime) {
                if names != self.term_names {
                    self.term_names = names;
                    self.full = true;
                }
            }
            for m in &self.machines {
                if m.client.connected() {
                    m.client.list();
                }
            }
        }
        // Notes, to-dos, the clipboard history, jot's panel, as other windows
        // have left them (tools/scope.rs).
        self.shared_lists_tick();
        // Files going to or coming from other machines (transfers.rs).
        self.transfers_tick();
        // A failed one's ghost, shown a moment, gone (ghost.rs).
        if self.ghosts.list.iter().any(|g| g.failed.is_some()) {
            self.ghosts_tick(&[], &[]);
        }
        self.chip_news_tick();
        // The ports the panes listen on, for their headers (ports.rs).
        self.poll_ports();
        if self.ports_at.elapsed() >= ports::PORTS_EVERY {
            self.scan_ports();
        }
        // Soon after a change, as other windows sharing its workspaces show
        // it too (see shared.rs).
        // A line between panes dragged: the other windows follow it.
        let after = if matches!(self.drag, Some(Drag::Divider(_))) { SAVE_AFTER / 4 } else { SAVE_AFTER };
        if self.unsaved && self.behind.is_none() && self.saved_at.elapsed() > after {
            self.save();
        }
        // Once a second for the captions and the clock, and to save the
        // folders the panes have moved to.
        self.expire_toasts();
        if ENDING.load(Ordering::SeqCst) {
            self.look_back();
            self.save_scrollback();
            self.save();
            return event_loop.exit();
        }
        // The panes' scrollback is kept every five minutes as well as at the end.
        if self.scrollback_at.elapsed() > Duration::from_secs(300) {
            self.save_scrollback_async();
        }
        if self.saved_at.elapsed() > Duration::from_secs(30) {
            self.save();
        }
        // A queued command waiting for the shell's line editor: looked at
        // again soon (zero allocation when no queue is due).
        let has_due = self.panes.values().any(|p| p.shell.queue_due);
        if has_due {
            let due: Vec<PaneId> = self.panes.iter().filter(|(_, p)| p.shell.queue_due).map(|(id, _)| *id).collect();
            for id in &due {
                self.queue_tick(*id);
            }
        }
        let printing = self.print_tick();
        // Scrollbars to go: when the soonest is.
        let bars = self.scrollbars_tick().map(|at| at.saturating_duration_since(Instant::now()) + Duration::from_millis(20));
        let holding = self.follow_desk_file();
        let soon = if has_due || printing || holding { Duration::from_millis(50) } else if self.unsaved { after } else { Duration::from_secs(1) };
        let soon = bars.map_or(soon, |b| b.min(soon));
        // A sidebar row's card, due once the pointer has rested on it: drawn
        // then, the window woken for it.
        // A card due once the pointer has rested on a link, or a "Copied" to
        // let go: the window woken then (card.rs).
        // Hops followed (away.rs): looked at again while a pane is in ssh
        // or on another machine.
        self.follow_hops();
        let soon = if self.panes.values().any(|p| p.pty.remote() || p.logins.iter().any(|l| l.to.is_none())) { soon.min(Duration::from_millis(1600)) } else { soon };
        let soon = match self.card_tick() {
            Some(at) => soon.min(at.saturating_duration_since(Instant::now()) + Duration::from_millis(5)),
            None => soon,
        };
        // A tooltip, due after a rest on its button (tooltip.rs).
        let soon = match self.tip_tick() {
            Some(at) => soon.min(at.saturating_duration_since(Instant::now()) + Duration::from_millis(5)),
            None => soon,
        };
        // The split button's row, due after a rest on it (splitpop.rs).
        let soon = match self.split_pop_tick() {
            Some(at) => soon.min(at.saturating_duration_since(Instant::now()) + Duration::from_millis(5)),
            None => soon,
        };
        // A running command's card, due after a rest on its chip (jobcard.rs).
        let soon = match self.job_card_tick() {
            Some(at) => soon.min(at.saturating_duration_since(Instant::now()) + Duration::from_millis(5)),
            None => soon,
        };
        // Scroll mode's hint, lit for a key it had no use for, gone dark.
        // Job rows come and go, and their clocks move on (jobrow.rs).
        self.job_rows_tick();
        // A newer jot installed: offered in the title bar (update.rs).
        self.update_tick();
        // Background runs and timers (tools/): ended ones told, due ones run.
        if !self.timers_loaded && !self.panes.is_empty() {
            self.timers_loaded = true;
            self.load_timers();
            self.load_tools();
            self.panel_open();
        }
        let soon = match self.bg_tick() {
            Some(d) => soon.min(d),
            None => soon,
        };
        // Restarting to update: its icon turns, a frame each 16 ms.
        let soon = if self.update.restart_at.is_some() {
            self.full = true;
            self.redraw();
            soon.min(Duration::from_millis(16))
        } else {
            soon
        };
        let soon = match self.scroll_tick() {
            Some(at) => soon.min(at.saturating_duration_since(Instant::now()) + Duration::from_millis(5)),
            None => soon,
        };
        // Keys typed and never answered (guess.rs).
        let soon = self.guess_tick().map_or(soon, |at| soon.min(at.saturating_duration_since(Instant::now()) + Duration::from_millis(5)));
        // Settings › Machines, as it starts or cannot (browser.rs).
        let soon = self.web_tick().map_or(soon, |d| d.min(soon));
        event_loop.set_control_flow(ControlFlow::WaitUntil(Instant::now() + soon));
        // The window has kept its size: its programs told it, each drawing
        // itself again once. Only told: the panes are laid out and drawn
        // at it already, and drawing them all again here was a whole frame
        // for nothing.
        if let Some(at) = self.size_settle {
            if at <= Instant::now() {
                self.size_settle = None;
                let (fw, fh) = (self.fonts.cell_w, self.fonts.cell_h);
                for (id, p) in self.panes.iter_mut() {
                    let Some((cols, rows)) = p.untold.take().filter(|s| *s != p.want) else { continue };
                    crate::debuglog::log(format!("pane {id:x}: {}x{} -> {cols}x{rows}", p.want.0, p.want.1));
                    p.want = (cols, rows);
                    p.resized = Instant::now();
                    // (Its own cell: textsize.rs.)
                    let (cw, ch) = match self.pane_fonts.get(&p.font_step).filter(|_| p.font_step != 0) {
                        Some(f) => (f.cell_w, f.cell_h),
                        None => (fw, fh),
                    };
                    p.pty.resize(cols, rows, ((cols as i32 * cw) as u32, (rows as i32 * ch) as u32));
                }
            } else {
                event_loop.set_control_flow(ControlFlow::WaitUntil(at.min(Instant::now() + soon)));
            }
        }
        // The window has kept its size: back to the GPU, set up for it
        // when the frame, all of it, is sent up.
        if let Some(at) = self.gpu_settle {
            if at <= Instant::now() {
                self.gpu_settle = None;
                self.full = true;
                self.redraw();
            } else {
                event_loop.set_control_flow(ControlFlow::WaitUntil(at.min(Instant::now() + soon)));
            }
        }
        if self.captions_at.elapsed() >= Duration::from_secs(1) {
            self.redraw();
        }
    }
}

/// Fast check for Kitty graphics APC introducer `\x1b_G` anchored on `G` or `_`.
#[inline]
fn has_kitty_graphics(bytes: &[u8]) -> bool {
    if bytes.len() < 3 {
        return false;
    }
    let mut i = 1;
    let end = bytes.len() - 1;
    while i < end {
        let Some(rel) = bytes[i..end].iter().position(|&b| b == b'_') else {
            return false;
        };
        let pos = i + rel;
        if bytes[pos - 1] == 0x1b && bytes[pos + 1] == b'G' {
            return true;
        }
        i = pos + 1;
    }
    false
}

/// Coalesce damaged rectangles: clamp to canvas bounds, collapse to `[whole]`
/// if the entire canvas is covered, merge vertically adjacent/overlapping
/// rects with identical `(x, w)` (e.g. consecutive terminal rows), and drop
/// rects completely contained inside another rect.
fn coalesce_damage(damage: &mut Vec<Rect>, w: i32, h: i32) {
    if damage.len() <= 1 || w <= 0 || h <= 0 {
        return;
    }
    let whole = Rect { x: 0, y: 0, w, h };
    // Fast path: if any rect covers the full canvas, upload once.
    for d in damage.iter() {
        if d.x <= 0 && d.y <= 0 && d.x + d.w >= w && d.y + d.h >= h {
            damage.clear();
            damage.push(whole);
            return;
        }
    }
    // Clamp all rects to canvas bounds and remove empty ones.
    let mut i = 0;
    while i < damage.len() {
        let d = damage[i];
        let x0 = d.x.clamp(0, w);
        let y0 = d.y.clamp(0, h);
        let x1 = (d.x + d.w).clamp(0, w);
        let y1 = (d.y + d.h).clamp(0, h);
        if x0 < x1 && y0 < y1 {
            damage[i] = Rect { x: x0, y: y0, w: x1 - x0, h: y1 - y0 };
            i += 1;
        } else {
            damage.swap_remove(i);
        }
    }
    if damage.len() <= 1 {
        return;
    }
    // Sort by (x, w, y) so rows of the same pane are contiguous and merge into one rect.
    damage.sort_unstable_by_key(|r| (r.x, r.w, r.y, r.h));
    let mut write = 0usize;
    for read in 1..damage.len() {
        let cur = damage[write];
        let nxt = damage[read];
        if cur.x == nxt.x && cur.w == nxt.w && nxt.y <= cur.y + cur.h {
            let y1 = (cur.y + cur.h).max(nxt.y + nxt.h);
            damage[write].h = y1 - cur.y;
        } else {
            write += 1;
            damage[write] = nxt;
        }
    }
    damage.truncate(write + 1);
    // Drop rects completely contained in another rect in-place (zero Vec alloc).
    if damage.len() > 1 {
        let len = damage.len();
        let mut out = 0usize;
        for i in 0..len {
            let r = damage[i];
            let mut contained = false;
            for j in 0..len {
                if i == j {
                    continue;
                }
                let o = damage[j];
                if o.x <= r.x && o.y <= r.y && o.x + o.w >= r.x + r.w && o.y + o.h >= r.y + r.h && (o != r || j < i) {
                    contained = true;
                    break;
                }
            }
            if !contained {
                damage[out] = r;
                out += 1;
            }
        }
        damage.truncate(out);
    }
}

/// What was drawn on a canvas, put on its window: the parts that changed,
/// or all of it when the window's buffer is not the last one shown.
pub(super) fn present_frame(surface: &mut Surface<Rc<Window>, Rc<Window>>, window: &Window, canvas: &Canvas, damage: Vec<Rect>) {
    if damage.is_empty() {
        return;
    }
    let Ok(mut buffer) = surface.buffer_mut() else { return };
    let width = canvas.width as usize;
    if buffer.len() != canvas.pixels.len() {
        return;
    }
    let whole = buffer.age() != 1 || damage.iter().any(|d| d.w == canvas.width && d.h == canvas.height);
    let rects: Vec<softbuffer::Rect> = if whole {
        buffer.copy_from_slice(&canvas.pixels);
        vec![]
    } else {
        damage
            .iter()
            .filter_map(|d| {
                let x0 = d.x.clamp(0, canvas.width) as usize;
                let x1 = (d.x + d.w).clamp(0, canvas.width) as usize;
                let y0 = d.y.clamp(0, canvas.height) as usize;
                let y1 = (d.y + d.h).clamp(0, canvas.height) as usize;
                if x0 >= x1 || y0 >= y1 {
                    return None;
                }
                for y in y0..y1 {
                    buffer[y * width + x0..y * width + x1].copy_from_slice(&canvas.pixels[y * width + x0..y * width + x1]);
                }
                Some(softbuffer::Rect { x: x0 as u32, y: y0 as u32, width: NonZeroU32::new((x1 - x0) as u32)?, height: NonZeroU32::new((y1 - y0) as u32)? })
            })
            .collect()
    };
    window.pre_present_notify();
    let _ = if whole || rects.is_empty() { buffer.present() } else { buffer.present_with_damage(&rects) };
}

/// What a pane held when jot last ended, shown above its new prompt,
/// with a line saying when it was kept.
fn restore_scrollback(pane: Option<&mut Pane>, name: &str) {
    let (Some(p), Some((text, when))) = (pane, persist::load_scrollback(name)) else { return };
    let ago = when.elapsed().map(commands::human).unwrap_or_default();
    let line = format!("\x1b[0m\r\n\x1b[2m── kept from the last run, {ago} ago ──\x1b[0m\r\n");
    p.term.write(text.as_bytes());
    p.term.write(line.as_bytes());
}

/// Set when jot is asked to end (SIGTERM, SIGHUP, as at a logout): the
/// next turn of the loop keeps everything and ends.
static ENDING: AtomicBool = AtomicBool::new(false);

extern "C" fn on_end_signal(_: libc::c_int) {
    ENDING.store(true, Ordering::SeqCst);
}

pub fn catch_end_signals() {
    unsafe {
        libc::signal(libc::SIGTERM, on_end_signal as extern "C" fn(libc::c_int) as libc::sighandler_t);
        libc::signal(libc::SIGHUP, on_end_signal as extern "C" fn(libc::c_int) as libc::sighandler_t);
    }
}

impl App {
    /// The panes that were in windows of their own, in them again.
    pub(super) fn open_pending_popouts(&mut self, event_loop: &ActiveEventLoop) {
        for (i, spec) in std::mem::take(&mut self.pending_popouts).into_iter().enumerate() {
            let (cmd, cwd, pane, key) = match spec {
                persist::Spec::Pane { cmd, cwd, id, key, .. } => (cmd, cwd.map(|c| persist::expand(&c)).unwrap_or_else(pty::home), id, key),
                persist::Spec::Command(cmd) => (cmd, pty::home(), None, None),
                _ => continue,
            };
            let held = pane.is_some_and(|p| self.held.contains_key(&p));
            self.target = 0;
            let id = self.spawn(Start { cmd, cwd, pane, host: None, key });
            if !held {
                restore_scrollback(self.panes.get_mut(&id), &format!("p{}", i + 1));
            }
            // No window for it (a page reloaded may open none): beside the
            // pane you are in.
            if !self.open_popout_window(id, event_loop) {
                let ws = self.ws_mut();
                let at = ws.focus;
                ws.root.split(at, id, Dir::Across);
                self.changed();
            }
        }
        self.replay_held();
    }
}

/// jot's own window settings: its icon, and its name for the desktop
/// (the X11 class and the Wayland app id), so that a dock or a list of
/// windows shows it as jot, with jot.desktop's icon.
pub(super) fn window_attributes(title: &str, size: impl Into<winit::dpi::Size>) -> winit::window::WindowAttributes {
    let attrs = Window::default_attributes().with_title(title).with_inner_size(size).with_window_icon(app_icon());
    #[cfg(not(target_os = "android"))]
    let attrs = {
        use winit::platform::wayland::WindowAttributesExtWayland;
        use winit::platform::x11::WindowAttributesExtX11;
        let attrs = WindowAttributesExtX11::with_name(attrs, "jot", "jot");
        WindowAttributesExtWayland::with_name(attrs, "jot", "jot")
    };
    attrs
}

/// The icon built in: a prompt on tomato, at 64 pixels, as a window's is
/// shown; X11 takes no more in one request than a 256 one would need.
fn app_icon() -> Option<winit::window::Icon> {
    static DECODED: std::sync::OnceLock<Option<(Vec<u8>, u32, u32)>> = std::sync::OnceLock::new();
    let (rgba, w, h) = DECODED
        .get_or_init(|| {
            static PNG: &[u8] = include_bytes!("../assets/jot.png");
            let mut reader = png::Decoder::new(std::io::Cursor::new(PNG)).read_info().ok()?;
            let mut buf = vec![0; reader.output_buffer_size()?];
            let info = reader.next_frame(&mut buf).ok()?;
            if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
                return None;
            }
            let (w, h) = (info.width as usize, info.height as usize);
            let k = (w / 64).max(1);
            let (ow, oh) = (w / k, h / k);
            let mut out = vec![0u8; ow * oh * 4];
            for y in 0..oh {
                for x in 0..ow {
                    let mut sum = [0u32; 4];
                    for dy in 0..k {
                        for dx in 0..k {
                            let i = ((y * k + dy) * w + x * k + dx) * 4;
                            let a = buf[i + 3] as u32;
                            sum[0] += buf[i] as u32 * a;
                            sum[1] += buf[i + 1] as u32 * a;
                            sum[2] += buf[i + 2] as u32 * a;
                            sum[3] += a;
                        }
                    }
                    let o = (y * ow + x) * 4;
                    if sum[3] != 0 {
                        out[o] = (sum[0] / sum[3]) as u8;
                        out[o + 1] = (sum[1] / sum[3]) as u8;
                        out[o + 2] = (sum[2] / sum[3]) as u8;
                    }
                    out[o + 3] = (sum[3] / (k * k) as u32) as u8;
                }
            }
            Some((out, ow as u32, oh as u32))
        })
        .as_ref()?;
    winit::window::Icon::from_rgba(rgba.clone(), *w, *h).ok()
}

#[cfg(test)]
mod icon_test {
    #[test]
    fn icon_decodes() {
        assert!(super::app_icon().is_some());
    }
}

impl Drop for App {
    /// The window going: its panes left running in the session, for the
    /// next window to take up. (A pane closed while the window is open
    /// still ends.)
    fn drop(&mut self) {
        for m in &self.machines {
            m.client.detach();
        }
    }
}

impl App {
    /// Another machine's session reached again: each pane's terminal made
    /// anew from what the session kept, so it is as it is there, with what
    /// was printed meanwhile. Panes gone meanwhile are returned, to close;
    /// any it has that this window did not, a workspace of their own.
    fn taken_back(&mut self, k: usize, held: Vec<crate::mux::Held>) -> Vec<PaneId> {
        use crate::mux::app_id;
        let back: Vec<PaneId> = held.iter().map(|h| app_id(k, h.pane)).collect();
        // A pane waiting for its terminal (made before the machine was
        // reached, the terminal asked for then) has not ended for not being
        // given: the connection can be made before it is asked for. Asked
        // for again, and filled when it comes (see taken).
        let waiting: Vec<u64> = self.panes.iter().filter(|(id, p)| self.machine_of(**id) == k && !back.contains(id) && p.pty.pid == 0 && !p.pty.end).map(|(id, _)| crate::mux::split_id(*id).1).collect();
        if !waiting.is_empty() {
            crate::debuglog::log(format!("machine {k}: panes waiting for their terminals, asked for: {waiting:?}"));
            self.filling.extend(waiting.iter().map(|sid| (k, *sid)));
            if let Some(m) = self.machines.get(k) {
                m.client.take(waiting.clone());
            }
        }
        let gone: Vec<PaneId> = self.panes.keys().copied().filter(|id| self.machine_of(*id) == k && !back.contains(id) && !waiting.contains(&crate::mux::split_id(*id).1)).collect();
        let mut new = Vec::new();
        for h in held {
            if let Err(h) = self.refill(k, h) {
                new.push(h.pane);
                self.held.insert(app_id(k, h.pane), h);
            }
        }
        // The quake window, given terminals it showed once and swapped out
        // since: left to the session, listed as running on, not gathered
        // into a workspace of their own (it has one a machine). Only for a
        // machine it has none on do they make that one.
        let new = if crate::quake_mode() && (0..self.workspaces.len()).any(|wi| self.ws_machine(wi) == k) {
            for p in new {
                self.held.remove(&app_id(k, p));
                if let Some(m) = self.machines.get(k) {
                    m.client.release(p);
                }
            }
            self.listed_at = Instant::now() - Duration::from_secs(60);
            Vec::new()
        } else if self.shares_with.contains(&k) {
            // A session that shares workspaces tells their list right after:
            // what of these it has is taken up from it, the rest let go then
            // (see apply_shared).
            self.unclaimed.insert(k, new);
            Vec::new()
        } else {
            new
        };
        if !new.is_empty() {
            let panes: Vec<persist::Spec> = new.iter().map(|id| persist::Spec::Pane { cmd: String::new(), cwd: None, empty: false, id: Some(*id), host: None, key: None }).collect();
            let layout = if panes.len() == 1 { panes.into_iter().next() } else { Some(persist::Spec::Across { v: panes, sizes: Vec::new() }) };
            let host = self.machines.get(k).and_then(|m| m.host.clone()).filter(|_| k > 0);
            let name = if crate::quake_mode() { quake::QUAKE_WORKSPACE.to_string() } else { sidebar::random_name() };
            self.add_workspace(&WorkspaceSpec { name, layout, host, ..Default::default() });
        }
        self.replay_held();
        // Its layout told again: the session kept it for the next window.
        self.unsaved = true;
        self.set_title();
        self.full = true;
        self.redraw();
        gone
    }
}

/// What machine `k`'s session says, handed to the window: its panes by
/// the window's names for them, and the window woken.
fn hearer(k: usize, tx: std::sync::mpsc::Sender<Output>, proxy: EventLoopProxy<()>, woken: Arc<AtomicBool>) -> impl Fn(crate::mux::Heard) + Send + Sync + 'static {
    use crate::mux::{app_id, Heard};
    let tx = std::sync::Mutex::new(tx);
    move |heard: Heard| {
        let id = |p: u64| app_id(k, p);
        let out = match heard {
            Heard::Output(p, b) => Output::Bytes(id(p), b),
            Heard::Exit(p) => Output::Exit(id(p)),
            Heard::Mode(p, raw) => Output::Mode(id(p), raw),
            Heard::Ran(p, cmd) => Output::Ran(id(p), cmd),
            Heard::TeeLines(p, n) => Output::TeeLines(id(p), n),
            Heard::TeeEnd(p, n, e) => Output::TeeEnd(id(p), n, e),
            Heard::Proc(p, pr) => Output::Proc(id(p), pr),
            Heard::Back(held) => Output::Back(k, held),
            Heard::Failed(why) => Output::Failed(k, why),
            Heard::Listing(l, procs, titles) => Output::Listing(k, l, procs, titles),
            Heard::Taken(h) => Output::Taken(k, h),
            Heard::Workspaces(s, h) => Output::Workspaces(k, s, h),
            Heard::Numbers(n) => Output::Numbers(k, n),
            Heard::Size(p, cols, rows) => Output::Size(id(p), cols, rows),
            Heard::Restarting => Output::Restarting(k),
            Heard::Reopen(exe) => Output::Reopen(k, exe),
            Heard::Projects(list) => Output::Projects(k, list),
            Heard::Gone => Output::Gone(k),
        };
        if let Ok(tx) = tx.lock() {
            let _ = tx.send(out);
        }
        if !woken.swap(true, Ordering::AcqRel) {
            let _ = proxy.send_event(());
        }
    }
}

/// Pre-parsed metadata for a session's `Listed` workspace entry so `foot.rs`
/// and `titlebar.rs` never re-parse TOML on every frame.
pub struct ListedMeta {
    pub name: String,
    pub accent: Option<String>,
    pub is_quake: bool,
    pub valid: bool,
}

impl ListedMeta {
    pub fn parse(spec: &str) -> Self {
        match toml::from_str::<WorkspaceSpec>(spec) {
            Ok(s) => {
                let is_quake = s.name == quake::QUAKE_WORKSPACE;
                Self { name: s.name, accent: s.accent, is_quake, valid: true }
            }
            Err(_) => Self { name: String::new(), accent: None, is_quake: false, valid: false },
        }
    }
}

/// A machine whose session the window shows workspaces of: this one
/// (or, for `jot ssh`, the one it was opened on) first.
pub struct Machine {
    pub host: Option<String>,
    pub client: Arc<crate::mux::Client>,
    /// Its workspaces this window does not show, as its session last said.
    pub listing: Vec<crate::mux::Listed>,
    /// Cached parsed `(name, accent, is_quake)` for each entry of `listing`.
    pub listing_meta: Vec<ListedMeta>,
    /// What each of its terminals runs now, and where, as its session last
    /// said with that list: by its name there.
    pub procs: HashMap<u64, (String, bool, String)>,
    /// The title each of its terminals' programs set last, as its session
    /// last said.
    pub titles: HashMap<u64, String>,
    /// Added in the sidebar: listed there whether or not a pane of it is
    /// shown.
    pub added: bool,
    /// Its server said it is being swapped for a newer one: when the
    /// connection ends, it is reached again, not given up.
    pub restarting: bool,
    /// Why it could not be connected to, last time; none once it is.
    pub why: Option<String>,
}

impl App {
    /// The place among the window's machines of `host`: one of them, or
    /// a new one, reached in the background (its panes wait for it).
    pub(super) fn machine(&mut self, host: &str) -> usize {
        if let Some(m) = self.machines.iter().position(|m| m.host.as_deref() == Some(host)) {
            self.machines[m].client.try_again();
            return m;
        }
        let k = self.machines.len();
        let hear = hearer(k, self.tx.clone(), self.proxy.clone(), self.woken.clone());
        self.machines.push(Machine { host: Some(host.to_string()), client: crate::mux::Client::lazy(host, hear), listing: Vec::new(), listing_meta: Vec::new(), procs: HashMap::new(), titles: HashMap::new(), added: false, restarting: false, why: None });
        k
    }

    /// The machine a pane is on.
    fn machine_of(&self, id: PaneId) -> usize {
        crate::mux::split_id(id).0
    }
}

/// What a pane's terminal answers its program (cursor reports, colors
/// asked for), sent to it in its session; not while replaying.
/// What the program asks of its terminal answered, while this window
/// `speaks` for it (see [`Pty::speaks`]).
fn reply_to(client: &Arc<crate::mux::Client>, pane: u64, speaks: std::rc::Rc<std::cell::Cell<bool>>) -> vt::Reply {
    let mux = client.clone();
    Box::new(move |bytes: &[u8]| {
        if speaks.get() && !mux.mute.load(Ordering::Acquire) {
            mux.input(pane, bytes);
        }
    })
}

impl App {
    /// Panes a machine's session holds for this window that no workspace
    /// took up (popped out, roaming, a layout lost): a workspace of their
    /// own on each machine. `skip`: this machine's, kept for pop-outs.
    fn keep_left(&mut self, skip: &[u64]) {
        let mut by_machine: std::collections::BTreeMap<usize, Vec<u64>> = Default::default();
        for id in self.held.keys().copied() {
            let (m, p) = crate::mux::split_id(id);
            if !(m == 0 && skip.contains(&p)) {
                by_machine.entry(m).or_default().push(p);
            }
        }
        // Terminals no pane showed: left to the session, listed in the
        // sidebar as running on, rather than gathered into a workspace. Only
        // a window that would otherwise be empty shows them.
        if !self.workspaces.is_empty() {
            for (m, left) in by_machine {
                for p in left {
                    self.held.remove(&crate::mux::app_id(m, p));
                    if let Some(x) = self.machines.get(m) {
                        x.client.release(p);
                    }
                }
            }
            self.listed_at = Instant::now() - Duration::from_secs(60);
            return;
        }
        for (m, mut left) in by_machine {
            left.sort();
            let panes: Vec<persist::Spec> = left.iter().map(|p| persist::Spec::Pane { cmd: String::new(), cwd: None, empty: false, id: Some(*p), host: None, key: None }).collect();
            let layout = if panes.len() == 1 { panes.into_iter().next() } else { Some(persist::Spec::Across { v: panes, sizes: Vec::new() }) };
            let host = (m > 0).then(|| self.machines.get(m).and_then(|x| x.host.clone())).flatten();
            let name = if crate::quake_mode() { quake::QUAKE_WORKSPACE.to_string() } else { sidebar::random_name() };
            self.add_workspace(&WorkspaceSpec { name, layout, host, ..Default::default() });
        }
    }
}

impl App {
    /// /connect HOST in a pane: the pane you are in becomes a shell on
    /// HOST, in its place, once HOST is reached (now, if it is already).
    /// Until then the pane says so.
    pub(super) fn connect_pane(&mut self, host: &str) {
        if let Some(at) = self.focused() {
            self.connect_pane_at(at, host);
        }
    }

    pub(super) fn connect_pane_at(&mut self, at: PaneId, host: &str) {
        let k = self.machine(host);
        // Remembered in the sidebar from now on, as one added there.
        if !self.machines[k].added {
            self.machines[k].added = true;
            self.remember_machine(host);
        }
        self.connecting.retain(|(_, p)| *p != at);
        self.connecting.push((k, at));
        if self.machines[k].client.connected() {
            self.connected(k);
        } else {
            self.print_note(at, &format!("connecting to {host}…"));
        }
    }

    /// Machine `k` reached: the panes waiting on it become shells there.
    fn connected(&mut self, k: usize) {
        if let Some(m) = self.machines.get_mut(k) {
            m.why = None;
            m.client.quiet(false);
        }
        // Terminals of it a list of shared workspaces waits for.
        self.ask_waiting(k);
        let (now, later): (Vec<_>, Vec<_>) = std::mem::take(&mut self.connecting).into_iter().partition(|(m, _)| *m == k);
        self.connecting = later;
        for (_, at) in now {
            let Some(wi) = self.workspaces.iter().position(|w| w.root.contains(at)) else { continue };
            self.target = k;
            let new = self.spawn(Start { cmd: String::new(), cwd: PathBuf::from("~"), pane: None, host: None, key: None });
            let ws = &mut self.workspaces[wi];
            ws.root.replace(at, new);
            if ws.focus == at {
                ws.focus = new;
            }
            // Its own shell, here, ended.
            if let Some(p) = self.panes.get_mut(&at) {
                p.pty.end = true;
            }
            self.panes.remove(&at);
        }
        self.changed();
        self.set_title();
    }

    /// Machine `k` could not be reached: the panes waiting on it say why
    /// and stay as they were. With nothing of it shown, one of config.toml's
    /// is tried now and then (a laptop's network, or its VPN, may come up
    /// after jot does), and at once when switched to; another (/connect,
    /// once) is not tried again.
    fn not_reached(&mut self, k: usize, why: &str) {
        let host = self.machines.get(k).and_then(|m| m.host.clone()).unwrap_or_default();
        // In words: what is wrong, and what to do.
        let (name, port) = machines::ssh_target(&host);
        let (explained, _) = machines::explain(why, &host, &name, port);
        let why = explained.lines().next().unwrap_or("").to_string();
        let why = why.as_str();
        if let Some(m) = self.machines.get_mut(k) {
            m.why = Some(explained.clone());
        }
        let (now, later): (Vec<_>, Vec<_>) = std::mem::take(&mut self.connecting).into_iter().partition(|(m, _)| *m == k);
        self.connecting = later;
        for (_, at) in &now {
            self.print_note(*at, &format!("could not reach {host}: {why}"));
        }
        if !self.panes.keys().any(|id| crate::mux::split_id(*id).0 == k) {
            if self.machines[k].added {
                self.machines[k].client.quiet(true);
            } else {
                self.machines[k].client.give_up();
            }
        } else if now.is_empty() {
            self.toast_with(&format!("Cannot reach {host}"), &format!("{why} · trying again"), Some(0xE5484D), None, Some(("Try now", crate::palette::Action::Reconnect(k))));
        }
    }
}

impl App {
    /// A word about the pane under its command line, where what a slash
    /// command did is shown: connecting, or why not.
    fn print_note(&mut self, id: PaneId, text: &str) {
        if let Some(p) = self.panes.get_mut(&id) {
            p.shell.ran = Some(("/connect".into(), text.to_string(), None));
            p.full = true;
        }
        self.relayout();
    }
}

impl App {
    /// A machine added in the sidebar: reached in the background, kept in
    /// the sidebar with what it holds, and remembered.
    pub(super) fn add_machine(&mut self, host: &str) {
        let k = self.machine(host);
        self.machines[k].added = true;
        self.listed_at = Instant::now() - Duration::from_secs(60);
        self.remember_machine(host);
        self.full = true;
        self.redraw();
    }

    /// Panes taken: the workspace waiting on them made, with them in it.
    fn taken(&mut self, k: usize, held: Vec<crate::mux::Held>) {
        // Terminals a list of shared workspaces waited for.
        let Some(held) = self.shared_taken(k, held) else { return };
        // Terminals panes here waited for (see taken_back): in them.
        if !held.is_empty() && held.iter().all(|h| self.filling.contains(&(k, h.pane))) {
            for h in held {
                self.filling.retain(|f| *f != (k, h.pane));
                crate::debuglog::log(format!("pane {:x}: its terminal come", crate::mux::app_id(k, h.pane)));
                let _ = self.refill(k, h);
            }
            self.replay_held();
            self.full = true;
            return self.redraw();
        }
        let first = held.first().map(|h| h.pane);
        for h in held {
            self.held.insert(crate::mux::app_id(k, h.pane), h);
        }
        let Some(i) = self.taking.iter().position(|(m, s, _)| *m == k && s.layout.as_ref().is_some_and(|l| first.is_some_and(|f| persist::ids_in_order(l).contains(&f)))) else {
            crate::debuglog::log(format!("taken {k}: {first:?}, which nothing here waited for"));
            return;
        };
        let (_, spec, place) = self.taking.remove(i);
        crate::debuglog::log(format!("taken {k}: {:?} for {place:?}", spec.layout.as_ref().map(persist::ids_in_order).unwrap_or_default()));
        // Taken back for a workspace put back as saved: it is, now.
        if let terminals::Place::Revert(ws_id) = place {
            self.revert_taken(ws_id);
            self.replay_held();
            self.listed_at = Instant::now() - Duration::from_secs(60);
            return self.changed();
        }
        // Where it was to go: a pane still there, a workspace to put it in.
        let at = match place {
            terminals::Place::Into(p) | terminals::Place::Peek(p) | terminals::Place::Back(p) | terminals::Place::Split(p, ..) => {
                let p = self.replaced_by(p);
                self.workspaces.iter().position(|w| w.root.contains(p)).map(|wi| (wi, p))
            }
            _ => None,
        };
        // A whole workspace (one a machine held, opened here) is made as it
        // was; a terminal goes into one.
        let placed = !self.workspaces.is_empty() && place != terminals::Place::Workspace;
        if placed {
            self.target = k;
            let new = self.spawn(Start { cmd: String::new(), cwd: pty::home(), pane: first, host: None, key: None });
            match (place, at) {
                // In place of what the pane showed, which runs on.
                (terminals::Place::Into(_) | terminals::Place::Peek(_) | terminals::Place::Back(_), Some((wi, old))) => {
                    let peek = matches!(place, terminals::Place::Peek(_));
                    self.stand_in(wi, old, new, peek || matches!(place, terminals::Place::Into(_)));
                    self.peeked(old, new, peek);
                }
                (terminals::Place::Split(_, dir, before), Some((wi, near))) => {
                    self.split_from.insert(new, near);
                    let ws = &mut self.workspaces[wi];
                    ws.zoom = None;
                    ws.root.split_beside(near, new, dir, before);
                    ws.focus = new;
                }
                // Beside the pane you are in (or where that pane was gone).
                _ => {
                    let at = self.ws().focus;
                    self.split_from.insert(new, at);
                    let ws = self.ws_mut();
                    ws.zoom = None;
                    ws.root.split(at, new, Dir::Across);
                    ws.focus = new;
                }
            }
        } else {
            let before = self.workspaces.len();
            self.add_workspace(&spec);
            if self.workspaces.len() > before {
                self.go_to(before);
                // A closed one brought back (Ctrl Shift T): in the place it
                // had among the tabs, as Chrome brings a tab back.
                if let Some((id, at)) = self.reopen_at.take() {
                    if self.workspaces.last().is_some_and(|w| w.id == id) && at < before {
                        let ws = self.workspaces.remove(before);
                        self.workspaces.insert(at, ws);
                        self.current = at;
                        self.side_dirty = true;
                    }
                }
            }
        }
        self.replay_held();
        self.listed_at = Instant::now() - Duration::from_secs(60);
        self.unsaved = true;
        self.changed();
    }
}

impl App {
    /// Pane `old` (in workspace `wi`) showing terminal `new` instead, the
    /// one it showed running on: kept under the new one when `keep`, to
    /// come back to; coming back to one, it is taken off.
    pub(super) fn stand_in(&mut self, wi: usize, old: PaneId, new: PaneId, keep: bool) {
        crate::debuglog::log(format!("workspace {}: pane {old:x} is {new:x} now{}", self.workspaces.get(wi).map_or("?", |w| w.name.as_str()), if keep { ", the one before kept under it" } else { "" }));
        // What the pane showed before, kept under the new one (most
        // recent last, each once); coming back, taken off.
        let mut under = self.under.remove(&old).unwrap_or_default();
        let (nk, ns) = crate::mux::split_id(new);
        under.retain(|t| *t != (nk, ns));
        if keep {
            let was = crate::mux::split_id(old);
            under.retain(|t| *t != was);
            under.push(was);
        }
        self.under.insert(new, under);
        // The same pane still, as a split remembers it.
        if let Some(from) = self.split_from.remove(&old) {
            self.split_from.insert(new, from);
        }
        self.split_from.values_mut().filter(|v| **v == old).for_each(|v| *v = new);
        let ws = &mut self.workspaces[wi];
        ws.root.replace(old, new);
        if ws.focus == old {
            ws.focus = new;
        }
        if ws.zoom == Some(old) {
            ws.zoom = Some(new);
        }
        // Listed as running on at once, and where it stood noted,
        // for a step already on its way to this pane.
        if self.views(old).len() == 1 && !self.panes.get(&old).is_some_and(|p| p.pty.end) {
            self.list_free(old);
        }
        // An id back in use is no longer a pane that was replaced.
        self.replaced.retain(|(o, _)| *o != new && *o != old);
        self.replaced.push((old, new));
        if self.replaced.len() > 32 {
            self.replaced.remove(0);
        }
        self.let_go(old);
        // Put there by hand, it is gone to; come back by itself (its pane's
        // terminal exited), the workspace you are in stays.
        if keep && wi != self.current {
            self.go_to(wi);
        }
    }
}

/// A program's title less the status symbols it leads with: Claude Code
/// turns a spinner there (◐ ◓ ◑ ◒) while it works and puts ✳ when it is
/// done, and a caption that turns is only distracting. Geometric shapes,
/// dingbats, miscellaneous symbols, braille spinners and stars are dropped
/// with the spaces after them; ordinary titles ("~/scripts") are left.
fn plain_title(title: &str) -> &str {
    let symbol = |c: char| matches!(c as u32, 0x2022 | 0x2026 | 0x22C6 | 0x25A0..=0x25FF | 0x2600..=0x27BF | 0x2800..=0x28FF | 0x2B00..=0x2BFF | 0x1F300..=0x1FAFF) || c == '*';
    let rest = title.trim_start_matches(|c: char| symbol(c) || c == '\u{FE0F}' || c.is_whitespace());
    if rest.is_empty() { title } else { rest }
}

#[cfg(test)]
mod plain_title_tests {
    use super::plain_title;

    #[test]
    fn drops_leading_status_symbols() {
        assert_eq!(plain_title("◐ woodwind > jot"), "woodwind > jot");
        assert_eq!(plain_title("✳ Claude Code"), "Claude Code");
        assert_eq!(plain_title("⠋ building"), "building");
        assert_eq!(plain_title("~/scripts/jot"), "~/scripts/jot");
        assert_eq!(plain_title("vim"), "vim");
        assert_eq!(plain_title("✳"), "✳");
    }
}

/// `n` more windows, each a jot of its own (started with --restored, so
/// that it opens no more), taking up the workspaces of a window that quit.
fn open_more_windows(n: u32) {
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("jot"));
    for _ in 0..n {
        open_detached(&exe, &["--restored".as_ref()]);
    }
}

/// `exe` run with `args`, apart from this jot: in a session of its own, so
/// that it outlives it.
pub(super) fn open_detached(exe: &std::path::Path, args: &[&std::ffi::OsStr]) {
    use std::os::unix::process::CommandExt;
    #[cfg(target_arch = "wasm32")]
    if std::env::current_exe().is_ok_and(|e| e == exe) && web::open(args) {
        return;
    }
    let quiet = || std::process::Stdio::null();
    let started = unsafe {
        std::process::Command::new(exe)
            .args(args)
            .stdin(quiet())
            .stdout(quiet())
            .stderr(quiet())
            .pre_exec(|| {
                libc::setsid();
                Ok(())
            })
            .spawn()
    };
    if let Err(e) = started {
        eprintln!("jot: could not open another window: {e}");
    }
}

/// A new workspace's name in the session that will share it: random, so
/// that windows making theirs at once do not choose the same.
fn new_ws_id() -> u64 {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64);
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut x = t ^ ((std::process::id() as u64) << 40) ^ n.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    // splitmix64, enough to spread the clock's low bits.
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    (x ^ (x >> 31)) | 1
}

/// How long after a change the window says its workspaces to its session:
/// soon, as other windows that share them follow, but not on every key.
const SAVE_AFTER: Duration = Duration::from_millis(250);

impl App {
    /// A pane here, its terminal as machine `k`'s session gives it (reached
    /// again, or one it waited for): drawn anew from what it printed, its
    /// queue, its /tee, its size told again. Given back when no pane here
    /// shows it.
    fn refill(&mut self, k: usize, h: crate::mux::Held) -> Result<(), crate::mux::Held> {
        let id = crate::mux::app_id(k, h.pane);
        let (cw, ch) = self.pane_cell(id);
        let (scrollback, ..) = (self.config.scrollback,);
        let Some(p) = self.panes.get_mut(&id) else { return Err(h) };
        // Its size here told again: a session reached again (restarted, or
        // the connection back) knows none of this window's, and typed into
        // here, it would keep another window's.
        p.pty.resize(p.want.0, p.want.1, ((p.want.0 as i32 * cw) as u32, (p.want.1 as i32 * ch) as u32));
        if h.pid > 0 {
            p.pty.pid = h.pid;
        }
        p.term = Terminal::new(p.cols, p.rows, scrollback, p.theme, reply_to(&p.pty.mux, h.pane, p.pty.speaks.clone()));
        p.shell = commands::Shell::default();
        p.shell.queue = h.queue.items.clone();
        p.shell.paused = h.queue.paused;
        p.shell.after = h.queue.after.iter().map(|(t, c)| (crate::mux::app_id(k, *t), c.clone())).collect();
        p.shell.synced = h.queue;
        p.tee = h.tee.map(|t| watch::Tee { path: PathBuf::from(t.path), lines: t.lines as usize, armed: t.armed });
        p.pty.raw = false;
        p.lines.clear();
        p.has_images = false;
        p.full = true;
        self.replays.push((id, h.log));
        Ok(())
    }
}

/// The line put under a pane's scrollback from before a restart (here and
/// by the session at boot): a pane with it has a past.
const KEPT: &[u8] = "── kept from the last run".as_bytes();
