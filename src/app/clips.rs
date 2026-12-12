//! Clipboard history (the "jot: clipboard history" canvas): everything jot
//! puts on the clipboard (a click on a link or a token, a selection's copy
//! button, Ctrl Shift C, a colour's card) kept, newest first, across
//! restarts: 500 at most, 30 days, pinned ones always. Ctrl Shift H (or
//! Clipboard history in the palette) opens it over the window, as Go to
//! anything is: a search, the rows grouped by date, session or kind, and
//! what is picked shown on the right (P2 on the "jot: clipboard history
//! redesign" canvas).
//!
//! Picking is as a file manager's: a click picks a row alone, Ctrl (or its
//! box, at the row's left) adds or takes one away, Shift picks a range,
//! Ctrl A all shown, Esc goes back to one. The list's bar does what is
//! done to those picked, one or many: Copy (Enter; a double click),
//! Paste (Shift Enter), Pin (Ctrl P), Save as set (Ctrl S), Delete (Del;
//! Ctrl Z brings them back). Several are copied as one, oldest first,
//! joined as the "Join with" menu says: new lines, commas, comma and space,
//! spaces, tabs, a JSON array, a Markdown list; a clip of many lines can be
//! joined so too. A set sits under Saved, with its join. A path to a
//! picture or a video there on disk shows it: small in its row, whole on
//! the right (a video's first frame and its length), made by jog as a
//! link's card has them. The line between the list and the preview is
//! dragged to size them (twice: back to as it starts), and kept.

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
    /// The pane it was copied in (its terminal), and that pane's
    /// workspace: the Tools' Clipboard shows a pane's own, or its
    /// workspace's.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub pane: u64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub ws: u64,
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
    /// The list's width, dragged (logical pixels); none: as it starts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub split: Option<f32>,
}

fn store_path() -> std::path::PathBuf {
    persist::state_dir().join("clipboard.toml")
}

impl Store {
    pub fn load() -> Store {
        std::fs::read_to_string(store_path()).ok().and_then(|t| toml::from_str(&t).ok()).unwrap_or_default()
    }

    pub(in crate::app) fn save(&self) {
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
    fn record(&mut self, text: String, from: String, now: u64, pane: u64, ws: u64) {
        if text.trim().is_empty() {
            return;
        }
        let pinned = self.clips.iter().any(|c| c.text == text && c.pinned);
        self.clips.retain(|c| c.text != text);
        self.clips.insert(0, Clip { text, at: now, from, pinned, pane, ws });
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
    /// A row (its place in the rows), its box.
    Row(usize),
    Pick(usize),
    Group(Group),
    /// The list's bar: its box (all shown, or none), and what it does to
    /// those picked.
    PickAll,
    CopyShown,
    Paste,
    Pin,
    Save,
    Delete,
    /// The join's menu: opened, and one of its rows.
    JoinOpen,
    Join(Join),
    More,
    /// The line between the list and the preview, dragged.
    Divider,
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
    /// The row last clicked or moved to (its place among the rows): shown
    /// when one is picked or it is a set, and where Shift picks from.
    pub cur: Option<usize>,
    /// The row under the pointer: its box shown.
    pub hover: Option<usize>,
    /// The rows picked: their texts.
    pub picked: Vec<String>,
    pub join: Join,
    pub join_open: bool,
    /// The list scrolled this far, in pixels.
    pub scroll: i32,
    pub hits: Vec<(Rect, Hit)>,
    pub rect: Rect,
    /// The list's width, logical pixels; the line between it and the
    /// preview held to drag it.
    pub split: f32,
    pub dragging: bool,
    /// A set being named (Ctrl S), and a long one shown whole.
    pub naming: Option<TextField>,
    pub whole: bool,
    /// The last click on a row, for a double click; what Delete took, for
    /// Ctrl Z.
    pub last_click: Option<(Instant, usize)>,
    pub undo: Option<Taken>,
    /// Whether a clip's text is a picture or a video there on disk, asked
    /// once each.
    pub media: HashMap<String, Option<(std::path::PathBuf, super::card::Media)>>,
}

/// How wide the list is when nothing says (logical pixels), and how narrow
/// either side may be dragged.
const SPLIT: f32 = 460.0;
const SIDE_MIN: f32 = 280.0;

/// What a Delete took: the clips and the sets, each with where it was.
type Taken = (Vec<(usize, Clip)>, Vec<(usize, ClipSet)>);

/// What jog says of a picture or a video, cut to what the preview's head
/// says: its size, its length, its format, how big the file is (no frame
/// rate, bit rate or codec).
fn short_meta(meta: &str) -> Vec<String> {
    meta.split(" · ")
        .map(str::trim)
        .filter(|w| {
            let size = w.ends_with("KB") || w.ends_with("MB") || w.ends_with("GB") || w.ends_with(" B");
            let length = w.contains(':') && w.chars().all(|c| c.is_ascii_digit() || c == ':');
            let format = (2..=5).contains(&w.len()) && w.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit());
            w.contains('×') || size || length || format
        })
        .map(str::to_string)
        .collect()
}

/// The rows picked after a click on row `row`: alone; with Ctrl, it added
/// or taken away; with Shift, the rows from `anchor` to it. `texts` has a
/// clip's text for each row (None for a head or a set).
fn click_pick(texts: &[Option<&str>], picked: &[String], anchor: Option<usize>, row: usize, ctrl: bool, shift: bool) -> Vec<String> {
    let Some(Some(text)) = texts.get(row) else { return picked.to_vec() };
    if shift {
        if let Some(a) = anchor.filter(|a| texts.get(*a).is_some_and(|t| t.is_some())) {
            let (lo, hi) = (a.min(row), a.max(row));
            return texts[lo..=hi].iter().flatten().map(|t| t.to_string()).collect();
        }
    }
    if ctrl {
        let mut out = picked.to_vec();
        match out.iter().position(|t| t == text) {
            Some(k) => {
                out.remove(k);
            }
            None => out.push(text.to_string()),
        }
        return out;
    }
    vec![text.to_string()]
}

impl Store {
    /// The clips with these texts taken out, and the sets at these places:
    /// what was taken, where it was, to put back.
    fn remove(&mut self, texts: &[String], sets: &[usize]) -> Taken {
        let mut clips = Vec::new();
        let mut i = 0;
        while i < self.clips.len() {
            if texts.contains(&self.clips[i].text) {
                clips.push((i + clips.len(), self.clips.remove(i)));
            } else {
                i += 1;
            }
        }
        let mut gone = Vec::new();
        let mut at: Vec<usize> = sets.iter().copied().filter(|&s| s < self.sets.len()).collect();
        at.sort_unstable();
        at.dedup();
        for s in at.into_iter().rev() {
            gone.insert(0, (s, self.sets.remove(s)));
        }
        (clips, gone)
    }

    /// What `remove` took, back where it was.
    fn restore(&mut self, (clips, sets): Taken) {
        for (i, c) in clips {
            let i = i.min(self.clips.len());
            self.clips.insert(i, c);
        }
        for (i, s) in sets {
            let i = i.min(self.sets.len());
            self.sets.insert(i, s);
        }
    }
}

impl App {
    /// Something put on the clipboard: kept in the history.
    pub(super) fn clip_record(&mut self, text: &str) {
        let from = self.focused().and_then(|f| self.panes.get(&f)).map(|p| p.caption.clone()).unwrap_or_default();
        let pane = self.focused().map(crate::mux::base_id).unwrap_or(0);
        let ws = self.workspaces.get(self.current).map_or(0, |w| w.id);
        let store = self.clips.get_or_insert_with(Store::load);
        store.record(text.to_string(), from, now_secs(), pane, ws);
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
        let split = self.clips.get_or_insert_with(Store::load).split.unwrap_or(SPLIT);
        self.clips_panel = Some(Panel {
            field: TextField::default(),
            group: Group::Date,
            cur: None,
            hover: None,
            picked: Vec::new(),
            join: Join::Lines,
            join_open: false,
            scroll: 0,
            hits: Vec::new(),
            rect: Rect::default(),
            split,
            dragging: false,
            naming: None,
            whole: false,
            last_click: None,
            undo: None,
            media: HashMap::new(),
        });
        self.clip_pick_first();
        self.full = true;
        self.redraw();
    }

    pub(super) fn close_clips(&mut self) {
        if self.clips_panel.take().is_some() {
            self.full = true;
            self.redraw();
        }
    }

    /// The first clip shown picked, alone (as the history opens, and as
    /// the search changes).
    fn clip_pick_first(&mut self) {
        let items = self.clip_items();
        let first = items.iter().position(|i| matches!(i, Item::Clip(_))).or_else(|| items.iter().position(|i| !matches!(i, Item::Head(..))));
        let text = first.and_then(|r| self.clip_row_text(&items, r));
        if let Some(p) = self.clips_panel.as_mut() {
            p.cur = first;
            p.picked = text.into_iter().collect();
            p.whole = false;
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

    /// A row's clip text (None for a head or a set).
    fn clip_row_text(&self, items: &[Item], row: usize) -> Option<String> {
        match items.get(row)? {
            Item::Clip(i) => self.clips.as_ref()?.clips.get(*i).map(|c| c.text.clone()),
            _ => None,
        }
    }

    /// Those picked that the list shows, in the order they were copied,
    /// oldest first.
    fn clip_picked(&self) -> Vec<String> {
        let (Some(store), Some(panel)) = (self.clips.as_ref(), self.clips_panel.as_ref()) else { return Vec::new() };
        let mut out: Vec<(usize, String)> = panel.picked.iter().filter_map(|t| store.clips.iter().position(|c| c.text == *t).map(|i| (i, t.clone()))).collect();
        out.sort_by_key(|(i, _)| std::cmp::Reverse(*i));
        out.into_iter().map(|(_, t)| t).collect()
    }

    /// What the preview shows: several picked, one clip, or a set.
    fn clip_shown(&self, items: &[Item]) -> Option<Item> {
        let panel = self.clips_panel.as_ref()?;
        let store = self.clips.as_ref()?;
        match panel.picked.len() {
            0 => panel.cur.and_then(|c| items.get(c)).filter(|i| matches!(i, Item::Set(_))).cloned(),
            1 => {
                let t = &panel.picked[0];
                items.iter().find(|i| matches!(i, Item::Clip(c) if store.clips[*c].text == *t)).cloned()
            }
            _ => None,
        }
    }

    /// What copying gives: those picked joined, the one picked, or the set.
    fn clip_text_shown(&self) -> Option<String> {
        let store = self.clips.as_ref()?;
        let panel = self.clips_panel.as_ref()?;
        let picked = self.clip_picked();
        if picked.len() >= 2 {
            return Some(panel.join.join(&picked));
        }
        let items = self.clip_items();
        match self.clip_shown(&items)? {
            Item::Set(s) => store.sets.get(s).map(|set| set.join.join(&set.items)),
            Item::Clip(i) => {
                let text = &store.clips.get(i)?.text;
                // A clip of many lines joined as asked ("New lines" is the
                // text itself).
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

    /// What is picked copied: on the clipboard (at the history's top), the
    /// panel shut, "Copied" a moment; pasted into the pane too with `paste`.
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

    /// A click (or Ctrl, Shift) on row `row`: what is picked after it.
    fn clip_click_row(&mut self, row: usize, ctrl: bool, shift: bool) {
        let items = self.clip_items();
        let texts: Vec<Option<String>> = (0..items.len()).map(|r| self.clip_row_text(&items, r)).collect();
        let texts: Vec<Option<&str>> = texts.iter().map(|t| t.as_deref()).collect();
        let Some(p) = self.clips_panel.as_mut() else { return };
        if matches!(items.get(row), Some(Item::Set(_))) {
            p.picked.clear();
        } else {
            p.picked = click_pick(&texts, &p.picked, p.cur, row, ctrl, shift);
        }
        if !shift {
            p.cur = Some(row);
        }
        p.whole = false;
        p.naming = None;
        p.join_open = false;
        self.redraw();
    }

    /// Pin those picked (all pinned: unpinned).
    fn clip_pin(&mut self) {
        let picked = self.clip_picked();
        let Some(store) = self.clips.as_mut() else { return };
        let pin = !picked.iter().all(|t| store.clips.iter().any(|c| c.text == *t && c.pinned));
        for c in store.clips.iter_mut().filter(|c| picked.contains(&c.text)) {
            c.pinned = pin;
        }
        store.save();
        self.redraw();
    }

    /// Those picked deleted (or the set shown); Ctrl Z puts them back. The
    /// row after them picked.
    fn clip_delete(&mut self) {
        let items = self.clip_items();
        let picked = self.clip_picked();
        let set = match self.clip_shown(&items) {
            Some(Item::Set(s)) if picked.is_empty() => Some(s),
            _ => None,
        };
        if picked.is_empty() && set.is_none() {
            return;
        }
        // The first row after the last one going, else the one before.
        let going = |r: usize| match &items[r] {
            Item::Clip(i) => self.clips.as_ref().is_some_and(|s| picked.contains(&s.clips[*i].text)),
            Item::Set(s) => set == Some(*s),
            Item::Head(..) => false,
        };
        let rows: Vec<usize> = (0..items.len()).filter(|&r| !matches!(items[r], Item::Head(..))).collect();
        let last = rows.iter().rposition(|&r| going(r));
        let next = last.and_then(|k| rows[k + 1..].iter().find(|&&r| !going(r)).or_else(|| rows[..k].iter().rev().find(|&&r| !going(r)))).copied();
        let next_text = next.and_then(|r| self.clip_row_text(&items, r));
        let next_set = next.and_then(|r| match items[r] {
            Item::Set(s) => Some(s),
            _ => None,
        });
        let Some(store) = self.clips.as_mut() else { return };
        let taken = store.remove(&picked, &set.into_iter().collect::<Vec<_>>());
        store.save();
        let next_set = next_set.map(|s| if set.is_some_and(|g| g < s) { s - 1 } else { s });
        if let Some(p) = self.clips_panel.as_mut() {
            p.undo = Some(taken);
            p.picked = next_text.clone().into_iter().collect();
        }
        // Where the next one is now, the rows having moved.
        let items = self.clip_items();
        let store = self.clips.as_ref();
        let at = items.iter().position(|i| match i {
            Item::Clip(c) => next_text.as_ref().is_some_and(|t| store.is_some_and(|s| s.clips[*c].text == *t)),
            Item::Set(s) => next_set == Some(*s),
            Item::Head(..) => false,
        });
        if let Some(p) = self.clips_panel.as_mut() {
            p.cur = at;
        }
        self.redraw();
    }

    /// What the last Delete took, back.
    fn clip_undo(&mut self) {
        let Some(taken) = self.clips_panel.as_mut().and_then(|p| p.undo.take()) else { return };
        let texts: Vec<String> = taken.0.iter().map(|(_, c)| c.text.clone()).collect();
        if let Some(store) = self.clips.as_mut() {
            store.restore(taken);
            store.save();
        }
        if !texts.is_empty() {
            let items = self.clip_items();
            let at = (0..items.len()).find(|&r| self.clip_row_text(&items, r).is_some_and(|t| texts.contains(&t)));
            if let Some(p) = self.clips_panel.as_mut() {
                p.picked = texts;
                p.cur = at;
            }
        }
        self.redraw();
    }

    /// Those picked (or the one shown) saved as a set, named.
    fn clip_save(&mut self, name: String) {
        let picked = self.clip_picked();
        if picked.is_empty() {
            return;
        }
        let Some(panel) = self.clips_panel.as_ref() else { return };
        let join = panel.join;
        let Some(store) = self.clips.as_mut() else { return };
        let name = if name.trim().is_empty() { format!("Set {}", store.sets.len() + 1) } else { name.trim().to_string() };
        store.sets.insert(0, ClipSet { name, items: picked, join });
        store.save();
        if let Some(p) = self.clips_panel.as_mut() {
            p.naming = None;
            p.picked.clear();
            p.cur = Some(1);
        }
        self.redraw();
    }

    fn clip_start_naming(&mut self) {
        let any = self.clips_panel.as_ref().is_some_and(|p| !p.picked.is_empty());
        if let Some(p) = self.clips_panel.as_mut().filter(|_| any) {
            p.naming = Some(TextField::default());
            p.join_open = false;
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
                let (open, many) = self.clips_panel.as_ref().map_or((false, false), |p| (p.join_open, p.picked.len() > 1));
                if open {
                    if let Some(p) = self.clips_panel.as_mut() {
                        p.join_open = false;
                    }
                    self.redraw();
                } else if many {
                    // Several picked: back to the one last clicked.
                    if let Some(c) = self.clips_panel.as_ref().and_then(|p| p.cur) {
                        self.clip_click_row(c, false, false);
                    }
                } else {
                    self.close_clips();
                }
            }
            KeyCode::ArrowDown | KeyCode::ArrowUp if !rows.is_empty() => {
                let now = self.clips_panel.as_ref().and_then(|p| p.cur).and_then(|h| rows.iter().position(|r| *r == h));
                let at = match (now, code) {
                    (None, _) => 0,
                    (Some(k), KeyCode::ArrowDown) => (k + 1).min(rows.len() - 1),
                    (Some(k), _) => k.saturating_sub(1),
                };
                // Shift: the row moved to added to those picked.
                let text = self.clip_row_text(&items, rows[at]).filter(|_| shift);
                if let Some(t) = text {
                    if let Some(p) = self.clips_panel.as_mut() {
                        if !p.picked.contains(&t) {
                            p.picked.push(t);
                        }
                        p.cur = Some(rows[at]);
                    }
                } else {
                    self.clip_click_row(rows[at], false, false);
                }
                self.clip_scroll_to(rows[at]);
                self.redraw();
            }
            KeyCode::KeyA if ctrl => {
                let all: Vec<String> = (0..items.len()).filter_map(|r| self.clip_row_text(&items, r)).collect();
                if let Some(p) = self.clips_panel.as_mut() {
                    p.picked = all;
                }
                self.redraw();
            }
            KeyCode::Enter | KeyCode::NumpadEnter => self.clip_copy(shift),
            KeyCode::Delete => self.clip_delete(),
            KeyCode::KeyZ if ctrl => self.clip_undo(),
            KeyCode::Tab => {
                if let Some(p) = self.clips_panel.as_mut() {
                    let i = Group::ALL.iter().position(|g| *g == p.group).unwrap_or(0);
                    p.group = Group::ALL[(i + 1) % Group::ALL.len()];
                    p.scroll = 0;
                }
                self.redraw();
            }
            KeyCode::KeyS if ctrl => self.clip_start_naming(),
            KeyCode::KeyP if ctrl => self.clip_pin(),
            _ => {
                let mods = self.mods;
                let Some(p) = self.clips_panel.as_mut() else { return true };
                let mut get = || None;
                let mut set = |_: String| {};
                if p.field.key(code, mods, event.text.as_deref(), &mut get, &mut set) == Outcome::Changed {
                    p.scroll = 0;
                    self.clip_pick_first();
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
        (self.fonts.ui.height + self.px(12.0), self.fonts.small.height + self.px(14.0))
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
        // The join's menu over all; a row's box before the row; anything
        // before the panel.
        at.iter()
            .find(|h| matches!(h, Hit::Join(_)))
            .or(at.iter().find(|h| !matches!(h, Hit::Row(_) | Hit::Panel)))
            .or(at.iter().find(|h| matches!(h, Hit::Row(_))))
            .or(at.first())
            .map(|h| (*h).clone())
    }

    /// The list's width for a pointer at `x` (logical pixels), kept within
    /// the panel.
    fn clip_split_at(&self, x: i32) -> Option<f32> {
        let p = self.clips_panel.as_ref()?;
        let w = p.rect.w as f32 / self.scale;
        Some(((x - p.rect.x) as f32 / self.scale).clamp(SIDE_MIN, (w - SIDE_MIN).max(SIDE_MIN)))
    }

    pub(super) fn clips_hover(&mut self, x: i32, y: i32) {
        if self.clips_panel.as_ref().is_some_and(|p| p.dragging) {
            if let (Some(s), Some(p)) = (self.clip_split_at(x), self.clips_panel.as_ref()) {
                if (s - p.split).abs() >= 0.5 {
                    if let Some(p) = self.clips_panel.as_mut() {
                        p.split = s;
                    }
                    self.redraw();
                }
            }
            return;
        }
        let hit = self.clip_hit(x, y);
        let row = match &hit {
            Some(Hit::Row(r) | Hit::Pick(r)) => Some(*r),
            _ => None,
        };
        if let Some(p) = self.clips_panel.as_mut() {
            p.hover = row;
        }
        if let Some(w) = &self.window {
            w.set_cursor(match hit {
                None | Some(Hit::Panel) => CursorIcon::Default,
                Some(Hit::Divider) => CursorIcon::ColResize,
                _ => CursorIcon::Default,
            });
        }
        self.redraw();
    }

    /// The line between the list and the preview let go: its place kept.
    pub(super) fn clips_release(&mut self) -> bool {
        let Some(p) = self.clips_panel.as_mut().filter(|p| p.dragging) else { return false };
        p.dragging = false;
        let split = p.split;
        if let Some(store) = self.clips.as_mut() {
            store.split = Some(split);
            store.save();
        }
        self.redraw();
        true
    }

    /// A click while the history is up: what it is on done; outside it,
    /// the panel shut.
    pub(super) fn clips_click(&mut self) {
        let (x, y) = self.pointer;
        let Some(hit) = self.clip_hit(x, y) else { return self.close_clips() };
        let (ctrl, shift) = (self.mods.control_key(), self.mods.shift_key());
        // The join's menu shuts on any click but one of its rows.
        if !matches!(hit, Hit::Join(_) | Hit::JoinOpen) {
            if let Some(p) = self.clips_panel.as_mut() {
                p.join_open = false;
            }
        }
        match hit {
            Hit::Row(r) => {
                // Twice on a row: it copied.
                let double = self.clips_panel.as_ref().and_then(|p| p.last_click).is_some_and(|(at, row)| row == r && at.elapsed() < Duration::from_millis(400));
                if let Some(p) = self.clips_panel.as_mut() {
                    p.last_click = Some((Instant::now(), r));
                }
                if double && !ctrl && !shift {
                    self.clip_click_row(r, false, false);
                    return self.clip_copy(false);
                }
                self.clip_click_row(r, ctrl, shift);
            }
            Hit::Pick(r) => self.clip_click_row(r, true, false),
            Hit::Group(g) => {
                if let Some(p) = self.clips_panel.as_mut() {
                    p.group = g;
                    p.scroll = 0;
                }
                // The rows moved: the one clicked last found again.
                let first = self.clip_picked().first().cloned();
                let items = self.clip_items();
                let at = first.and_then(|t| (0..items.len()).find(|&r| self.clip_row_text(&items, r).as_ref() == Some(&t)));
                if let Some(p) = self.clips_panel.as_mut() {
                    p.cur = at;
                }
            }
            Hit::PickAll => {
                let items = self.clip_items();
                let all: Vec<String> = (0..items.len()).filter_map(|r| self.clip_row_text(&items, r)).collect();
                let cur_text = self.clips_panel.as_ref().and_then(|p| p.cur).and_then(|c| self.clip_row_text(&items, c));
                if let Some(p) = self.clips_panel.as_mut() {
                    // All picked: back to the one clicked last.
                    p.picked = if all.iter().all(|t| p.picked.contains(t)) { cur_text.into_iter().collect() } else { all };
                }
            }
            Hit::CopyShown => return self.clip_copy(false),
            Hit::Paste => return self.clip_copy(true),
            Hit::Pin => self.clip_pin(),
            Hit::Save => self.clip_start_naming(),
            Hit::Delete => self.clip_delete(),
            Hit::JoinOpen => {
                if let Some(p) = self.clips_panel.as_mut() {
                    p.join_open = !p.join_open;
                }
            }
            Hit::Join(j) => {
                let items = self.clip_items();
                let shown = self.clip_shown(&items);
                if let Some(p) = self.clips_panel.as_mut() {
                    p.join = j;
                    p.join_open = false;
                }
                // A set shown: its join changed and kept.
                if let (Some(Item::Set(s)), Some(store)) = (shown, self.clips.as_mut()) {
                    store.sets[s].join = j;
                    store.save();
                }
            }
            Hit::More => {
                if let Some(p) = self.clips_panel.as_mut() {
                    p.whole = true;
                }
            }
            Hit::Divider => {
                // Twice: back to where it starts.
                let double = self.clips_panel.as_ref().and_then(|p| p.last_click).is_some_and(|(at, row)| row == usize::MAX && at.elapsed() < Duration::from_millis(400));
                if let Some(p) = self.clips_panel.as_mut() {
                    p.last_click = Some((Instant::now(), usize::MAX));
                    if double {
                        p.split = SPLIT;
                    } else {
                        p.dragging = true;
                    }
                }
                if double {
                    if let Some(store) = self.clips.as_mut() {
                        store.split = None;
                        store.save();
                    }
                }
            }
            Hit::Panel => {}
        }
        self.redraw();
    }

    /// A clip that is a picture or a video there on disk: its path and
    /// which (asked of the disk once a clip).
    fn clip_media(&mut self, text: &str) -> Option<(std::path::PathBuf, super::card::Media)> {
        let p = self.clips_panel.as_mut()?;
        if let Some(m) = p.media.get(text) {
            return m.clone();
        }
        let t = text.trim();
        let found = (!t.contains('\n') && (t.starts_with('/') || t.starts_with("~/")))
            .then(|| if let Some(rest) = t.strip_prefix("~/") { crate::pty::home().join(rest) } else { std::path::PathBuf::from(t) })
            .and_then(|path| super::card::media_of(&path).filter(|_| crate::fsprobe::is_file(&path)).map(|m| (path, m)));
        p.media.insert(text.to_string(), found.clone());
        found
    }


    /// A box to pick with: ticked (Some(true)), empty (Some(false)), or a
    /// dash for some of them (None); ticked in the accent, as lists' ticks
    /// are.
    fn draw_clip_box(&mut self, b: Rect, state: Option<bool>, faint: u32) {
        let r3 = self.px(3.0);
        let (fill, mark) = (self.cur_accent, crate::canvas::on(self.cur_accent));
        match state {
            Some(true) => {
                self.canvas.round_fill(b, r3, fill, 255);
                self.canvas.icon_in(icons::CHECK, b, self.px(11.0), mark);
            }
            None => {
                self.canvas.round_fill(b, r3, fill, 255);
                let d = Rect { x: b.x + self.px(3.5), y: b.y + b.h / 2 - self.px(1.0), w: b.w - self.px(7.0), h: self.px(2.0).max(1) };
                self.canvas.fill(d, mark);
            }
            Some(false) => self.canvas.ring(b, r3, self.px(1.5).max(1), faint),
        }
    }

    /// The history, over everything but the tooltip, each frame it is up.
    pub(super) fn draw_clips(&mut self) {
        if self.clips_panel.is_none() {
            return;
        }
        let items = self.clip_items();
        let shown = self.clip_shown(&items);
        let picked_texts = self.clip_picked();
        let scale = self.scale;
        let px = move |v: f32| (v * scale).round() as i32;
        // The pictures first (asked of jog): a small one for each row that
        // is a picture or a video, a big one for the one shown.
        let small = (px(32.0).max(1) as u32, px(32.0).max(1) as u32);
        let big = (px(720.0).max(1) as u32, px(480.0).max(1) as u32);
        let ready = |app: &App, p: &std::path::PathBuf, size: (u32, u32)| match app.card_thumbs.get(&(p.clone(), size)) {
            Some(super::card::Thumb::Ready(t)) => Some(t.clone()),
            _ => None,
        };
        let mut thumbs: Vec<Option<(super::card::Media, Option<std::rc::Rc<super::card::Pic>>)>> = vec![None; items.len()];
        for (n, it) in items.iter().enumerate() {
            let Item::Clip(ci) = it else { continue };
            let Some(text) = self.clips.as_ref().map(|s| s.clips[*ci].text.clone()) else { continue };
            if let Some((p, m)) = self.clip_media(&text) {
                self.card_ask(&p, small);
                thumbs[n] = Some((m, ready(self, &p, small)));
            }
        }
        let big_pic = match &shown {
            Some(Item::Clip(ci)) if picked_texts.len() == 1 => {
                let text = self.clips.as_ref().map(|s| s.clips[*ci].text.clone()).unwrap_or_default();
                self.clip_media(&text).map(|(p, m)| {
                    self.card_ask(&p, big);
                    self.card_info(&p);
                    let meta = self.card_infos.get(&p).cloned().unwrap_or_default();
                    (p.clone(), m, ready(self, &p, big), meta)
                })
            }
            _ => None,
        };

        let c = self.cur_theme.chrome();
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
        let (cur, hover, join, join_open, scroll, whole, group, split, dragging) = (panel.cur, panel.hover, panel.join, panel.join_open, panel.scroll, panel.whole, panel.group, panel.split, panel.dragging);
        let picked: Vec<String> = panel.picked.clone();
        let field = panel.field.clone();
        let naming = panel.naming.clone();
        let now = now_secs();
        // Picked: the menus' soft grey, a step stronger than the pointer's.
        let lit = mix(c.panel, c.text, if self.cur_theme.dark { 18 } else { 14 });
        let on_fill = mix(c.panel, c.text, if self.cur_theme.dark { 36 } else { 22 });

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
        let ib = px(16.0);
        self.canvas.icon_in(icons::SEARCH, Rect { x: sf.x + px(10.0), y: sf.y + (sf.h - ib) / 2, w: ib, h: ib }, ib, c.faint);
        let tx = sf.x + px(10.0) + ib + px(10.0);
        if field.text.is_empty() {
            self.canvas.text(&mut self.fonts.ui, "Search the clipboard", tx as f32, sf.y + (sf.h - uh) / 2, c.faint, sf);
        }
        field.draw(&mut self.canvas, &mut self.fonts.ui, tx, sf.y + (sf.h - uh) / 2, c.text, mix(c.panel, c.text, 50), naming.is_none(), sf);
        self.canvas.fill(Rect { x: r.x, y: r.y + head_h, w: r.w, h: 1 }, c.edge);

        // The list, at its left, as wide as dragged.
        let lw = px(split).clamp(px(SIDE_MIN), (r.w - px(SIDE_MIN)).max(px(SIDE_MIN)));
        let body_y = r.y + head_h + 1;
        let body_h = r.h - head_h - 1;

        // Its bar: the box for all, how many are picked, and what is done
        // to them.
        let bar_h = px(40.0);
        let bar = Rect { x: r.x, y: body_y, w: lw, h: bar_h };
        let store = self.clips.take().unwrap_or_default();
        let n_picked = picked_texts.len();
        let all = items.iter().any(|i| matches!(i, Item::Clip(_))) && items.iter().all(|i| !matches!(i, Item::Clip(ci) if !picked.contains(&store.clips[*ci].text)));
        let bx = Rect { x: bar.x + px(14.0), y: bar.y + (bar_h - px(14.0)) / 2, w: px(14.0), h: px(14.0) };
        self.draw_clip_box(bx, if all { Some(true) } else if n_picked > 0 { None } else { Some(false) }, c.faint);
        hits.push((Rect { x: bx.x - px(6.0), y: bar.y + px(6.0), w: bx.w + px(12.0), h: bar_h - px(12.0) }, Hit::PickAll));
        if n_picked > 0 {
            let said = format!("{n_picked} picked");
            self.canvas.text(&mut self.fonts.small, &said, (bx.x + bx.w + px(10.0)) as f32, bar.y + (bar_h - sh) / 2, c.dim, bar);
        }
        // From the right: Delete, Save as set, Pin, then Paste and Copy.
        let set_shown = matches!(shown, Some(Item::Set(_))) && n_picked == 0;
        let can = n_picked > 0 || set_shown;
        let mut bx_right = bar.x + bar.w - px(8.0);
        let (ibw, ibh) = (px(28.0), px(26.0));
        let iy = bar.y + (bar_h - ibh) / 2;
        let all_pinned = n_picked > 0 && picked_texts.iter().all(|t| store.clips.iter().any(|cl| cl.text == *t && cl.pinned));
        for (icon, hit, on) in [(icons::TRASH, Hit::Delete, false), (icons::BOOKMARK, Hit::Save, false), (icons::PIN, Hit::Pin, all_pinned)] {
            let able = if hit == Hit::Delete { can } else { n_picked > 0 };
            bx_right -= ibw;
            let br = Rect { x: bx_right, y: iy, w: ibw, h: ibh };
            let over = able && br.contains(pt_x, pt_y);
            if over {
                let warm = if hit == Hit::Delete { mix(c.panel, 0xE5484D, 70) } else { mix(c.panel, c.text, 26) };
                self.canvas.round_fill(br, px(6.0), warm, 255);
            }
            let tint = if !able { mix(c.panel, c.faint, 140) } else if on || over { c.text } else { c.dim };
            self.canvas.icon_in(icon, br, px(16.0), tint);
            if able {
                hits.push((br, hit));
            }
            bx_right -= px(2.0);
        }
        bx_right -= px(6.0);
        let copy_label = if n_picked >= 2 { format!("Copy {n_picked}") } else { "Copy".to_string() };
        for (label, hit, primary) in [("Paste".to_string(), Hit::Paste, false), (copy_label, Hit::CopyShown, true)] {
            let bw = self.fonts.small.width(&label) + px(20.0);
            bx_right -= bw;
            let br = Rect { x: bx_right, y: iy, w: bw, h: ibh };
            let over = br.contains(pt_x, pt_y) && can;
            if primary {
                self.canvas.round_fill(br, px(6.0), if !can { mix(c.panel, 0x3E63DD, 90) } else if over { mix(0x3E63DD, 0xFFFFFF, 30) } else { 0x3E63DD }, 255);
            } else {
                if over {
                    self.canvas.round_fill(br, px(6.0), lit, 255);
                }
                self.canvas.ring(br, px(6.0), 1, c.edge);
            }
            self.canvas.text(&mut self.fonts.small, &label, (br.x + px(10.0)) as f32, br.y + (ibh - sh) / 2, if primary { 0xFFFFFF } else if can { c.text } else { c.faint }, bar);
            if can {
                hits.push((br, hit));
            }
            bx_right -= px(6.0);
        }
        self.canvas.fill(Rect { x: r.x + px(8.0), y: bar.y + bar_h - 1, w: lw - px(16.0), h: 1 }, mix(c.panel, c.edge, 140));

        // The rows.
        let list = Rect { x: r.x, y: bar.y + bar_h, w: lw, h: body_h - bar_h };
        let boxes_all = n_picked >= 2;
        let mut y = list.y + px(4.0) - scroll;
        for (n, item) in items.iter().enumerate() {
            let ih = if matches!(item, Item::Head(..)) { hh } else { rh };
            if y + ih < list.y || y > list.y + list.h {
                y += ih;
                continue;
            }
            let row = Rect { x: list.x + px(6.0), y, w: list.w - px(12.0), h: ih };
            let mark = Rect { x: row.x + px(30.0), y: y + (ih - px(16.0)) / 2, w: px(16.0), h: px(16.0) };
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
                    if n_picked == 0 && cur == Some(n) {
                        self.canvas.round_fill(row, px(6.0), on_fill, 255);
                    } else if hover == Some(n) {
                        self.canvas.round_fill(row, px(6.0), lit, 255);
                    }
                    self.canvas.icon_in(icons::BOOKMARK, mark, px(16.0), c.faint);
                    let meta = format!("{} · {}", set.items.len(), set.join.name().to_lowercase());
                    let mw = self.fonts.small.width(&meta);
                    self.canvas.text(&mut self.fonts.small, &meta, (row.x + row.w - px(8.0) - mw) as f32, y + (ih - sh) / 2, c.faint, list);
                    let tx = mark.x + mark.w + px(9.0);
                    self.canvas.text_fit(&mut self.fonts.ui, &set.name, tx, y + (ih - uh) / 2, (row.x + row.w - mw - px(20.0) - tx).max(0), c.text, list);
                    hits.push((row, Hit::Row(n)));
                }
                Item::Clip(ci) => {
                    let clip = &store.clips[*ci];
                    let is_picked = picked.contains(&clip.text);
                    if is_picked {
                        self.canvas.round_fill(row, px(6.0), on_fill, 255);
                    } else if hover == Some(n) {
                        self.canvas.round_fill(row, px(6.0), lit, 255);
                    }
                    // Its box, at its left: on the pointer, picked, or with
                    // several picked.
                    let cb = Rect { x: row.x + px(8.0), y: y + (ih - px(14.0)) / 2, w: px(14.0), h: px(14.0) };
                    if is_picked || boxes_all || hover == Some(n) {
                        self.draw_clip_box(cb, Some(is_picked), c.faint);
                    }
                    hits.push((Rect { x: row.x, y, w: px(28.0), h: ih }, Hit::Pick(n)));
                    // What it is: its picture, a colour's swatch, else a mark.
                    let (kind, color) = kind_of(&clip.text);
                    match (&thumbs[n], color, kind) {
                        (Some((m, Some(t))), _, _) => {
                            let src = super::card::cover(t, mark);
                            self.canvas.picture(&t.px, t.w, src, mark, list);
                            if *m == super::card::Media::Video {
                                self.canvas.icon_in(icons::PLAY, mark, px(10.0), 0xFFFFFF);
                            }
                        }
                        (Some(_), _, _) => self.canvas.icon_in(icons::FILE, mark, px(16.0), c.faint),
                        (_, Some(col), _) => self.canvas.round_fill(Rect { x: mark.x + px(2.0), y: mark.y + px(2.0), w: px(12.0), h: px(12.0) }, px(3.0), col, 255),
                        (_, _, "Links") => self.canvas.icon_in(icons::OPEN, mark, px(16.0), c.faint),
                        (_, _, "Paths") => self.canvas.icon_in(icons::FILE, mark, px(16.0), c.faint),
                        (_, _, "Hashes") => {
                            self.canvas.text(&mut self.fonts.small, "#", (mark.x + px(4.0)) as f32, y + (ih - sh) / 2, c.faint, list);
                        }
                        _ => {
                            for k in 0..3 {
                                self.canvas.fill(Rect { x: mark.x + px(3.0), y: mark.y + px(4.0) + k * px(4.0), w: if k == 2 { px(7.0) } else { px(10.0) }, h: px(1.5).max(1) }, c.faint);
                            }
                        }
                    }
                    // At its right: where it came from and when, a pin.
                    let meta = if clip.from.is_empty() { ago(clip.at, now) } else { format!("{} · {}", clip.from, ago(clip.at, now)) };
                    let mw = self.fonts.small.width(&meta).min(px(140.0));
                    let mut right = row.x + row.w - px(8.0);
                    self.canvas.text_fit(&mut self.fonts.small, &meta, right - mw, y + (ih - sh) / 2, mw, c.faint, list);
                    right -= mw + px(8.0);
                    if clip.pinned {
                        let pr = Rect { x: right - px(14.0), y: y + (ih - px(14.0)) / 2, w: px(14.0), h: px(14.0) };
                        self.canvas.icon_in(icons::PIN, pr, px(12.0), c.faint);
                        right = pr.x - px(6.0);
                    }
                    let lines = clip.text.lines().count();
                    if lines > 1 {
                        let more = format!("+{} lines", lines - 1);
                        let pw = self.fonts.small.width(&more) + px(12.0);
                        let pill = Rect { x: right - pw, y: y + (ih - sh - px(4.0)) / 2, w: pw, h: sh + px(4.0) };
                        self.canvas.round_fill(pill, px(4.0), mix(c.panel, c.text, 22), 255);
                        self.canvas.text(&mut self.fonts.small, &more, (pill.x + px(6.0)) as f32, pill.y + px(2.0), c.text, list);
                        right = pill.x - px(8.0);
                    }
                    let first = clip.text.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
                    let tx = mark.x + mark.w + px(9.0);
                    self.canvas.text_fit(&mut self.fonts.mono, first, tx, y + (ih - mh) / 2, (right - tx).max(0), if is_picked { c.text } else { mix(c.dim, c.text, 120) }, list);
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

        // The line between the list and the preview: lighter on the pointer
        // and while dragged.
        let grip = Rect { x: r.x + lw - px(4.0), y: body_y, w: px(9.0), h: body_h - px(8.0) };
        let near = dragging || grip.contains(pt_x, pt_y);
        let lw2 = if near { px(2.0).max(2) } else { 1 };
        self.canvas.fill(Rect { x: r.x + lw - lw2 / 2, y: body_y, w: lw2, h: body_h - px(6.0) }, if near { mix(c.edge, c.text, 110) } else { c.edge });
        hits.push((grip, Hit::Divider));

        // The preview, at its right.
        let pv = Rect { x: r.x + lw + 1, y: body_y, w: r.w - lw - 1, h: body_h };
        let mut py = pv.y + px(14.0);
        let px0 = pv.x + px(16.0);
        let pw = pv.w - px(32.0);
        let several = n_picked >= 2;
        let clip_shown = match &shown {
            Some(Item::Clip(ci)) if !several => store.clips.get(*ci),
            _ => None,
        };
        let multi = clip_shown.is_some_and(|cl| cl.text.lines().count() > 1);
        let (title, sub, body): (String, String, Vec<String>) = if several {
            (format!("{n_picked} picked"), String::new(), join.join(&picked_texts).lines().map(|l| l.to_string()).collect())
        } else if let (Some(Item::Set(si)), true) = (&shown, set_shown) {
            let set = &store.sets[*si];
            (set.name.clone(), format!("{} items", set.items.len()), set.join.join(&set.items).lines().map(|l| l.to_string()).collect())
        } else if let Some(clip) = clip_shown {
            let lines: Vec<String> = if multi && join != Join::Lines {
                let parts: Vec<String> = clip.text.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect();
                join.join(&parts).lines().map(|l| l.to_string()).collect()
            } else {
                clip.text.lines().map(|l| l.to_string()).collect()
            };
            let (kind, _) = kind_of(&clip.text);
            let mut said: Vec<String> = Vec::new();
            let title = match &big_pic {
                Some((_, m, _, meta)) => {
                    said.extend(short_meta(meta));
                    if *m == super::card::Media::Video { "Video" } else { "Picture" }.to_string()
                }
                None => {
                    let n = clip.text.lines().count();
                    if n > 1 {
                        said.push(format!("{n} lines"));
                    }
                    match kind {
                        "Links" => "Link",
                        "Paths" => "Path",
                        "Hashes" => "Hash",
                        "Colours" => "Colour",
                        "Sizes and times" => "Size or time",
                        _ => "Text",
                    }
                    .to_string()
                }
            };
            if !clip.from.is_empty() {
                said.push(clip.from.clone());
            }
            said.push(ago(clip.at, now));
            (title, said.join(" · "), lines)
        } else {
            (String::new(), String::new(), Vec::new())
        };
        let mut join_menu: Option<Rect> = None;
        if !title.is_empty() {
            let end = self.canvas.text(&mut self.fonts.ui, &title, px0 as f32, py, c.text, pv);
            self.canvas.text_fit(&mut self.fonts.small, &sub, end + px(10.0), py + (uh - sh) / 2, (pv.x + pv.w - px(16.0) - end - px(10.0)).max(0), c.faint, pv);
            py += uh + px(12.0);
            // Naming a set: its field, under the title.
            if let Some(f) = &naming {
                let nf = Rect { x: px0, y: py, w: pw, h: uh + px(14.0) };
                self.canvas.round_fill(nf, px(7.0), mix(c.panel, 0x000000, 60), 255);
                self.canvas.ring(nf, px(7.0), 1, 0x3E63DD);
                if f.text.is_empty() {
                    self.canvas.text(&mut self.fonts.ui, "Name the set", (nf.x + px(10.0)) as f32, nf.y + px(7.0), c.faint, nf);
                }
                f.draw(&mut self.canvas, &mut self.fonts.ui, nf.x + px(10.0), nf.y + px(7.0), c.text, mix(c.panel, c.text, 50), true, nf);
                py = nf.y + nf.h + px(10.0);
            }
            // How several are joined: one menu.
            if several || set_shown || multi {
                let current = match &shown {
                    Some(Item::Set(si)) if set_shown => store.sets[*si].join,
                    _ => join,
                };
                let name_of = |j: Join| if multi && !several && j == Join::Lines { "As is" } else { j.name() };
                let label_end = self.canvas.text(&mut self.fonts.small, "Join with", px0 as f32, py + px(6.0), c.dim, pv);
                let name = name_of(current);
                let dw = self.fonts.small.width(name) + px(34.0);
                let dd = Rect { x: label_end + px(10.0), y: py, w: dw, h: sh + px(12.0) };
                if join_open || dd.contains(pt_x, pt_y) {
                    self.canvas.round_fill(dd, px(6.0), lit, 255);
                }
                self.canvas.ring(dd, px(6.0), 1, c.edge);
                self.canvas.text(&mut self.fonts.small, name, (dd.x + px(10.0)) as f32, dd.y + px(6.0), c.text, pv);
                self.canvas.icon_in(icons::CHEVRON_DOWN, Rect { x: dd.x + dd.w - px(22.0), y: dd.y, w: px(16.0), h: dd.h }, px(12.0), c.dim);
                hits.push((dd, Hit::JoinOpen));
                if join_open {
                    join_menu = Some(Rect { x: dd.x, y: dd.y + dd.h + px(4.0), w: 0, h: 0 });
                }
                py += dd.h + px(12.0);
            }
            if let Some((path, media, pic, meta)) = &big_pic {
                // A picture or a video: it, fitted, its path under it.
                let path_h = mh + px(8.0);
                let well = Rect { x: px0, y: py, w: pw, h: (pv.y + pv.h - px(16.0) - path_h - py).max(0) };
                self.canvas.round_fill(well, px(8.0), self.cur_theme.bg, 255);
                let inner = Rect { x: well.x + px(10.0), y: well.y + px(10.0), w: well.w - px(20.0), h: well.h - px(20.0) };
                if let Some(t) = pic {
                    let k = (inner.w as f32 / t.w.max(1) as f32).min(inner.h as f32 / t.h.max(1) as f32);
                    let (dw, dh) = ((t.w as f32 * k) as i32, (t.h as f32 * k) as i32);
                    let d = Rect { x: inner.x + (inner.w - dw) / 2, y: inner.y + (inner.h - dh) / 2, w: dw.max(1), h: dh.max(1) };
                    self.canvas.picture(&t.px, t.w, (0, 0, t.w, t.h), d, well);
                    if *media == super::card::Media::Video {
                        let pr = px(24.0);
                        let disc = Rect { x: d.x + d.w / 2 - pr, y: d.y + d.h / 2 - pr, w: 2 * pr, h: 2 * pr };
                        self.canvas.round_fill(disc, pr, 0x000000, 115);
                        self.canvas.icon_in(icons::PLAY, disc, px(18.0), 0xFFFFFF);
                        if let Some(len) = super::card::length_in(meta) {
                            let bw = self.fonts.small.width(len) + px(12.0);
                            let badge = Rect { x: d.x + d.w - bw - px(8.0), y: d.y + d.h - px(26.0), w: bw, h: px(18.0) };
                            self.canvas.round_fill(badge, px(4.0), 0x000000, 150);
                            self.canvas.text(&mut self.fonts.small, len, (badge.x + px(6.0)) as f32, badge.y + (badge.h - sh) / 2, 0xF2F2F3, well);
                        }
                    }
                }
                let ps = path.to_string_lossy();
                self.canvas.text_fit(&mut self.fonts.mono, &ps, px0, well.y + well.h + px(8.0), pw, c.dim, pv);
            } else {
                // A colour: its swatch over its text.
                if let Some(col) = clip_shown.and_then(|cl| kind_of(&cl.text).1) {
                    let sw = Rect { x: px0, y: py, w: pw, h: px(96.0) };
                    self.canvas.round_fill(sw, px(8.0), col, 255);
                    py += sw.h + px(10.0);
                }
                // Its text, the first lines of a long one, the rest folded.
                let well = Rect { x: px0, y: py, w: pw, h: (pv.y + pv.h - px(16.0) - py).max(0) };
                self.canvas.round_fill(well, px(8.0), self.cur_theme.bg, 255);
                let row_h = mh + px(3.0);
                let fits = ((well.h - px(16.0)) / row_h).max(0) as usize;
                let shown_lines = if whole { fits } else { fits.min(PREVIEW_LINES) };
                let mut ly = well.y + px(8.0);
                let numw = self.fonts.mono.width("000");
                // Long lines wrapped at the well's edge (a number on a
                // line's first row only).
                let numbered = body.len() > 1;
                let lx = if numbered { well.x + px(8.0) + numw + px(12.0) } else { well.x + px(12.0) };
                let cols = ((well.x + well.w - px(10.0) - lx) / self.fonts.mono.width("0").max(1)).max(8) as usize;
                let mut rows_out: Vec<(Option<usize>, String)> = Vec::new();
                for (i, line) in body.iter().enumerate() {
                    if rows_out.len() > shown_lines {
                        break;
                    }
                    let chars: Vec<char> = line.chars().collect();
                    if chars.is_empty() {
                        rows_out.push((Some(i), String::new()));
                    }
                    for (k, part) in chars.chunks(cols).enumerate() {
                        rows_out.push(((k == 0).then_some(i), part.iter().collect()));
                    }
                }
                for (num, part) in rows_out.iter().take(shown_lines) {
                    if let (true, Some(i)) = (numbered, num) {
                        let num = (i + 1).to_string();
                        let nw = self.fonts.mono.width(&num);
                        self.canvas.text(&mut self.fonts.mono, &num, (well.x + px(8.0) + numw - nw) as f32, ly, c.faint, well);
                    }
                    self.canvas.text_fit(&mut self.fonts.mono, part, lx, ly, (well.x + well.w - px(10.0) - lx).max(0), c.text, well);
                    ly += row_h;
                }
                let left = body.len().saturating_sub(rows_out.iter().take(shown_lines).filter(|(n, _)| n.is_some()).count());
                if rows_out.len() > shown_lines && shown_lines > 0 {
                    let more = if left > 0 { format!("{left} more lines") } else { "More".to_string() };
                    let mw = self.fonts.small.width(&more) + px(20.0);
                    let mr = Rect { x: well.x + (well.w - mw) / 2, y: well.y + well.h - px(34.0), w: mw, h: sh + px(12.0) };
                    self.canvas.panel(mr, px(6.0), c.panel, c.edge);
                    self.canvas.text(&mut self.fonts.small, &more, (mr.x + px(10.0)) as f32, mr.y + px(6.0), c.text, well);
                    if !whole {
                        hits.push((mr, Hit::More));
                    }
                }
            }
        } else {
            let msg = if store.clips.is_empty() && store.sets.is_empty() { "Nothing copied yet" } else { "Nothing picked" };
            self.canvas.text(&mut self.fonts.ui, msg, px0 as f32, py, c.faint, pv);
        }
        // The join's menu, over the rest.
        if let Some(at) = join_menu {
            let row_h = sh + px(14.0);
            let mw = Join::ALL.iter().map(|j| self.fonts.small.width(j.name())).max().unwrap_or(0) + px(48.0);
            let m = Rect { x: at.x, y: at.y, w: mw, h: row_h * Join::ALL.len() as i32 + px(8.0) };
            self.canvas.panel(m, px(8.0), c.panel, c.edge);
            let current = match &shown {
                Some(Item::Set(si)) if set_shown => store.sets[*si].join,
                _ => join,
            };
            for (k, j) in Join::ALL.into_iter().enumerate() {
                let jr = Rect { x: m.x + px(4.0), y: m.y + px(4.0) + k as i32 * row_h, w: m.w - px(8.0), h: row_h };
                if jr.contains(pt_x, pt_y) {
                    self.canvas.round_fill(jr, px(5.0), lit, 255);
                }
                let name = if multi && !several && j == Join::Lines { "As is" } else { j.name() };
                self.canvas.text(&mut self.fonts.small, name, (jr.x + px(10.0)) as f32, jr.y + (row_h - sh) / 2, c.text, m);
                if j == current {
                    self.canvas.icon_in(icons::CHECK, Rect { x: jr.x + jr.w - px(24.0), y: jr.y, w: px(18.0), h: row_h }, px(12.0), c.text);
                }
                hits.push((jr, Hit::Join(j)));
            }
        }
        self.clips = Some(store);
        if let Some(p) = self.clips_panel.as_mut() {
            p.hits = hits;
            p.rect = r;
        }
        self.damage.push(area);
        self.appear_float("clips", area, 0, -8);
    }
}

#[cfg(test)]
mod tests {
    use super::{click_pick, short_meta, Clip, ClipSet, Join, Store};

    #[test]
    fn a_video_s_head_says_its_size_length_and_file_size_only() {
        assert_eq!(short_meta("1280×720 · 0:42 · H.264 · 5 fps · 0.0 Mb/s · 159 KB"), ["1280×720", "0:42", "159 KB"]);
        assert_eq!(short_meta("1200×737 · PNG · 185 KB"), ["1200×737", "PNG", "185 KB"]);
    }

    #[test]
    fn a_click_picks_one_ctrl_adds_and_shift_takes_a_range() {
        // A head, three clips, a set, a clip.
        let texts = [None, Some("a"), Some("b"), Some("c"), None, Some("d")];
        let s = |v: &[&str]| v.iter().map(|t| t.to_string()).collect::<Vec<_>>();
        assert_eq!(click_pick(&texts, &s(&["a", "b"]), Some(1), 3, false, false), s(&["c"]), "a click: that one alone");
        assert_eq!(click_pick(&texts, &s(&["a"]), Some(1), 3, true, false), s(&["a", "c"]), "Ctrl: added");
        assert_eq!(click_pick(&texts, &s(&["a", "c"]), Some(3), 1, true, false), s(&["c"]), "Ctrl on one picked: taken away");
        assert_eq!(click_pick(&texts, &s(&["b"]), Some(2), 5, false, true), s(&["b", "c", "d"]), "Shift: from the last clicked to it, past the set");
        assert_eq!(click_pick(&texts, &s(&["b"]), Some(2), 0, false, false), s(&["b"]), "a head picks nothing");
    }

    #[test]
    fn delete_takes_every_one_picked_and_undo_puts_them_back() {
        let clip = |t: &str| Clip { text: t.into(), at: 0, from: String::new(), pinned: false, pane: 0, ws: 0 };
        let mut s = Store { sets: vec![ClipSet { name: "x".into(), items: vec![], join: Join::Lines }, ClipSet { name: "y".into(), items: vec![], join: Join::Lines }], clips: ["a", "b", "c", "d"].map(clip).to_vec(), split: None };
        let taken = s.remove(&["b".into(), "d".into()], &[0]);
        assert_eq!(s.clips.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(), ["a", "c"], "both picked gone, not only one");
        assert_eq!(s.sets.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["y"]);
        s.restore(taken);
        assert_eq!(s.clips.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(), ["a", "b", "c", "d"], "back where they were");
        assert_eq!(s.sets.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["x", "y"]);
    }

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
        s.record("one".into(), "jot".into(), 1000, 0, 0);
        s.record("two".into(), "jot".into(), 2000, 0, 0);
        s.record("one".into(), "jot".into(), 3000, 0, 0);
        assert_eq!(s.clips.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(), ["one", "two"], "copied again: at the top, once");
        s.clips[1].pinned = true;
        s.record("three".into(), "jot".into(), 3000 + 31 * 24 * 3600, 0, 0);
        let left: Vec<&str> = s.clips.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(left, ["three", "two"], "a month on: the old one gone, the pinned one kept");
        s.record("  ".into(), "jot".into(), 0, 0, 0);
        assert_eq!(s.clips.len(), 2, "nothing but spaces is not kept");
    }
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}
