//! Clipboard history (the "jot: clipboard history" canvas): everything jot
//! puts on the clipboard (a click on a link or a token, a selection's copy
//! button, Ctrl Shift C, a colour's card) kept, newest first, across
//! restarts: 500 at most, 30 days, pinned ones always. Ctrl Shift H (or
//! Clipboard history in the palette) opens it in the pane's Tools, its
//! Clipboard tab (tools/clip.rs): a search, the rows grouped by date,
//! session or kind, and what is picked shown under them (P2 on the "jot:
//! clipboard history redesign" canvas, now in the tab).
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
use crate::field::{Outcome, TextField};
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

/// How many are kept, and for how long (pinned ones always).
const KEEP_MAX: usize = 500;
const KEEP_SECS: u64 = 30 * 24 * 3600;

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
        Store::load_from(&store_path())
    }

    fn load_from(path: &std::path::Path) -> Store {
        std::fs::read_to_string(path).ok().and_then(|t| toml::from_str(&t).ok()).unwrap_or_default()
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

pub(in crate::app) fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// A time as it is said locally: (the day, as a number to tell days apart;
/// "Dec 05"; "22:45").
pub(in crate::app) fn local(at: u64) -> (i64, String, String) {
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
pub(in crate::app) fn ago(at: u64, now: u64) -> String {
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
pub(in crate::app) fn kind_of(text: &str) -> (&'static str, Option<u32>) {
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
    pub const ALL: [Group; 3] = [Group::Date, Group::Session, Group::Kind];
    pub fn name(self) -> &'static str {
        match self {
            Group::Date => "Date",
            Group::Session => "Session",
            Group::Kind => "Kind",
        }
    }
}

/// A row as the panel lists it.
#[derive(Clone)]
pub(in crate::app) enum Item {
    Head(String, usize),
    Set(usize),
    Clip(usize),
}

/// The history's state, as the Clipboard tab (tools/clip.rs) shows it.
pub struct Panel {
    pub field: TextField,
    pub group: Group,
    /// The row last clicked or moved to (its place among the rows): shown
    /// when one is picked or it is a set, and where Shift picks from.
    pub cur: Option<usize>,
    /// The rows picked: their texts.
    pub picked: Vec<String>,
    pub join: Join,
    pub join_open: bool,
    /// The list scrolled this far, in pixels.
    pub scroll: i32,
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
    /// Which clips the tab shows (Tools' Clipboard): 0 the pane's own, 1 its
    /// workspace's, 2 all; the pane and the workspace.
    pub scope: (u8, u64, u64),
}

/// What a Delete took: the clips and the sets, each with where it was.
type Taken = (Vec<(usize, Clip)>, Vec<(usize, ClipSet)>);

/// What jog says of a picture or a video, cut to what the preview's head
/// says: its size, its length, its format, how big the file is (no frame
/// rate, bit rate or codec).
pub(in crate::app) fn short_meta(meta: &str) -> Vec<String> {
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
        self.clips_fresh_at(&persist::now(&store_path()));
        let store = self.clips.get_or_insert_with(Store::load);
        store.record(text.to_string(), from, now_secs(), pane, ws);
        store.save();
    }

    /// The history read again if another window has written it.
    pub(in crate::app) fn clips_fresh(&mut self) -> bool {
        self.clips_fresh_at(&store_path())
    }

    fn clips_fresh_at(&mut self, path: &std::path::Path) -> bool {
        if self.clips.is_none() {
            return false;
        }
        let at = std::fs::metadata(path).ok().and_then(|m| m.modified().ok());
        if at.is_none() || at == self.clips_seen {
            return false;
        }
        self.clips_seen = at;
        self.clips = Some(Store::load_from(&persist::now(&store_path())));
        true
    }

    /// The history as view `id` has it: what is picked and searched is each
    /// view's own (a pane's Tools, jot's panel), both on screen at once.
    pub(in crate::app) fn clip_use(&mut self, id: PaneId) {
        if self.clips_of == id {
            return;
        }
        if let Some(p) = self.clips_panel.take() {
            self.clips_others.insert(self.clips_of, p);
        }
        self.clips_of = id;
        self.clips_panel = self.clips_others.remove(&id);
    }

    /// Ctrl Shift H (or Clipboard history in the palette): the pane's
    /// Tools at Clipboard, its search taking the keys (no window of its own
    /// any more: the tab has all it had).
    pub(super) fn toggle_clips(&mut self) {
        let Some(id) = self.focused() else { return };
        self.menu = None;
        self.palette = None;
        self.tools_show(id, super::tools::Tab::Clipboard);
        self.clip_use(id);
        self.clips_used = id;
        self.tools_focus = Some(id);
        self.clip_panel_ensure();
        self.full = true;
        self.redraw();
    }

    /// The history's state, made the first time the tab shows it.
    pub(in crate::app) fn clip_panel_ensure(&mut self) {
        if self.clips_panel.is_some() {
            return;
        }
        self.clips.get_or_insert_with(Store::load);
        self.clips_panel = Some(Panel {
            field: TextField::default(),
            group: Group::Date,
            cur: None,
            picked: Vec::new(),
            join: Join::Lines,
            join_open: false,
            scroll: 0,
            naming: None,
            whole: false,
            last_click: None,
            undo: None,
            media: HashMap::new(),
            scope: (0, 0, 0),
        });
        self.clip_pick_first();
    }

    /// The first clip shown picked, alone (as the history opens, and as
    /// the search changes).
    pub(in crate::app) fn clip_pick_first(&mut self) {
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
    pub(in crate::app) fn clip_items(&self) -> Vec<Item> {
        let (Some(store), Some(panel)) = (self.clips.as_ref(), self.clips_panel.as_ref()) else { return Vec::new() };
        let q = panel.field.string().to_lowercase();
        let found = |t: &str| q.is_empty() || t.to_lowercase().contains(&q);
        let mut out = Vec::new();
        let sets: Vec<usize> = (0..store.sets.len()).filter(|&i| found(&store.sets[i].name) || store.sets[i].items.iter().any(|t| found(t))).collect();
        if !sets.is_empty() {
            out.push(Item::Head("Saved".into(), sets.len()));
            out.extend(sets.into_iter().map(Item::Set));
        }
        // The tab's scope: the pane's own, its workspace's, or all.
        let (scope, pane, ws) = panel.scope;
        let within = |c: &Clip| match scope {
            0 => c.pane == pane,
            1 => c.ws == ws || c.pane == pane,
            _ => true,
        };
        let clips: Vec<usize> = (0..store.clips.len()).filter(|&i| within(&store.clips[i]) && (found(&store.clips[i].text) || found(&store.clips[i].from))).collect();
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
    pub(in crate::app) fn clip_row_text(&self, items: &[Item], row: usize) -> Option<String> {
        match items.get(row)? {
            Item::Clip(i) => self.clips.as_ref()?.clips.get(*i).map(|c| c.text.clone()),
            _ => None,
        }
    }

    /// Those picked that the list shows, in the order they were copied,
    /// oldest first.
    pub(in crate::app) fn clip_picked(&self) -> Vec<String> {
        let (Some(store), Some(panel)) = (self.clips.as_ref(), self.clips_panel.as_ref()) else { return Vec::new() };
        let mut out: Vec<(usize, String)> = panel.picked.iter().filter_map(|t| store.clips.iter().position(|c| c.text == *t).map(|i| (i, t.clone()))).collect();
        out.sort_by_key(|(i, _)| std::cmp::Reverse(*i));
        out.into_iter().map(|(_, t)| t).collect()
    }

    /// What the preview shows: several picked, one clip, or a set.
    pub(in crate::app) fn clip_shown(&self, items: &[Item]) -> Option<Item> {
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
    pub(in crate::app) fn clip_text_shown(&self) -> Option<String> {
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

    /// What is picked copied: on the clipboard (at the history's top),
    /// "Copied" a moment; pasted into the pane too with `paste`.
    pub(in crate::app) fn clip_copy(&mut self, paste: bool) {
        let Some(text) = self.clip_text_shown() else { return };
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
    pub(in crate::app) fn clip_click_row(&mut self, row: usize, ctrl: bool, shift: bool) {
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
    pub(in crate::app) fn clip_pin(&mut self) {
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
    pub(in crate::app) fn clip_delete(&mut self) {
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
    pub(in crate::app) fn clip_undo(&mut self) {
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
    pub(in crate::app) fn clip_save(&mut self, name: String) {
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

    pub(in crate::app) fn clip_start_naming(&mut self) {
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
                    // Nothing more of its own: Tools takes it (the keys back to the pane).
                    return false;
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
                self.clip_tab_scroll_to(rows[at]);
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

    /// A clip that is a picture or a video there on disk: its path and
    /// which (asked of the disk once a clip).
    pub(in crate::app) fn clip_media(&mut self, text: &str) -> Option<(std::path::PathBuf, super::card::Media)> {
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
