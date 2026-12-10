//! Clipboard history (the "jot: clipboard history" canvas): everything jot
//! puts on the clipboard (a click on a link or a token, a selection's copy
//! button, Ctrl Shift C, a colour's card) kept, newest first, across
//! restarts: 500 at most, 30 days, pinned ones always. Ctrl Shift H (or
//! Clipboard history in the palette) opens it over the window, as Go to
//! anything is: a search, the rows grouped by date, session or kind, the
//! one under the pointer (or the arrows) shown whole on the right, the
//! first lines of a long one with the rest folded.
//!
//! A row's copy button, or Enter, copies it again (it comes to the top);
//! Shift Enter pastes it into the pane. Rows picked with their boxes (or
//! Shift and the arrows) are copied as one, joined as the chips say: new
//! lines, commas, comma and space, spaces, tabs, a JSON array, a Markdown
//! list. A row of many lines can be joined so too. Picked rows (or the one
//! shown) saved as a set (Ctrl S, a name) sit under Saved at the top, with
//! the join they were saved with: a click copies the whole set that way.

use super::*;
use crate::canvas::icons;
use crate::field::{Outcome, TextField};
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

/// How many are kept, and for how long (pinned ones always).
const KEEP_MAX: usize = 500;
const KEEP_SECS: u64 = 30 * 24 * 3600;
/// How many lines of a long one its preview shows before folding the rest.
const PREVIEW_LINES: usize = 14;

#[derive(Clone, Serialize, Deserialize)]
pub struct Clip {
    pub text: String,
    /// When it was copied, seconds since 1970.
    pub at: u64,
    /// The pane it came from (its caption).
    #[serde(default)]
    pub from: String,
    #[serde(default)]
    pub pinned: bool,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct ClipSet {
    pub name: String,
    pub items: Vec<String>,
    #[serde(default)]
    pub join: Join,
}

/// How several are copied as one.
#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Default, Debug)]
pub enum Join {
    #[default]
    Lines,
    Commas,
    CommaSpace,
    Spaces,
    Tabs,
    Json,
    Markdown,
}

impl Join {
    pub const ALL: [Join; 7] = [Join::Lines, Join::Commas, Join::CommaSpace, Join::Spaces, Join::Tabs, Join::Json, Join::Markdown];

    pub fn name(self) -> &'static str {
        match self {
            Join::Lines => "New lines",
            Join::Commas => "Commas",
            Join::CommaSpace => "Comma + space",
            Join::Spaces => "Spaces",
            Join::Tabs => "Tabs",
            Join::Json => "JSON array",
            Join::Markdown => "Markdown list",
        }
    }

    pub fn join(self, items: &[String]) -> String {
        match self {
            Join::Lines => items.join("\n"),
            Join::Commas => items.join(","),
            Join::CommaSpace => items.join(", "),
            Join::Spaces => items.join(" "),
            Join::Tabs => items.join("\t"),
            Join::Json => format!("[{}]", items.iter().map(|s| format!("{s:?}")).collect::<Vec<_>>().join(", ")),
            Join::Markdown => items.iter().map(|s| format!("- {s}")).collect::<Vec<_>>().join("\n"),
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
pub struct Store {
    #[serde(default)]
    pub sets: Vec<ClipSet>,
    #[serde(default)]
    pub clips: Vec<Clip>,
}

fn store_path() -> std::path::PathBuf {
    persist::state_dir().join("clipboard.toml")
}

impl Store {
    pub fn load() -> Store {
        std::fs::read_to_string(store_path()).ok().and_then(|t| toml::from_str(&t).ok()).unwrap_or_default()
    }

    fn save(&self) {
        let _ = std::fs::create_dir_all(persist::state_dir());
        if let Ok(text) = toml::to_string(self) {
            let tmp = store_path().with_extension("toml.new");
            if std::fs::write(&tmp, text).is_ok() {
                let _ = std::fs::rename(&tmp, store_path());
            }
        }
    }

    /// `text` copied now from `from`: at the top (the same text copied
    /// before moved up, pinned still if it was), the old ones pruned.
    fn record(&mut self, text: String, from: String, now: u64) {
        if text.trim().is_empty() {
            return;
        }
        let pinned = self.clips.iter().any(|c| c.text == text && c.pinned);
        self.clips.retain(|c| c.text != text);
        self.clips.insert(0, Clip { text, at: now, from, pinned });
        let mut kept = 0;
        self.clips.retain(|c| {
            let keep = c.pinned || (kept < KEEP_MAX && now.saturating_sub(c.at) < KEEP_SECS);
            if keep && !c.pinned {
                kept += 1;
            }
            keep
        });
    }
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// A time as it is said locally: (the day, as a number to tell days apart;
/// "Dec 05"; "22:45").
fn local(at: u64) -> (i64, String, String) {
    let t = at as libc::time_t;
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        let fmt = |f: &std::ffi::CStr| {
            let mut buf = [0u8; 32];
            let n = libc::strftime(buf.as_mut_ptr() as *mut libc::c_char, buf.len(), f.as_ptr(), &tm);
            String::from_utf8_lossy(&buf[..n]).into_owned()
        };
        ((tm.tm_year as i64) * 400 + tm.tm_yday as i64, fmt(c"%b %d"), fmt(c"%H:%M"))
    }
}

/// How long ago, as a row says it: "now", "3 min", "2 h", else the time of
/// day (yesterday and before: their day heads say which).
fn ago(at: u64, now: u64) -> String {
    let s = now.saturating_sub(at);
    if s < 60 {
        "now".into()
    } else if s < 3600 {
        format!("{} min", s / 60)
    } else if s < 6 * 3600 {
        format!("{} h", s / 3600)
    } else {
        local(at).2
    }
}

/// What a clip is, by what jot finds it to be: its group's name under Kind,
/// and its colour when it is one.
fn kind_of(text: &str) -> (&'static str, Option<u32>) {
    let t = text.trim();
    if t.contains('\n') || t.is_empty() {
        return ("Text", None);
    }
    let chars: Vec<char> = t.chars().collect();
    let whole = |s: usize, e: usize| s == 0 && e == chars.len();
    if super::links::urls(&chars).iter().any(|(s, e)| whole(*s, *e)) || super::links::hosts(&chars).iter().any(|(s, e, _)| whole(*s, *e)) {
        return ("Links", None);
    }
    if t.starts_with('/') || t.starts_with("~/") || t.starts_with("./") {
        return ("Paths", None);
    }
    if let Some((_, _, k)) = super::links::tokens(&chars).into_iter().find(|(s, e, _)| whole(*s, *e)) {
        use super::links::Token;
        return match k {
            Token::Color => ("Colours", super::links::color_of(t).map(|(c, _)| c)),
            Token::Hash => ("Hashes", None),
            Token::Size | Token::Duration | Token::Time => ("Sizes and times", None),
            _ => ("Text", None),
        };
    }
    ("Text", None)
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Group {
    Date,
    Session,
    Kind,
}

impl Group {
    const ALL: [Group; 3] = [Group::Date, Group::Session, Group::Kind];
    fn name(self) -> &'static str {
        match self {
            Group::Date => "Date",
            Group::Session => "Session",
            Group::Kind => "Kind",
        }
    }
}

/// What a click in the panel is on.
#[derive(Clone, PartialEq, Debug)]
pub enum Hit {
    /// A row (its place in the rows), its copy button, its box.
    Row(usize),
    Copy(usize),
    Pick(usize),
    Group(Group),
    Join(Join),
    /// The preview's buttons.
    CopyShown,
    Paste,
    Pin,
    Save,
    Delete,
    More,
    Panel,
}

/// A row as the panel lists it.
#[derive(Clone)]
enum Item {
    Head(String, usize),
    Set(usize),
    Clip(usize),
}

pub struct Panel {
    pub field: TextField,
    pub group: Group,
    /// The row shown on the right (its place among the rows).
    pub hover: Option<usize>,
    /// Rows picked to copy as one: their texts, in the order copied.
    pub picked: Vec<String>,
    pub join: Join,
    /// The list scrolled this far, in pixels.
    pub scroll: i32,
    pub hits: Vec<(Rect, Hit)>,
    pub rect: Rect,
    /// A set being named (Ctrl S), and a long one shown whole.
    pub naming: Option<TextField>,
    pub whole: bool,
}

impl App {
    /// Something put on the clipboard: kept in the history.
    pub(super) fn clip_record(&mut self, text: &str) {
        let from = self.focused().and_then(|f| self.panes.get(&f)).map(|p| p.caption.clone()).unwrap_or_default();
        let store = self.clips.get_or_insert_with(Store::load);
        store.record(text.to_string(), from, now_secs());
        store.save();
    }

    /// The history opened (or shut, when it is open).
    pub(super) fn toggle_clips(&mut self) {
        if self.clips_panel.take().is_some() {
            self.full = true;
            return self.redraw();
        }
        self.menu = None;
        self.palette = None;
        self.clips.get_or_insert_with(Store::load);
        self.clips_panel = Some(Panel { field: TextField::default(), group: Group::Date, hover: None, picked: Vec::new(), join: Join::Lines, scroll: 0, hits: Vec::new(), rect: Rect::default(), naming: None, whole: false });
        let first = self.clip_items().iter().position(|i| !matches!(i, Item::Head(..)));
        if let Some(p) = self.clips_panel.as_mut() {
            p.hover = first;
        }
        self.full = true;
        self.redraw();
    }

    pub(super) fn close_clips(&mut self) {
        if self.clips_panel.take().is_some() {
            self.full = true;
            self.redraw();
        }
    }

    /// The rows: Saved sets, Pinned, then the rest grouped; those the
    /// search finds.
    fn clip_items(&self) -> Vec<Item> {
        let (Some(store), Some(panel)) = (self.clips.as_ref(), self.clips_panel.as_ref()) else { return Vec::new() };
        let q = panel.field.string().to_lowercase();
        let found = |t: &str| q.is_empty() || t.to_lowercase().contains(&q);
        let mut out = Vec::new();
        let sets: Vec<usize> = (0..store.sets.len()).filter(|&i| found(&store.sets[i].name) || store.sets[i].items.iter().any(|t| found(t))).collect();
        if !sets.is_empty() {
            out.push(Item::Head("Saved".into(), sets.len()));
            out.extend(sets.into_iter().map(Item::Set));
        }
        let clips: Vec<usize> = (0..store.clips.len()).filter(|&i| found(&store.clips[i].text) || found(&store.clips[i].from)).collect();
        let pinned: Vec<usize> = clips.iter().copied().filter(|&i| store.clips[i].pinned).collect();
        if !pinned.is_empty() {
            out.push(Item::Head("Pinned".into(), pinned.len()));
            out.extend(pinned.iter().map(|&i| Item::Clip(i)));
        }
        let rest: Vec<usize> = clips.into_iter().filter(|&i| !store.clips[i].pinned).collect();
        let now = now_secs();
        let today = local(now).0;
        let key = |i: usize| -> String {
            let c = &store.clips[i];
            match panel.group {
                Group::Date => {
                    let (day, date, _) = local(c.at);
                    if day == today {
                        "Today".into()
                    } else if day == today - 1 {
                        "Yesterday".into()
                    } else {
                        date
                    }
                }
                Group::Session => if c.from.is_empty() { "Other".into() } else { c.from.clone() },
                Group::Kind => kind_of(&c.text).0.into(),
            }
        };
        // Groups in the order their newest was copied.
        let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
        for i in rest {
            let k = key(i);
            match groups.iter_mut().find(|(g, _)| *g == k) {
                Some((_, v)) => v.push(i),
                None => groups.push((k, vec![i])),
            }
        }
        for (name, members) in groups {
            out.push(Item::Head(name, members.len()));
            out.extend(members.into_iter().map(Item::Clip));
        }
        out
    }

    /// What copying the row shown (or the picked ones) gives.
    fn clip_text_shown(&self) -> Option<String> {
        let store = self.clips.as_ref()?;
        let panel = self.clips_panel.as_ref()?;
        if panel.picked.len() >= 2 {
            return Some(panel.join.join(&panel.picked));
        }
        let items = self.clip_items();
        match items.get(panel.hover?)? {
            Item::Set(s) => store.sets.get(*s).map(|set| set.join.join(&set.items)),
            Item::Clip(i) => {
                let text = &store.clips.get(*i)?.text;
                // A row of many lines joined as the chips say ("As is" is
                // new lines: the text itself).
                if panel.join != Join::Lines && text.contains('\n') {
                    let lines: Vec<String> = text.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect();
                    Some(panel.join.join(&lines))
                } else {
                    Some(text.clone())
                }
            }
            Item::Head(..) => None,
        }
    }

    /// The row shown (or the picked ones) copied: on the clipboard (at the
    /// history's top), the panel shut, "Copied" a moment.
    fn clip_copy(&mut self, paste: bool) {
        let Some(text) = self.clip_text_shown() else { return };
        self.close_clips();
        self.clip_set(text, false);
        if paste {
            self.paste(false);
        } else {
            self.copied_flash = Some((self.pointer, Instant::now()));
        }
        self.full = true;
        self.redraw();
    }

    /// One row copied (its copy button): the panel shut.
    fn clip_copy_row(&mut self, row: usize) {
        if let Some(p) = self.clips_panel.as_mut() {
            p.hover = Some(row);
            p.picked.clear();
        }
        self.clip_copy(false);
    }

    fn clip_toggle_pick(&mut self, row: usize) {
        let items = self.clip_items();
        let Some(store) = self.clips.as_ref() else { return };
        let text = match items.get(row) {
            Some(Item::Clip(i)) => store.clips[*i].text.clone(),
            _ => return,
        };
        if let Some(p) = self.clips_panel.as_mut() {
            match p.picked.iter().position(|t| *t == text) {
                Some(k) => {
                    p.picked.remove(k);
                }
                None => {
                    p.picked.push(text);
                    // In the order they were copied, oldest first.
                    let order = |t: &String| store.clips.iter().position(|c| c.text == *t).unwrap_or(0);
                    p.picked.sort_by_key(|t| std::cmp::Reverse(order(t)));
                }
            }
            p.hover = Some(row);
        }
        self.redraw();
    }

    fn clip_pin(&mut self) {
        let items = self.clip_items();
        let Some(row) = self.clips_panel.as_ref().and_then(|p| p.hover) else { return };
        if let (Some(Item::Clip(i)), Some(store)) = (items.get(row), self.clips.as_mut()) {
            store.clips[*i].pinned = !store.clips[*i].pinned;
            store.save();
        }
        self.redraw();
    }

    fn clip_delete(&mut self) {
        let items = self.clip_items();
        let Some(row) = self.clips_panel.as_ref().and_then(|p| p.hover) else { return };
        if let Some(store) = self.clips.as_mut() {
            match items.get(row) {
                Some(Item::Clip(i)) => {
                    store.clips.remove(*i);
                }
                Some(Item::Set(s)) => {
                    store.sets.remove(*s);
                }
                _ => return,
            }
            store.save();
        }
        let n = self.clip_items().len();
        if let Some(p) = self.clips_panel.as_mut() {
            p.hover = p.hover.map(|h| h.min(n.saturating_sub(1)));
        }
        self.redraw();
    }

    /// The picked rows (or the one shown) saved as a set, named.
    fn clip_save(&mut self, name: String) {
        let items = self.clip_items();
        let Some(panel) = self.clips_panel.as_ref() else { return };
        let Some(store) = self.clips.as_ref() else { return };
        let texts: Vec<String> = if !panel.picked.is_empty() {
            panel.picked.clone()
        } else {
            match panel.hover.and_then(|h| items.get(h)) {
                Some(Item::Clip(i)) => vec![store.clips[*i].text.clone()],
                _ => return,
            }
        };
        let join = panel.join;
        let name = if name.trim().is_empty() { format!("Set {}", store.sets.len() + 1) } else { name.trim().to_string() };
        if let Some(store) = self.clips.as_mut() {
            store.sets.insert(0, ClipSet { name, items: texts, join });
            store.save();
        }
        if let Some(p) = self.clips_panel.as_mut() {
            p.naming = None;
            p.picked.clear();
            p.hover = Some(1);
        }
        self.redraw();
    }

    /// A key while the history is up; true when it was the panel's.
    pub(super) fn clips_key(&mut self, event: &winit::event::KeyEvent) -> bool {
        let PhysicalKey::Code(code) = event.physical_key else { return false };
        let (ctrl, shift) = (self.mods.control_key(), self.mods.shift_key());
        // Naming a set: its field has the keys; Enter saves, Esc leaves it.
        if let Some(mut f) = self.clips_panel.as_mut().and_then(|p| p.naming.take()) {
            match code {
                KeyCode::Escape => {}
                KeyCode::Enter | KeyCode::NumpadEnter => {
                    self.clip_save(f.string());
                    return true;
                }
                _ => {
                    let mods = self.mods;
                    let mut get = || None;
                    let mut set = |_: String| {};
                    f.key(code, mods, event.text.as_deref(), &mut get, &mut set);
                    if let Some(p) = self.clips_panel.as_mut() {
                        p.naming = Some(f);
                    }
                }
            }
            self.redraw();
            return true;
        }
        let items = self.clip_items();
        let rows: Vec<usize> = (0..items.len()).filter(|&i| !matches!(items[i], Item::Head(..))).collect();
        match code {
            KeyCode::Escape => {
                let had = self.clips_panel.as_ref().is_some_and(|p| !p.picked.is_empty());
                if had {
                    if let Some(p) = self.clips_panel.as_mut() {
                        p.picked.clear();
                    }
                    self.redraw();
                } else {
                    self.close_clips();
                }
            }
            KeyCode::ArrowDown | KeyCode::ArrowUp if !rows.is_empty() => {
                let now = self.clips_panel.as_ref().and_then(|p| p.hover).and_then(|h| rows.iter().position(|r| *r == h));
                let at = match (now, code) {
                    (None, _) => 0,
                    (Some(k), KeyCode::ArrowDown) => (k + 1).min(rows.len() - 1),
                    (Some(k), _) => k.saturating_sub(1),
                };
                if shift {
                    if let Some(k) = now {
                        if !self.clips_panel.as_ref().is_some_and(|p| p.picked.is_empty()) || true {
                            self.clip_toggle_pick(rows[k]);
                        }
                    }
                }
                if let Some(p) = self.clips_panel.as_mut() {
                    p.hover = Some(rows[at]);
                    p.whole = false;
                }
                self.clip_scroll_to(rows[at]);
                self.redraw();
            }
            KeyCode::Enter | KeyCode::NumpadEnter => self.clip_copy(shift),
            KeyCode::Tab => {
                if let Some(p) = self.clips_panel.as_mut() {
                    let i = Group::ALL.iter().position(|g| *g == p.group).unwrap_or(0);
                    p.group = Group::ALL[(i + 1) % Group::ALL.len()];
                    p.scroll = 0;
                }
                self.redraw();
            }
            KeyCode::KeyS if ctrl => {
                if let Some(p) = self.clips_panel.as_mut() {
                    p.naming = Some(TextField::default());
                }
                self.redraw();
            }
            KeyCode::KeyP if ctrl => self.clip_pin(),
            _ => {
                let mods = self.mods;
                let Some(p) = self.clips_panel.as_mut() else { return true };
                let mut get = || None;
                let mut set = |_: String| {};
                if p.field.key(code, mods, event.text.as_deref(), &mut get, &mut set) == Outcome::Changed {
                    p.scroll = 0;
                    let first = self.clip_items().iter().position(|i| !matches!(i, Item::Head(..)));
                    if let Some(p) = self.clips_panel.as_mut() {
                        p.hover = first;
                    }
                }
                self.redraw();
            }
        }
        true
    }

    /// The list scrolled so row `row` is in view.
    fn clip_scroll_to(&mut self, row: usize) {
        let (rh, hh) = self.clip_row_heights();
        let items = self.clip_items();
        let top: i32 = items.iter().take(row).map(|i| if matches!(i, Item::Head(..)) { hh } else { rh }).sum();
        let view = self.clips_panel.as_ref().map_or(0, |p| p.rect.h) - self.px(110.0);
        if let Some(p) = self.clips_panel.as_mut() {
            if top < p.scroll {
                p.scroll = top;
            } else if top + rh > p.scroll + view {
                p.scroll = top + rh - view;
            }
        }
    }

    fn clip_row_heights(&self) -> (i32, i32) {
        (self.fonts.ui.height + self.px(14.0), self.fonts.small.height + self.px(16.0))
    }

    /// The wheel over the panel: its list scrolled.
    pub(super) fn clips_wheel(&mut self, lines: isize) {
        let (rh, hh) = self.clip_row_heights();
        let items = self.clip_items();
        let total: i32 = items.iter().map(|i| if matches!(i, Item::Head(..)) { hh } else { rh }).sum();
        let head = self.px(110.0);
        if let Some(p) = self.clips_panel.as_mut() {
            let view = p.rect.h - head;
            p.scroll = (p.scroll + lines as i32 * rh).clamp(0, (total - view).max(0));
        }
        self.redraw();
    }

    fn clip_hit(&self, x: i32, y: i32) -> Option<Hit> {
        let p = self.clips_panel.as_ref()?;
        let at: Vec<&Hit> = p.hits.iter().filter(|(r, _)| r.contains(x, y)).map(|(_, h)| h).collect();
        // A row's buttons before the row; anything before the panel.
        at.iter().find(|h| !matches!(h, Hit::Row(_) | Hit::Panel)).or(at.iter().find(|h| matches!(h, Hit::Row(_)))).or(at.first()).map(|h| (*h).clone())
    }

    pub(super) fn clips_hover(&mut self, x: i32, y: i32) {
        let hit = self.clip_hit(x, y);
        if let (Some(Hit::Row(r) | Hit::Copy(r) | Hit::Pick(r)), Some(p)) = (&hit, self.clips_panel.as_mut()) {
            if p.hover != Some(*r) {
                p.hover = Some(*r);
                p.whole = false;
            }
        }
        if let Some(w) = &self.window {
            w.set_cursor(if matches!(hit, None | Some(Hit::Panel)) { CursorIcon::Default } else { CursorIcon::Pointer });
        }
        self.redraw();
    }

    /// A click while the history is up: what it is on done; outside it,
    /// the panel shut.
    pub(super) fn clips_click(&mut self) {
        let (x, y) = self.pointer;
        let Some(hit) = self.clip_hit(x, y) else { return self.close_clips() };
        let items = self.clip_items();
        match hit {
            Hit::Row(r) => {
                // A set: copied as it was saved; a row: shown.
                if matches!(items.get(r), Some(Item::Set(_))) {
                    if let Some(p) = self.clips_panel.as_mut() {
                        p.hover = Some(r);
                        p.picked.clear();
                    }
                    return self.clip_copy(false);
                }
                if let Some(p) = self.clips_panel.as_mut() {
                    p.hover = Some(r);
                }
            }
            Hit::Copy(r) => return self.clip_copy_row(r),
            Hit::Pick(r) => self.clip_toggle_pick(r),
            Hit::Group(g) => {
                if let Some(p) = self.clips_panel.as_mut() {
                    p.group = g;
                    p.scroll = 0;
                }
            }
            Hit::Join(j) => {
                if let Some(p) = self.clips_panel.as_mut() {
                    p.join = j;
                }
                // A set shown: its join changed and kept.
                if let (Some(Item::Set(s)), Some(store)) = (self.clips_panel.as_ref().and_then(|p| p.hover).and_then(|h| items.get(h)), self.clips.as_mut()) {
                    store.sets[*s].join = j;
                    store.save();
                }
            }
            Hit::CopyShown => return self.clip_copy(false),
            Hit::Paste => return self.clip_copy(true),
            Hit::Pin => self.clip_pin(),
            Hit::Save => {
                if let Some(p) = self.clips_panel.as_mut() {
                    p.naming = Some(TextField::default());
                }
            }
            Hit::Delete => self.clip_delete(),
            Hit::More => {
                if let Some(p) = self.clips_panel.as_mut() {
                    p.whole = true;
                }
            }
            Hit::Panel => {}
        }
        self.redraw();
    }

    /// The history, over everything but the tooltip, each frame it is up.
    pub(super) fn draw_clips(&mut self) {
        if self.clips_panel.is_none() {
            return;
        }
        let items = self.clip_items();
        let c = self.cur_theme.chrome();
        let scale = self.scale;
        let px = move |v: f32| (v * scale).round() as i32;
        let (uh, sh, mh) = (self.fonts.ui.height, self.fonts.small.height, self.fonts.mono.height);
        let (rh, hh) = self.clip_row_heights();
        let w = px(1000.0).min(self.canvas.width - px(32.0));
        let h = px(620.0).min(self.canvas.height - px(48.0));
        let r = Rect { x: (self.canvas.width - w) / 2, y: px(56.0).min((self.canvas.height - h) / 2).max(px(8.0)), w, h };
        let s = px(24.0);
        let area = Rect { x: r.x - s, y: r.y - s, w: r.w + 2 * s, h: r.h + 2 * s };
        self.float_save(area);
        self.canvas.panel(r, px(12.0), c.panel, c.edge);
        let mut hits: Vec<(Rect, Hit)> = vec![(r, Hit::Panel)];
        let (pt_x, pt_y) = self.pointer;
        let Some(panel) = self.clips_panel.as_ref() else { return };
        let (hover, picked, join, scroll, whole, group) = (panel.hover, panel.picked.clone(), panel.join, panel.scroll, panel.whole, panel.group);
        let field = panel.field.clone();
        let naming = panel.naming.clone();
        let now = now_secs();

        // The head: the search, then Date · Session · Kind.
        let head_h = px(52.0);
        let pad = px(12.0);
        let mut gx = r.x + r.w - pad;
        let seg_h = px(28.0);
        let gy = r.y + (head_h - seg_h) / 2;
        let mut seg = Vec::new();
        for g in Group::ALL.iter().rev() {
            let gw = self.fonts.small.width(g.name()) + px(20.0);
            gx -= gw;
            seg.push((Rect { x: gx, y: gy, w: gw, h: seg_h }, *g));
        }
        let seg_box = Rect { x: gx - px(3.0), y: gy - px(3.0), w: r.x + r.w - pad - gx + px(6.0), h: seg_h + px(6.0) };
        self.canvas.round_fill(seg_box, px(8.0), mix(c.panel, 0x000000, 60), 255);
        for (gr, g) in seg {
            if g == group {
                self.canvas.round_fill(gr, px(6.0), mix(c.panel, c.text, 26), 255);
            }
            self.canvas.text(&mut self.fonts.small, g.name(), (gr.x + px(10.0)) as f32, gr.y + (seg_h - sh) / 2, if g == group { c.text } else { c.dim }, r);
            hits.push((gr, Hit::Group(g)));
        }
        let sf = Rect { x: r.x + pad, y: gy - px(3.0), w: seg_box.x - px(10.0) - (r.x + pad), h: seg_h + px(6.0) };
        self.canvas.round_fill(sf, px(8.0), mix(c.panel, 0x000000, 60), 255);
        let ib = px(14.0);
        self.canvas.icon_in(icons::SEARCH, Rect { x: sf.x + px(10.0), y: sf.y + (sf.h - ib) / 2, w: ib, h: ib }, ib, c.faint);
        let tx = sf.x + px(10.0) + ib + px(10.0);
        if field.text.is_empty() {
            self.canvas.text(&mut self.fonts.ui, "Search the clipboard", tx as f32, sf.y + (sf.h - uh) / 2, c.faint, sf);
        }
        field.draw(&mut self.canvas, &mut self.fonts.ui, tx, sf.y + (sf.h - uh) / 2, c.text, mix(c.panel, c.text, 50), naming.is_none(), sf);
        self.canvas.fill(Rect { x: r.x, y: r.y + head_h, w: r.w, h: 1 }, c.edge);

        // The list, at its left.
        let lw = r.w * 52 / 100;
        let list = Rect { x: r.x, y: r.y + head_h + 1, w: lw, h: r.h - head_h - 1 };
        self.canvas.fill(Rect { x: r.x + lw, y: list.y, w: 1, h: list.h }, c.edge);
        let store = self.clips.take().unwrap_or_default();
        let mut y = list.y + px(4.0) - scroll;
        for (n, item) in items.iter().enumerate() {
            let ih = if matches!(item, Item::Head(..)) { hh } else { rh };
            if y + ih < list.y || y > list.y + list.h {
                y += ih;
                continue;
            }
            let row = Rect { x: list.x + px(6.0), y, w: list.w - px(12.0), h: ih };
            match item {
                Item::Head(name, count) => {
                    let ty = y + ih - sh - px(4.0);
                    let end = self.canvas.text(&mut self.fonts.small, &name.to_uppercase(), (row.x + px(8.0)) as f32, ty, c.faint, list);
                    let cs = count.to_string();
                    let cw = self.fonts.small.width(&cs);
                    self.canvas.fill(Rect { x: end + px(8.0), y: ty + sh / 2, w: (row.x + row.w - px(8.0) - cw - px(8.0) - end - px(8.0)).max(0), h: 1 }, c.edge);
                    self.canvas.text(&mut self.fonts.small, &cs, (row.x + row.w - px(8.0) - cw) as f32, ty, c.faint, list);
                }
                Item::Set(si) => {
                    let set = &store.sets[*si];
                    let on = hover == Some(n);
                    if on {
                        self.canvas.round_fill(row, px(6.0), mix(c.panel, c.text, 18), 255);
                    }
                    let meta = format!("{} · {}", set.items.len(), set.join.name().to_lowercase());
                    let mw = self.fonts.small.width(&meta);
                    self.canvas.text(&mut self.fonts.small, &meta, (row.x + row.w - px(10.0) - mw) as f32, y + (ih - sh) / 2, c.faint, list);
                    self.canvas.text_fit(&mut self.fonts.ui, &set.name, row.x + px(10.0), y + (ih - uh) / 2, (row.w - mw - px(30.0)).max(0), c.text, list);
                    hits.push((row, Hit::Row(n)));
                }
                Item::Clip(ci) => {
                    let clip = &store.clips[*ci];
                    let on = hover == Some(n);
                    let is_picked = picked.contains(&clip.text);
                    if is_picked {
                        // Ticked: the menus' soft grey, a step stronger
                        // than hover; the tick itself says it.
                        self.canvas.round_fill(row, px(6.0), mix(c.panel, c.text, if self.cur_theme.dark { 36 } else { 22 }), 255);
                    } else if on {
                        self.canvas.round_fill(row, px(6.0), mix(c.panel, c.text, 18), 255);
                    }
                    // What it is: a colour's own swatch, else a mark.
                    let (kind, color) = kind_of(&clip.text);
                    let mark = Rect { x: row.x + px(8.0), y: y + (ih - px(12.0)) / 2, w: px(12.0), h: px(12.0) };
                    match (color, kind) {
                        (Some(col), _) => self.canvas.round_fill(mark, px(3.0), col, 255),
                        (_, "Links") => self.canvas.icon_in(icons::OPEN, mark, px(12.0), c.faint),
                        (_, "Paths") => self.canvas.icon_in(icons::FILE, mark, px(12.0), c.faint),
                        (_, "Hashes") => {
                            self.canvas.text(&mut self.fonts.small, "#", (mark.x + px(2.0)) as f32, y + (ih - sh) / 2, c.faint, list);
                        }
                        _ => {
                            for k in 0..3 {
                                self.canvas.fill(Rect { x: mark.x + px(1.0), y: mark.y + px(2.0) + k * px(4.0), w: if k == 2 { px(7.0) } else { px(10.0) }, h: px(1.5).max(1) }, c.faint);
                            }
                        }
                    }
                    // At its right: its source and time; on the pointer (or
                    // picked) its copy button and its box in their place.
                    let lines = clip.text.lines().count();
                    let buttons = on || is_picked || !picked.is_empty();
                    let mut right = row.x + row.w - px(6.0);
                    if buttons {
                        let b = px(24.0);
                        let boxr = Rect { x: right - b, y: y + (ih - b) / 2, w: b, h: b };
                        let cbx = Rect { x: boxr.x + (b - px(13.0)) / 2, y: boxr.y + (b - px(13.0)) / 2, w: px(13.0), h: px(13.0) };
                        if is_picked {
                            self.canvas.round_fill(cbx, px(3.0), self.cur_accent, 255);
                            self.canvas.icon_in(icons::CHECK, cbx, px(10.0), crate::canvas::on(self.cur_accent));
                        } else {
                            self.canvas.ring(cbx, px(3.0), 1, c.dim);
                        }
                        hits.push((boxr, Hit::Pick(n)));
                        let copy = Rect { x: boxr.x - px(2.0) - b, ..boxr };
                        if copy.contains(pt_x, pt_y) {
                            self.canvas.round_fill(copy, px(5.0), mix(c.panel, c.text, 34), 255);
                        }
                        self.canvas.icon_in(icons::COPY, copy, px(13.0), c.text);
                        hits.push((copy, Hit::Copy(n)));
                        right = copy.x - px(6.0);
                    } else {
                        let meta = if clip.from.is_empty() { ago(clip.at, now) } else { format!("{} · {}", clip.from, ago(clip.at, now)) };
                        let mw = self.fonts.small.width(&meta).min(px(160.0));
                        self.canvas.text_fit(&mut self.fonts.small, &meta, right - mw, y + (ih - sh) / 2, mw, c.faint, list);
                        right -= mw + px(8.0);
                    }
                    if lines > 1 {
                        let more = format!("+{} lines", lines - 1);
                        let pw = self.fonts.small.width(&more) + px(12.0);
                        let pill = Rect { x: right - pw, y: y + (ih - sh - px(4.0)) / 2, w: pw, h: sh + px(4.0) };
                        self.canvas.round_fill(pill, px(4.0), mix(c.panel, c.text, 22), 255);
                        self.canvas.text(&mut self.fonts.small, &more, (pill.x + px(6.0)) as f32, pill.y + px(2.0), c.text, list);
                        right = pill.x - px(8.0);
                    }
                    let first = clip.text.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
                    let tx = mark.x + mark.w + px(10.0);
                    self.canvas.text_fit(&mut self.fonts.mono, first, tx, y + (ih - mh) / 2, (right - tx).max(0), if on { c.text } else { mix(c.dim, c.text, 120) }, list);
                    hits.push((row, Hit::Row(n)));
                }
            }
            y += ih;
        }
        if items.is_empty() {
            let msg = if store.clips.is_empty() { "Nothing copied yet" } else { "Nothing found" };
            self.canvas.text(&mut self.fonts.ui, msg, (list.x + px(20.0)) as f32, list.y + px(20.0), c.faint, list);
        }
        // Rows drawn past the list's foot (it scrolls): the panel's edge
        // there again.
        let foot = Rect { x: r.x + 1, y: r.y + r.h - px(8.0), w: lw - 1, h: px(7.0) };
        self.canvas.fill(foot, c.panel);

        // The preview, at its right.
        let pv = Rect { x: r.x + lw + 1, y: list.y, w: r.w - lw - 1, h: list.h };
        let shown = hover.and_then(|h| items.get(h)).cloned();
        let mut py = pv.y + px(14.0);
        let px0 = pv.x + px(16.0);
        let pw = pv.w - px(32.0);
        let several = picked.len() >= 2;
        let (title, sub, body): (String, String, Vec<String>) = if several {
            (format!("{} picked", picked.len()), "copied as one, oldest first".into(), {
                let j = join.join(&picked);
                j.lines().map(|l| l.to_string()).collect()
            })
        } else {
            match &shown {
                Some(Item::Set(si)) => {
                    let set = &store.sets[*si];
                    (set.name.clone(), format!("{} items · saved set", set.items.len()), set.join.join(&set.items).lines().map(|l| l.to_string()).collect())
                }
                Some(Item::Clip(ci)) => {
                    let clip = &store.clips[*ci];
                    let lines: Vec<String> = clip.text.lines().map(|l| l.to_string()).collect();
                    let (kind, _) = kind_of(&clip.text);
                    let size = clip.text.len();
                    let size = if size < 1024 { format!("{size} B") } else { format!("{:.1} KB", size as f64 / 1024.0) };
                    let from = if clip.from.is_empty() { String::new() } else { format!(" · from {}", clip.from) };
                    (kind.trim_end_matches('s').to_string(), format!("{} line{} · {size}{from} · {}", lines.len(), if lines.len() == 1 { "" } else { "s" }, ago(clip.at, now)), lines)
                }
                _ => (String::new(), String::new(), Vec::new()),
            }
        };
        if !title.is_empty() {
            let end = self.canvas.text(&mut self.fonts.ui, &title, px0 as f32, py, c.text, pv);
            self.canvas.text_fit(&mut self.fonts.small, &sub, end + px(10.0), py + (uh - sh) / 2, (pv.x + pv.w - px(16.0) - end - px(10.0)).max(0), c.faint, pv);
            py += uh + px(12.0);
            // Naming a set: its field, in place of the preview's head.
            if let Some(f) = &naming {
                let nf = Rect { x: px0, y: py, w: pw, h: uh + px(14.0) };
                self.canvas.round_fill(nf, px(7.0), mix(c.panel, 0x000000, 60), 255);
                self.canvas.ring(nf, px(7.0), 1, 0x3E63DD);
                if f.text.is_empty() {
                    self.canvas.text(&mut self.fonts.ui, "Name the set, Enter to save", (nf.x + px(10.0)) as f32, nf.y + px(7.0), c.faint, nf);
                }
                f.draw(&mut self.canvas, &mut self.fonts.ui, nf.x + px(10.0), nf.y + px(7.0), c.text, mix(c.panel, c.text, 50), true, nf);
                py = nf.y + nf.h + px(10.0);
            }
            // The join chips: several picked, a set, or a row of many lines.
            let multi = matches!(&shown, Some(Item::Clip(ci)) if store.clips[*ci].text.lines().count() > 1);
            let set_shown = matches!(&shown, Some(Item::Set(_)));
            if several || set_shown || multi {
                let mut cx = px0;
                let chip_h = sh + px(12.0);
                let current = match &shown {
                    Some(Item::Set(si)) if !several => store.sets[*si].join,
                    _ => join,
                };
                for j in Join::ALL {
                    let label = if multi && !several && j == Join::Lines { "As is" } else { j.name() };
                    let cw = self.fonts.small.width(label) + px(18.0);
                    if cx + cw > pv.x + pv.w - px(16.0) {
                        cx = px0;
                        py += chip_h + px(6.0);
                    }
                    let chip = Rect { x: cx, y: py, w: cw, h: chip_h };
                    if j == current {
                        self.canvas.round_fill(chip, px(6.0), mix(c.panel, c.text, 30), 255);
                    }
                    self.canvas.ring(chip, px(6.0), 1, c.edge);
                    self.canvas.text(&mut self.fonts.small, label, (chip.x + px(9.0)) as f32, chip.y + px(6.0), if j == current { c.text } else { c.dim }, pv);
                    hits.push((chip, Hit::Join(j)));
                    cx += cw + px(6.0);
                }
                py += chip_h + px(12.0);
            }
            // Its text, the first lines of a long one, the rest folded.
            let btn_h = px(30.0);
            let well = Rect { x: px0, y: py, w: pw, h: (pv.y + pv.h - px(16.0) - btn_h - px(12.0) - py).max(0) };
            self.canvas.round_fill(well, px(8.0), self.cur_theme.bg, 255);
            let row_h = mh + px(3.0);
            let fits = ((well.h - px(16.0)) / row_h).max(0) as usize;
            let shown_lines = if whole { fits } else { fits.min(PREVIEW_LINES) };
            let mut ly = well.y + px(8.0);
            for (i, line) in body.iter().take(shown_lines).enumerate() {
                let num = (i + 1).to_string();
                let numw = self.fonts.mono.width("000");
                if body.len() > 1 {
                    let nw = self.fonts.mono.width(&num);
                    self.canvas.text(&mut self.fonts.mono, &num, (well.x + px(8.0) + numw - nw) as f32, ly, c.faint, well);
                }
                let lx = if body.len() > 1 { well.x + px(8.0) + numw + px(12.0) } else { well.x + px(12.0) };
                self.canvas.text_fit(&mut self.fonts.mono, line, lx, ly, (well.x + well.w - px(10.0) - lx).max(0), c.text, well);
                ly += row_h;
            }
            if body.len() > shown_lines && shown_lines > 0 {
                let more = format!("… {} more lines", body.len() - shown_lines);
                let mw = self.fonts.small.width(&more) + px(20.0);
                let mr = Rect { x: well.x + (well.w - mw) / 2, y: well.y + well.h - px(34.0), w: mw, h: sh + px(12.0) };
                self.canvas.panel(mr, px(6.0), c.panel, c.edge);
                self.canvas.text(&mut self.fonts.small, &more, (mr.x + px(10.0)) as f32, mr.y + px(6.0), c.text, well);
                if !whole {
                    hits.push((mr, Hit::More));
                }
            }
            // Its buttons.
            let by = pv.y + pv.h - px(14.0) - btn_h;
            let mut bx = px0;
            let button = |app: &mut App, label: &str, key: &str, primary: bool, hit: Hit, hits: &mut Vec<(Rect, Hit)>, at: &mut i32, right: bool| {
                let kw = if key.is_empty() { 0 } else { app.fonts.small.width(key) + px(8.0) };
                let bw = app.fonts.small.width(label) + kw + px(20.0);
                let x = if right { *at - bw } else { *at };
                let br = Rect { x, y: by, w: bw, h: btn_h };
                let lit = br.contains(pt_x, pt_y);
                if primary {
                    app.canvas.round_fill(br, px(7.0), if lit { mix(0x3E63DD, 0xFFFFFF, 30) } else { 0x3E63DD }, 255);
                } else {
                    if lit {
                        app.canvas.round_fill(br, px(7.0), mix(c.panel, c.text, 20), 255);
                    }
                    app.canvas.ring(br, px(7.0), 1, c.edge);
                }
                let end = app.canvas.text(&mut app.fonts.small, label, (br.x + px(10.0)) as f32, br.y + (btn_h - sh) / 2, if primary { 0xFFFFFF } else { c.text }, br);
                if !key.is_empty() {
                    app.canvas.text(&mut app.fonts.small, key, (end + px(8.0)) as f32, br.y + (btn_h - sh) / 2, if primary { 0xC8D3F5 } else { c.faint }, br);
                }
                hits.push((br, hit));
                *at = if right { x - px(6.0) } else { x + bw + px(6.0) };
            };
            let copy_label = if several { format!("Copy {}", picked.len()) } else if set_shown { "Copy set".to_string() } else { "Copy".to_string() };
            button(self, &copy_label, "Enter", true, Hit::CopyShown, &mut hits, &mut bx, false);
            button(self, "Paste", "Shift Enter", false, Hit::Paste, &mut hits, &mut bx, false);
            let mut rx = pv.x + pv.w - px(16.0);
            button(self, "Delete", "", false, Hit::Delete, &mut hits, &mut rx, true);
            if !set_shown {
                button(self, "Save as set", "Ctrl S", false, Hit::Save, &mut hits, &mut rx, true);
            }
            if let Some(Item::Clip(ci)) = &shown {
                if !several {
                    let pin = if store.clips[*ci].pinned { "Unpin" } else { "Pin" };
                    button(self, pin, "", false, Hit::Pin, &mut hits, &mut rx, true);
                }
            }
        } else {
            let msg = "Copy something: it shows here";
            self.canvas.text(&mut self.fonts.ui, msg, (px0) as f32, py, c.faint, pv);
        }
        self.clips = Some(store);
        if let Some(p) = self.clips_panel.as_mut() {
            p.hits = hits;
            p.rect = r;
        }
        self.damage.push(area);
    }
}

#[cfg(test)]
mod tests {
    use super::{Join, Store};

    #[test]
    fn several_are_joined_as_asked() {
        let items: Vec<String> = ["a077468", "c421923"].iter().map(|s| s.to_string()).collect();
        assert_eq!(Join::Lines.join(&items), "a077468\nc421923");
        assert_eq!(Join::Commas.join(&items), "a077468,c421923");
        assert_eq!(Join::CommaSpace.join(&items), "a077468, c421923");
        assert_eq!(Join::Json.join(&items), "[\"a077468\", \"c421923\"]");
        assert_eq!(Join::Markdown.join(&items), "- a077468\n- c421923");
    }

    #[test]
    fn the_history_keeps_the_newest_once_and_the_pinned_always() {
        let mut s = Store::default();
        s.record("one".into(), "jot".into(), 1000);
        s.record("two".into(), "jot".into(), 2000);
        s.record("one".into(), "jot".into(), 3000);
        assert_eq!(s.clips.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(), ["one", "two"], "copied again: at the top, once");
        s.clips[1].pinned = true;
        s.record("three".into(), "jot".into(), 3000 + 31 * 24 * 3600);
        let left: Vec<&str> = s.clips.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(left, ["three", "two"], "a month on: the old one gone, the pinned one kept");
        s.record("  ".into(), "jot".into(), 0);
        assert_eq!(s.clips.len(), 2, "nothing but spaces is not kept");
    }
}
