//! Chips on the shell prompt ("jot: editing commands" canvas): on the
//! line being typed at a shell's prompt, the paths and links are drawn as
//! chips, the text itself boxed where it is, as links in output are. The
//! shell keeps the line; jot reads it off the screen each time, so what
//! the shell does to it (Tab, Ctrl R, history) is seen as it is. Without
//! the shell's marks (OSC 133), under a full-screen program, or with the
//! prompt-chips setting off, there are none.

use super::*;
use crate::vt::Span;
use std::path::{Path, PathBuf};

/// What a chip is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ChipKind {
    Url,
    File,
    Folder,
}

/// A path or a link on the command line: where it is (characters, end
/// not included, its quotes with it), and what it says without them.
#[derive(Clone, Debug, PartialEq)]
pub struct Chip {
    pub start: usize,
    pub end: usize,
    pub value: String,
    pub kind: ChipKind,
}

/// A word of a command line, as the shell splits it: where it is, what
/// it says with its quotes and escapes taken off, and whether it is the
/// command (the first word, and the first after a pipe, `;`, `&&`...).
#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    pub start: usize,
    pub end: usize,
    pub value: String,
    pub command: bool,
    /// A quote not closed by the line's end: still being typed.
    pub open: bool,
}

/// The words of a command line. Never fails: a half-typed line is words
/// as far as it goes.
pub fn words(line: &[char]) -> Vec<Word> {
    let mut out = Vec::new();
    let mut i = 0;
    let mut command = true;
    let n = line.len();
    while i < n {
        let c = line[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if "|;&()<>".contains(c) {
            // A redirection's target is not a command; anything after the
            // others starts one.
            command = !"<>".contains(c) && c != ')';
            i += 1;
            continue;
        }
        if c == '#' {
            break;
        }
        let start = i;
        let mut value = String::new();
        let mut open = false;
        while i < n {
            let c = line[i];
            if c.is_whitespace() || "|;&()<>".contains(c) {
                break;
            }
            match c {
                '\'' | '"' => {
                    let mut j = i + 1;
                    while j < n && line[j] != c {
                        if c == '"' && line[j] == '\\' && j + 1 < n {
                            j += 1;
                        }
                        value.push(line[j]);
                        j += 1;
                    }
                    open |= j >= n;
                    i = (j + 1).min(n);
                }
                '\\' if i + 1 < n => {
                    value.push(line[i + 1]);
                    i += 2;
                }
                _ => {
                    value.push(c);
                    i += 1;
                }
            }
        }
        out.push(Word { start, end: i, value, command, open });
        command = false;
    }
    out
}

/// Whether a word's text is a link.
pub fn is_url(s: &str) -> bool {
    ["https://", "http://", "file://", "ftp://"].iter().any(|p| s.starts_with(p)) && s.len() > 8 && !s.contains(char::is_whitespace)
}

/// The chips on a command line: links, and words `kind` says are a file
/// or a folder (it is asked only of words that could be: not a flag, not
/// a variable or a pattern, not the command unless it has a slash).
pub fn find_chips(line: &[char], kind: &mut dyn FnMut(&str) -> Option<ChipKind>) -> Vec<Chip> {
    let mut out = Vec::new();
    for w in words(line) {
        if w.open || w.value.is_empty() {
            continue;
        }
        let v = &w.value;
        let k = if is_url(v) {
            Some(ChipKind::Url)
        } else if v.starts_with('-') || v.contains(['$', '*', '?', '`', '[', '{']) || (w.command && !v.contains('/')) || v.contains("://") {
            None
        } else {
            kind(v)
        };
        if let Some(kind) = k {
            out.push(Chip { start: w.start, end: w.end, value: w.value, kind });
        }
    }
    out
}

/// A path as typed, made whole: `~` for home, relative ones from `cwd`.
pub fn expand(value: &str, cwd: &Path) -> PathBuf {
    if value == "~" {
        crate::pty::home()
    } else if let Some(rest) = value.strip_prefix("~/") {
        crate::pty::home().join(rest)
    } else {
        cwd.join(value)
    }
}

/// What a word is on disk, from `cwd`: a file, a folder, or neither.
pub fn on_disk(value: &str, cwd: &Path) -> Option<ChipKind> {
    // A network share's word, not known until looked at apart (fsprobe.rs).
    match crate::fsprobe::meta(&expand(value, cwd)) {
        crate::fsprobe::Meta::Dir => Some(ChipKind::Folder),
        crate::fsprobe::Meta::File => Some(ChipKind::File),
        _ => None,
    }
}

/// The line typed at a pane's prompt, as its screen shows it now.
#[derive(Clone, Debug, Default)]
pub struct PromptLine {
    pub text: Vec<char>,
    /// Each character's cell: row (from the top of the scrollback) and
    /// column.
    pub cells: Vec<(u64, u16)>,
    /// Where the cursor is in it.
    pub cursor: usize,
    pub chips: Vec<Chip>,
}

/// A key on the line, as it meets a chip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Press {
    Left,
    Right,
    // (Off for now: no key makes it; see prompt_key.)
    #[allow(dead_code)]
    Backspace,
}

/// What a key at a chip's edge becomes: the cursor moved over the whole
/// chip (that many ← or →, as the shell takes them), or the chip picked.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Does {
    Left(usize),
    Right(usize),
    Pick(usize),
}

/// What `key` does with the cursor at `cursor` among `chips`: ← right
/// after a chip jumps it, → right before one jumps it, Backspace right
/// after one picks it. Anything else is the shell's as it is.
pub fn chip_key(chips: &[Chip], cursor: usize, key: Press) -> Option<Does> {
    match key {
        Press::Left => chips.iter().find(|c| c.end == cursor).map(|c| Does::Left(c.end - c.start)),
        Press::Right => chips.iter().find(|c| c.start == cursor).map(|c| Does::Right(c.end - c.start)),
        Press::Backspace => chips.iter().position(|c| c.end == cursor).map(Does::Pick),
    }
}

/// A word quoted for the pane's shell, to be typed at its prompt: as it
/// is when it needs nothing; else in single quotes, a `~/` before them
/// kept out so it still means home. In tcsh a `!` is history even in
/// single quotes, so it goes as `\!` outside them; bash's and zsh's
/// single quotes keep `!` and `$` as they are. fish escapes in its own.
pub fn quote_for(shell: &str, s: &str) -> String {
    let safe = |c: char| c.is_ascii_alphanumeric() || "/._-~+:@%,=".contains(c) || (!c.is_ascii() && !c.is_whitespace());
    if !s.is_empty() && s.chars().all(safe) {
        return s.to_string();
    }
    if let Some(rest) = s.strip_prefix("~/").filter(|r| !r.is_empty()) {
        return format!("~/{}", quote_for(shell, rest));
    }
    let name = shell.rsplit('/').next().unwrap_or(shell).trim_start_matches('-');
    if name.ends_with("csh") {
        format!("'{}'", s.replace('\'', "'\\''").replace('!', "'\\!'"))
    } else if name == "fish" {
        format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'"))
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

/// Query parameters that only say where a link was found.
pub fn is_tracker(key: &str) -> bool {
    key.starts_with("utm_") || matches!(key, "fbclid" | "gclid" | "gclsrc" | "dclid" | "msclkid" | "mc_cid" | "mc_eid" | "igshid" | "yclid")
}

/// A link taken apart: before its `?`, its parameters, and its `#...`.
pub fn split_url(url: &str) -> (String, Vec<(String, String)>, String) {
    let (rest, frag) = match url.split_once('#') {
        Some((r, f)) => (r, format!("#{f}")),
        None => (url, String::new()),
    };
    let Some((base, query)) = rest.split_once('?') else { return (rest.to_string(), Vec::new(), frag) };
    let params = query
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|p| match p.split_once('=') {
            Some((k, v)) => (k.to_string(), v.to_string()),
            None => (p.to_string(), String::new()),
        })
        .collect();
    (base.to_string(), params, frag)
}

/// A link put back together from its parts, the parameters not kept left
/// out.
pub fn join_url(base: &str, params: &[(String, String, bool)], frag: &str) -> String {
    let kept: Vec<String> = params.iter().filter(|p| p.2).map(|(k, v, _)| if v.is_empty() { k.clone() } else { format!("{k}={v}") }).collect();
    if kept.is_empty() {
        format!("{base}{frag}")
    } else {
        format!("{base}?{}{frag}", kept.join("&"))
    }
}

/// A link without its trackers.
pub fn strip_trackers(url: &str) -> String {
    let (base, params, frag) = split_url(url);
    let params: Vec<(String, String, bool)> = params.into_iter().map(|(k, v)| (k.clone(), v, !is_tracker(&k))).collect();
    join_url(&base, &params, &frag)
}

/// A path as typed split at its last slash: the folder part, with the
/// slash, and the name after it.
pub fn split_path(s: &str) -> (&str, &str) {
    match s.rfind('/') {
        Some(i) => (&s[..=i], &s[i + 1..]),
        None => ("", s),
    }
}

/// A folder as a person writes it: home as `~`.
pub(super) fn tilde(dir: &Path) -> String {
    match dir.strip_prefix(crate::pty::home()) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => dir.display().to_string(),
    }
}

/// When a file changed, as a row says it.
fn when(age: Duration) -> String {
    match age.as_secs() / 86400 {
        0 => "today".into(),
        1 => "yesterday".into(),
        d if d < 60 => format!("{d} days ago"),
        d => format!("{} months ago", d / 30),
    }
}

/// A file beside the chip's, as its flyout lists it.
#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub dir: bool,
    /// Its size and when it changed, or "folder".
    pub meta: String,
}

/// The files in folder `dir`, by name; hidden ones only when `stem`
/// starts with a dot; narrowed to those with `stem` in their name when
/// `filter`, those starting with it first.
pub fn listing(dir: &Path, stem: &str, filter: bool) -> Vec<Entry> {
    // Not a network share's folder (fsprobe.rs): not listed.
    let Some(read) = crate::fsprobe::local_dir(dir) else { return Vec::new() };
    let now = std::time::SystemTime::now();
    let q = stem.to_lowercase();
    let mut out: Vec<(u8, Entry)> = read
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') && !stem.starts_with('.') {
                return None;
            }
            let n = name.to_lowercase();
            let rank = if !filter || q.is_empty() || n.starts_with(&q) {
                0
            } else if n.contains(&q) {
                1
            } else {
                return None;
            };
            let meta = std::fs::metadata(e.path()).ok()?;
            let dir = meta.is_dir();
            let age = meta.modified().ok().and_then(|m| now.duration_since(m).ok()).unwrap_or_default();
            let meta = if dir { "folder".to_string() } else { format!("{} · {}", super::transfers::size(meta.len()), when(age)) };
            Some((rank, Entry { name, dir, meta }))
        })
        .collect();
    out.sort_by(|a, b| {
        a.0.cmp(&b.0).then_with(|| {
            if a.1.name.is_ascii() && b.1.name.is_ascii() {
                a.1.name.bytes().map(|c| c.to_ascii_lowercase()).cmp(b.1.name.bytes().map(|c| c.to_ascii_lowercase()))
            } else {
                a.1.name.to_lowercase().cmp(&b.1.name.to_lowercase())
            }
        })
    });
    out.into_iter().map(|(_, e)| e).collect()
}

/// The panel under the prompt for a chip picked: a field with its whole
/// text, and a list (a path's neighbours, a link's parameters).
#[derive(Clone, Debug, Default)]
pub struct Flyout {
    pub field: crate::field::TextField,
    /// Nothing done in it yet: Backspace still deletes the chip.
    pub fresh: bool,
    /// The list narrowed to the name typed: once it is typed.
    pub filter: bool,
    pub rows: Vec<Entry>,
    pub selected: Option<usize>,
    pub first: usize,
    /// A link's parts: before its `?`, its parameters (and whether each
    /// is kept), its `#...`; whether they are shown, and which is picked.
    pub base: String,
    pub params: Vec<(String, String, bool)>,
    pub frag: String,
    pub params_open: bool,
    pub param_sel: Option<usize>,
    /// The pane's folder, for a relative path; none on another machine.
    pub cwd: Option<PathBuf>,
}

/// Rows of a flyout's list shown at once.
const SHOWN: usize = 8;

impl Flyout {
    pub fn new(value: &str, cwd: Option<PathBuf>) -> Flyout {
        let mut f = Flyout { fresh: true, cwd, ..Default::default() };
        if is_url(value) {
            let (base, params, frag) = split_url(value);
            f.base = base;
            f.params = params.into_iter().map(|(k, v)| (k.clone(), v, !is_tracker(&k))).collect();
            f.frag = frag;
            f.field = crate::field::TextField::new(&strip_trackers(value));
        } else {
            f.field = crate::field::TextField::new(value);
            f.relist();
            // The chip's own file picked in the list, to show where it is.
            let (_, stem) = split_path(value.trim_end_matches('/'));
            f.selected = f.rows.iter().position(|e| e.name == stem);
            f.first = f.selected.map_or(0, |s| s.saturating_sub(SHOWN - 1));
        }
        f
    }

    pub fn is_link(&self) -> bool {
        is_url(&self.field.string())
    }

    /// The folder the field's path is in, as typed and whole.
    pub fn folder(&self) -> Option<(String, PathBuf)> {
        let text = self.field.string();
        let cwd = self.cwd.as_ref()?;
        // A folder's chip, "sub": the files beside it, in its parent.
        let (prefix, _) = split_path(if self.filter { &text } else { text.trim_end_matches('/') });
        let dir = if prefix.is_empty() { cwd.clone() } else { expand(prefix, cwd) };
        Some((prefix.to_string(), dir))
    }

    /// The list made again from what the field says.
    pub fn relist(&mut self) {
        let text = self.field.string();
        self.rows = match self.folder() {
            Some((_, dir)) if !is_url(&text) => {
                let (_, stem) = split_path(&text);
                listing(&dir, stem, self.filter)
            }
            _ => Vec::new(),
        };
    }

    /// The field changed by a key: the list narrowed, or a link's
    /// parameters read from it again.
    pub fn changed(&mut self) {
        self.fresh = false;
        let text = self.field.string();
        if is_url(&text) {
            let (base, params, frag) = split_url(&text);
            self.base = base;
            self.params = params.into_iter().map(|(k, v)| (k.clone(), v, !is_tracker(&k))).collect();
            self.frag = frag;
            self.rows.clear();
            self.selected = None;
            self.param_sel = None;
        } else {
            self.params.clear();
            self.filter = true;
            self.relist();
            self.selected = (!self.rows.is_empty()).then_some(0);
            self.first = 0;
        }
    }

    /// ↑ or ↓: the next row picked, and put in the field.
    pub fn step(&mut self, down: bool) {
        self.fresh = false;
        if self.is_link() {
            if !self.params_open || self.params.is_empty() {
                return;
            }
            let n = self.params.len();
            self.param_sel = Some(match (self.param_sel, down) {
                (None, _) => 0,
                (Some(i), true) => (i + 1).min(n - 1),
                (Some(i), false) => i.saturating_sub(1),
            });
            return;
        }
        if self.rows.is_empty() {
            return;
        }
        let n = self.rows.len();
        let i = match (self.selected, down) {
            (None, _) => 0,
            (Some(i), true) => (i + 1).min(n - 1),
            (Some(i), false) => i.saturating_sub(1),
        };
        self.selected = Some(i);
        self.first = self.first.min(i).max((i + 1).saturating_sub(SHOWN));
        if let Some((prefix, _)) = self.folder() {
            let name = self.rows[i].name.clone();
            self.field = crate::field::TextField::new(&format!("{prefix}{name}"));
        }
    }

    /// Tab: a link's parameters shown or folded; a folder picked gone
    /// into, a file picked taken into the field.
    pub fn tab(&mut self) {
        self.fresh = false;
        if self.is_link() {
            self.params_open = !self.params_open;
            self.param_sel = None;
            return;
        }
        let (Some(i), Some((prefix, _))) = (self.selected, self.folder()) else { return };
        let Some(e) = self.rows.get(i).cloned() else { return };
        if e.dir {
            self.field = crate::field::TextField::new(&format!("{prefix}{}/", e.name));
            self.filter = true;
            self.relist();
            self.selected = (!self.rows.is_empty()).then_some(0);
            self.first = 0;
        } else {
            self.field = crate::field::TextField::new(&format!("{prefix}{}", e.name));
        }
    }

    /// Space on a parameter: kept or dropped.
    pub fn toggle_param(&mut self) -> bool {
        let Some(i) = self.param_sel.filter(|_| self.params_open && self.is_link()) else { return false };
        if let Some(p) = self.params.get_mut(i) {
            p.2 = !p.2;
        }
        self.field = crate::field::TextField::new(&join_url(&self.base, &self.params, &self.frag));
        true
    }

    /// What Enter puts on the line, unquoted: the link without what is
    /// dropped; the path typed, else the file picked for what was typed.
    pub fn value(&self) -> String {
        let text = self.field.string();
        if is_url(&text) {
            return join_url(&self.base, &self.params, &self.frag);
        }
        let there = self.cwd.as_ref().is_some_and(|cwd| crate::fsprobe::exists(&expand(&text, cwd)));
        match (there, self.selected.and_then(|i| self.rows.get(i)), self.folder()) {
            (false, Some(e), Some((prefix, _))) => format!("{prefix}{}", e.name),
            _ => text,
        }
    }
}

/// Whether an @ typed after `before` (the line up to the cursor) opens
/// its list: only where a word starts, at the line's start or after a
/// space. One inside a word (jj@skyfall, logo@2x.png) is text.
pub fn at_opens(before: &[char]) -> bool {
    before.last().is_none_or(|c| c.is_whitespace())
}

/// How well `q` matches `s`: its start (0), in it (1), its letters in
/// order (2), or not at all. Without minding case.
pub fn fuzzy(q: &str, s: &str) -> Option<u8> {
    if q.is_ascii() && s.is_ascii() {
        let qb = q.as_bytes();
        let sb = s.as_bytes();
        if qb.is_empty() {
            return Some(0);
        }
        if sb.len() < qb.len() {
            return None;
        }
        if sb[..qb.len()].eq_ignore_ascii_case(qb) {
            return Some(0);
        }
        let first = qb[0].to_ascii_lowercase();
        let end = sb.len() - qb.len();
        for i in 1..=end {
            if sb[i].to_ascii_lowercase() == first && sb[i + 1..i + qb.len()].eq_ignore_ascii_case(&qb[1..]) {
                return Some(1);
            }
        }
        let mut si = 0usize;
        for &qc in qb {
            let ql = qc.to_ascii_lowercase();
            let mut found = false;
            while si < sb.len() {
                if sb[si].to_ascii_lowercase() == ql {
                    si += 1;
                    found = true;
                    break;
                }
                si += 1;
            }
            if !found {
                return None;
            }
        }
        return Some(2);
    }
    let (q, s) = (q.to_lowercase(), s.to_lowercase());
    if s.starts_with(&q) {
        return Some(0);
    }
    if s.contains(&q) {
        return Some(1);
    }
    let mut it = s.chars();
    q.chars().all(|c| it.any(|x| x == c)).then_some(2)
}

#[inline(always)]
fn is_sep_byte(b: u8) -> bool {
    const SEP_MASK: u64 = (1u64 << (b' ' - b' '))
        | (1u64 << (b'-' - b' '))
        | (1u64 << (b'.' - b' '))
        | (1u64 << (b'/' - b' '))
        | (1u64 << (b'_' - b' '));
    let d = b.wrapping_sub(b' ');
    d < 64 && ((SEP_MASK >> d) & 1) != 0
}

/// Fast zero-alloc ASCII fzf alignment & score. `q_lower` must be pre-lowercased
/// ASCII with whitespace removed, and `q_mask[i] = if q_lower[i].is_ascii_lowercase() { 0x20 } else { 0 }`.
/// When `already_matched` is true, skips the initial forward subsequence rejection pass.
/// Writes hit indices into `hits_out` if `Some`.
#[inline]
fn fz_ascii_impl(q_lower: &[u8], q_mask: &[u8], s: &[u8], already_matched: bool, mut hits_out: Option<&mut Vec<usize>>) -> Option<i32> {
    let qn = q_lower.len();
    let sn = s.len();
    if qn == 0 {
        return Some(-(sn as i32) / 8);
    }
    if qn > sn {
        return None;
    }
    if !already_matched {
        // Fast forward subsequence rejection (rejects ~95%+ of paths in ~15 ns, zero alloc).
        let mut qi = 0usize;
        for &b in s {
            if (b | q_mask[qi]) == q_lower[qi] {
                qi += 1;
                if qi == qn {
                    break;
                }
            }
        }
        if qi < qn {
            return None;
        }
    }
    // Single reverse pass computes rightmost valid index for each query char (O(1) rest_ok!).
    let mut last_pos = [0usize; 64];
    let mut last_pos_heap;
    let last_slice: &mut [usize] = if qn <= 64 {
        &mut last_pos[..qn]
    } else {
        last_pos_heap = vec![0usize; qn];
        &mut last_pos_heap
    };
    let mut rqi = qn;
    for i in (0..sn).rev() {
        if (s[i] | q_mask[rqi - 1]) == q_lower[rqi - 1] {
            rqi -= 1;
            last_slice[rqi] = i;
            if rqi == 0 {
                break;
            }
        }
    }
    if let Some(out) = hits_out.as_deref_mut() {
        out.clear();
        out.reserve(qn);
    }
    // Find where the basename starts (after last non-trailing '/').
    let trimmed_len = {
        let mut n = sn;
        while n > 0 && s[n - 1] == b'/' {
            n -= 1;
        }
        n
    };
    let name_at = s[..trimmed_len].iter().rposition(|&b| b == b'/').map_or(0, |i| i + 1);

    let mut score = 0i32;
    let mut last: Option<usize> = None;
    let mut pos = 0usize;
    for qi in 0..qn {
        let c = q_lower[qi];
        let cm = q_mask[qi];
        // Largest index j allowed so that q_lower[qi+1..] still fits in s[j+1..].
        let max_j = if qi + 1 < qn { last_slice[qi + 1] } else { sn };
        let at = if let Some(l) = last {
            let nxt = l + 1;
            if nxt < max_j && (s[nxt] | cm) == c {
                Some(nxt)
            } else {
                None
            }
        } else {
            None
        }
        .or_else(|| {
            (pos..max_j).find(|&j| {
                (s[j] | cm) == c
                    && (j == 0 || is_sep_byte(s[j - 1]) || (s[j].is_ascii_uppercase() && s[j - 1].is_ascii_lowercase()))
            })
        })
        .or_else(|| (pos..max_j).find(|&j| (s[j] | cm) == c))?;

        if let Some(out) = hits_out.as_deref_mut() {
            out.push(at);
        }
        score += 16;
        if at == 0 || is_sep_byte(s[at - 1]) {
            score += 10;
        }
        match last {
            Some(l) if l + 1 == at => score += 8,
            Some(l) => score -= ((at - l) as i32).min(12),
            None => {}
        }
        if at >= name_at {
            score += 6;
        }
        last = Some(at);
        pos = at + 1;
    }
    Some(score - sn as i32 / 8)
}

#[inline]
fn prepare_ascii_query(q: &str, qbuf: &mut [u8; 64], mbuf: &mut [u8; 64]) -> Option<usize> {
    if q.len() > 64 {
        return None;
    }
    let mut n = 0;
    for &b in q.as_bytes() {
        if !b.is_ascii_whitespace() {
            let lo = b.to_ascii_lowercase();
            qbuf[n] = lo;
            mbuf[n] = if lo.is_ascii_lowercase() { 0x20 } else { 0x00 };
            n += 1;
        }
    }
    Some(n)
}

/// Where `q`'s letters fall in `s`, fzf's way: in order, case not
/// minded; each where it runs on from the last, else where a part starts
/// (after / . - _ or a space, or a capital after a small letter), else
/// the first it can be, so long as the rest still follow. None when they
/// are not all there.
pub fn fz_align(q: &str, s: &str) -> Option<Vec<usize>> {
    if q.is_ascii() && s.is_ascii() {
        let mut qbuf = [0u8; 64];
        let mut mbuf = [0u8; 64];
        let (qheap, mheap);
        let (q_lower, q_mask): (&[u8], &[u8]) = if let Some(n) = prepare_ascii_query(q, &mut qbuf, &mut mbuf) {
            (&qbuf[..n], &mbuf[..n])
        } else {
            qheap = q.bytes().filter(|b| !b.is_ascii_whitespace()).map(|b| b.to_ascii_lowercase()).collect::<Vec<_>>();
            mheap = qheap.iter().map(|&b| if b.is_ascii_lowercase() { 0x20 } else { 0x00 }).collect::<Vec<_>>();
            (&qheap, &mheap)
        };
        let mut out = Vec::new();
        fz_ascii_impl(q_lower, q_mask, s.as_bytes(), false, Some(&mut out))?;
        return Some(out);
    }
    let q: Vec<char> = q.to_lowercase().chars().filter(|c| !c.is_whitespace()).collect();
    let orig: Vec<char> = s.chars().collect();
    let t: Vec<char> = s.to_lowercase().chars().collect();
    if t.len() != orig.len() {
        return None;
    }
    let starts = |i: usize| i == 0 || "/.-_ ".contains(t[i - 1]) || (orig[i].is_uppercase() && orig[i - 1].is_lowercase());
    let rest_ok = |qi: usize, from: usize| {
        let mut it = t.iter().skip(from);
        q[qi..].iter().all(|c| it.any(|x| x == c))
    };
    let mut out: Vec<usize> = Vec::with_capacity(q.len());
    let mut pos = 0;
    for qi in 0..q.len() {
        let c = q[qi];
        let on = out.last().map(|l| l + 1).filter(|&j| j < t.len() && t[j] == c && rest_ok(qi + 1, j + 1));
        let at = on
            .or_else(|| (pos..t.len()).find(|&j| t[j] == c && starts(j) && rest_ok(qi + 1, j + 1)))
            .or_else(|| (pos..t.len()).find(|&j| t[j] == c))?;
        out.push(at);
        pos = at + 1;
    }
    Some(out)
}

/// fzf's way of matching: `q`'s letters in order anywhere in `s` (as
/// fz_align places them), scored higher where they start a part, run
/// together, or fall in the name; None when they are not all there.
pub fn fz(q: &str, s: &str) -> Option<i32> {
    if q.is_ascii() && s.is_ascii() {
        let mut qbuf = [0u8; 64];
        let mut mbuf = [0u8; 64];
        let (qheap, mheap);
        let (q_lower, q_mask): (&[u8], &[u8]) = if let Some(n) = prepare_ascii_query(q, &mut qbuf, &mut mbuf) {
            (&qbuf[..n], &mbuf[..n])
        } else {
            qheap = q.bytes().filter(|b| !b.is_ascii_whitespace()).map(|b| b.to_ascii_lowercase()).collect::<Vec<_>>();
            mheap = qheap.iter().map(|&b| if b.is_ascii_lowercase() { 0x20 } else { 0x00 }).collect::<Vec<_>>();
            (&qheap, &mheap)
        };
        return fz_ascii_impl(q_lower, q_mask, s.as_bytes(), false, None);
    }
    let hits = fz_align(q, s)?;
    let t: Vec<char> = s.to_lowercase().chars().collect();
    let name_at = s.trim_end_matches('/').rfind('/').map_or(0, |i| s[..=i].chars().count());
    let mut score = 0;
    let mut last: Option<usize> = None;
    for &i in &hits {
        score += 16;
        if i == 0 || "/.-_ ".contains(t[i - 1]) {
            score += 10;
        }
        match last {
            Some(l) if l + 1 == i => score += 8,
            Some(l) => score -= ((i - l) as i32).min(12),
            None => {}
        }
        if i >= name_at {
            score += 6;
        }
        last = Some(i);
    }
    Some(score - t.len() as i32 / 8)
}
/// Folders a walk below never goes into: what is not yours, or is made.
const DEEP_SKIP: &[&str] = &["node_modules", "target", "__pycache__", "venv", "site-packages", "build", "dist"];
/// The most a walk below takes in, and how deep it goes.
const DEEP_MOST: usize = 20000;
const DEEP_LEVELS: usize = 8;

/// What is below `base`, a level at a time (the near first), as paths
/// from it, a folder's with its slash; not hidden ones, not followed
/// links, not what DEEP_SKIP names; at most DEEP_MOST.
pub fn walk_below(base: &Path) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    let mut level: Vec<(PathBuf, String)> = vec![(base.to_path_buf(), String::new())];
    for _ in 0..DEEP_LEVELS {
        let mut next = Vec::new();
        for (dir, rel) in level {
            let Some(rd) = crate::fsprobe::local_dir(&dir) else { continue };
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().to_string();
                if name.starts_with('.') {
                    continue;
                }
                let Ok(ft) = e.file_type() else { continue };
                let path = format!("{rel}{name}");
                if ft.is_dir() {
                    out.push((format!("{path}/"), true));
                    if !DEEP_SKIP.contains(&name.as_str()) {
                        next.push((e.path(), format!("{path}/")));
                    }
                } else {
                    out.push((path, false));
                }
                if out.len() >= DEEP_MOST {
                    return out;
                }
            }
        }
        if next.is_empty() {
            break;
        }
        level = next;
    }
    out
}

/// Single-entry AVX2/SSE2 subsequence filter for `deep_offers`: pre-broadcasts
/// all query chars once, scans each path at 32B/16B per op with overlapping tail loads,
/// and only checks `/` + `is_ascii()` + `fz_ascii_impl(..., true, None)` on the ~2-5%
/// of paths that pass the subsequence test.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn deep_offers_filter_avx2<'a>(
    typed: &str,
    q_lower: &[u8],
    q_mask: &[u8],
    below: &'a [(String, bool)],
) -> Vec<(i32, usize, &'a (String, bool))> {
    use std::arch::x86_64::*;
    let qn = q_lower.len();
    let mut vq256 = [_mm256_setzero_si256(); 16];
    let mut vm256 = [_mm256_setzero_si256(); 16];
    let mut vq128 = [_mm_setzero_si128(); 16];
    let mut vm128 = [_mm_setzero_si128(); 16];
    let pre = qn.min(16);
    for k in 0..pre {
        vq256[k] = _mm256_set1_epi8(q_lower[k] as i8);
        vm256[k] = _mm256_set1_epi8(q_mask[k] as i8);
        vq128[k] = _mm_set1_epi8(q_lower[k] as i8);
        vm128[k] = _mm_set1_epi8(q_mask[k] as i8);
    }

    #[inline(always)]
    unsafe fn find_ci_32(ptr: *const u8, len: usize, mut pos: usize, vq: __m256i, vm: __m256i) -> Option<usize> {
        while pos + 32 <= len {
            let v = _mm256_loadu_si256(ptr.add(pos) as *const __m256i);
            let m = _mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_or_si256(v, vm), vq)) as u32;
            if m != 0 {
                return Some(pos + m.trailing_zeros() as usize);
            }
            pos += 32;
        }
        if pos < len {
            let tail = len - 32;
            let off = pos - tail;
            let v = _mm256_loadu_si256(ptr.add(tail) as *const __m256i);
            let m = (_mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_or_si256(v, vm), vq)) as u32) >> off;
            if m != 0 {
                return Some(pos + m.trailing_zeros() as usize);
            }
        }
        None
    }

    #[inline(always)]
    unsafe fn find_ci_16(ptr: *const u8, len: usize, mut pos: usize, vq: __m128i, vm: __m128i) -> Option<usize> {
        while pos + 16 <= len {
            let v = _mm_loadu_si128(ptr.add(pos) as *const __m128i);
            let m = _mm_movemask_epi8(_mm_cmpeq_epi8(_mm_or_si128(v, vm), vq)) as u32;
            if m != 0 {
                return Some(pos + m.trailing_zeros() as usize);
            }
            pos += 16;
        }
        if pos < len {
            let tail = len - 16;
            let off = pos - tail;
            let v = _mm_loadu_si128(ptr.add(tail) as *const __m128i);
            let m = (_mm_movemask_epi8(_mm_cmpeq_epi8(_mm_or_si128(v, vm), vq)) as u32) >> off;
            if m != 0 {
                return Some(pos + m.trailing_zeros() as usize);
            }
        }
        None
    }

    let mut out = Vec::with_capacity(64);
    for e in below {
        let bytes = e.0.as_bytes();
        let len = bytes.len();
        if len < qn {
            continue;
        }
        let ptr = bytes.as_ptr();
        let mut pos = 0usize;
        let mut ok = true;
        if len >= 32 {
            for k in 0..pre {
                let Some(at) = find_ci_32(ptr, len, pos, vq256[k], vm256[k]) else {
                    ok = false;
                    break;
                };
                pos = at + 1;
            }
        } else if len >= 16 {
            for k in 0..pre {
                let Some(at) = find_ci_16(ptr, len, pos, vq128[k], vm128[k]) else {
                    ok = false;
                    break;
                };
                pos = at + 1;
            }
        } else {
            for k in 0..pre {
                let qk = q_lower[k];
                let mk = q_mask[k];
                let mut found = false;
                while pos < len {
                    if (*ptr.add(pos) | mk) == qk {
                        pos += 1;
                        found = true;
                        break;
                    }
                    pos += 1;
                }
                if !found {
                    ok = false;
                    break;
                }
            }
        }
        if !ok {
            continue;
        }
        if qn > pre {
            for k in pre..qn {
                let qk = q_lower[k];
                let mk = q_mask[k];
                let mut found = false;
                while pos < len {
                    if (*ptr.add(pos) | mk) == qk {
                        pos += 1;
                        found = true;
                        break;
                    }
                    pos += 1;
                }
                if !found {
                    ok = false;
                    break;
                }
            }
            if !ok {
                continue;
            }
        }
        // Check '/' only on paths that passed the subsequence match!
        let trim_n = if bytes[len - 1] == b'/' { len - 1 } else { len };
        if !bytes[..trim_n].contains(&b'/') {
            continue;
        }
        let s = if e.0.is_ascii() {
            fz_ascii_impl(q_lower, q_mask, bytes, true, None)
        } else {
            fz(typed, &e.0)
        };
        if let Some(score) = s {
            out.push((score, len, e));
        }
    }
    out
}

/// Those below that match `typed` (two letters or more), the best first,
/// fzf's way: not those in the folder itself (Here has them).
pub fn deep_offers(typed: &str, below: &[(String, bool)]) -> Vec<Offer> {
    if typed.chars().count() < 2 {
        return Vec::new();
    }
    let mut v: Vec<(i32, usize, &(String, bool))> = if typed.is_ascii() {
        let mut qbuf = [0u8; 64];
        let mut mbuf = [0u8; 64];
        let (qheap, mheap);
        let (q_lower, q_mask): (&[u8], &[u8]) = if let Some(n) = prepare_ascii_query(typed, &mut qbuf, &mut mbuf) {
            (&qbuf[..n], &mbuf[..n])
        } else {
            qheap = typed.bytes().filter(|b| !b.is_ascii_whitespace()).map(|b| b.to_ascii_lowercase()).collect::<Vec<_>>();
            mheap = qheap.iter().map(|&b| if b.is_ascii_lowercase() { 0x20 } else { 0x00 }).collect::<Vec<_>>();
            (&qheap, &mheap)
        };
        if q_lower.is_empty() {
            return Vec::new();
        }
        #[cfg(target_arch = "x86_64")]
        if {
            use std::sync::atomic::{AtomicU8, Ordering};
            static AVX2: AtomicU8 = AtomicU8::new(0);
            match AVX2.load(Ordering::Relaxed) {
                1 => false,
                2 => true,
                _ => {
                    let ok = is_x86_feature_detected!("avx2");
                    AVX2.store(if ok { 2 } else { 1 }, Ordering::Relaxed);
                    ok
                }
            }
        } {
            unsafe { deep_offers_filter_avx2(typed, q_lower, q_mask, below) }
        } else {
            let q0 = q_lower[0];
            let m0 = q_mask[0];
            below
                .iter()
                .filter_map(|e| {
                    let bytes = e.0.as_bytes();
                    let first_match = bytes.iter().position(|&b| (b | m0) == q0)?;
                    let mut qi = 1usize;
                    let mut bi = first_match + 1;
                    while qi < q_lower.len() {
                        while bi < bytes.len() && (bytes[bi] | q_mask[qi]) != q_lower[qi] {
                            bi += 1;
                        }
                        if bi >= bytes.len() {
                            return None;
                        }
                        bi += 1;
                        qi += 1;
                    }
                    let trim_n = if bytes.last() == Some(&b'/') { bytes.len() - 1 } else { bytes.len() };
                    if !bytes[..trim_n].contains(&b'/') {
                        return None;
                    }
                    let s = if e.0.is_ascii() { fz_ascii_impl(q_lower, q_mask, bytes, true, None) } else { fz(typed, &e.0) }?;
                    Some((s, e.0.len(), e))
                })
                .collect()
        }
        #[cfg(not(target_arch = "x86_64"))]
        {
            let q0 = q_lower[0];
            let m0 = q_mask[0];
            below
                .iter()
                .filter_map(|e| {
                    let bytes = e.0.as_bytes();
                    let first_match = bytes.iter().position(|&b| (b | m0) == q0)?;
                    let mut qi = 1usize;
                    let mut bi = first_match + 1;
                    while qi < q_lower.len() {
                        while bi < bytes.len() && (bytes[bi] | q_mask[qi]) != q_lower[qi] {
                            bi += 1;
                        }
                        if bi >= bytes.len() {
                            return None;
                        }
                        bi += 1;
                        qi += 1;
                    }
                    let trim_n = if bytes.last() == Some(&b'/') { bytes.len() - 1 } else { bytes.len() };
                    if !bytes[..trim_n].contains(&b'/') {
                        return None;
                    }
                    let s = if e.0.is_ascii() { fz_ascii_impl(q_lower, q_mask, bytes, true, None) } else { fz(typed, &e.0) }?;
                    Some((s, e.0.len(), e))
                })
                .collect()
        }
    } else {
        below.iter().filter(|(p, _)| p.trim_end_matches('/').contains('/')).filter_map(|e| fz(typed, &e.0).map(|s| (s, e.0.len(), e))).collect()
    };
    if v.len() > 40 {
        v.select_nth_unstable_by_key(40, |&(s, n, _)| (-s, n));
        v.truncate(40);
    }
    v.sort_by_key(|&(s, n, _)| (-s, n));
    v.into_iter().map(|(_, _, (p, dir))| Offer { text: p.clone(), kind: if *dir { ChipKind::Folder } else { ChipKind::File }, shown: false, deep: true }).collect()
}

/// A thing @ offers: what it puts on the line (unquoted), and what it is.
#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    pub text: String,
    pub kind: ChipKind,
    /// Seen in a pane (true), or a file in the pane's folder.
    pub shown: bool,
    /// Found in a folder below (fzf's way), not the pane's own.
    pub deep: bool,
}

/// What @ lists for `typed`: those seen in panes, then the pane's own
/// files, each the best matches first, the seen ones also by how new.
pub fn offers(typed: &str, shown: &[Offer], here: &[Offer]) -> Vec<Offer> {
    let pick = |list: &[Offer]| -> Vec<Offer> {
        let mut v: Vec<(u8, usize, Offer)> = list
            .iter()
            .enumerate()
            .filter_map(|(i, o)| {
                let name = o.text.trim_end_matches('/').rsplit('/').next().unwrap_or(&o.text);
                let rank = fuzzy(typed, name).or_else(|| fuzzy(typed, &o.text).map(|r| r.max(1)))?;
                Some((rank, i, o.clone()))
            })
            .collect();
        v.sort_by_key(|(r, i, _)| (*r, *i));
        v.into_iter().map(|(_, _, o)| o).collect()
    };
    let mut out = pick(shown);
    out.extend(pick(here).into_iter().filter(|o| !shown.iter().any(|s| s.text == o.text)));
    out
}

/// Where a chip, or an @, is: on the line at the prompt (the shell's),
/// or on a row of the pane's long-command editor (jot's own text).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    Prompt,
    Editor(usize),
    /// A chip in a pane's output, from its menu's Edit…: Enter copies it.
    Output,
}

/// The list @ opened: what has been typed after it, and what it offers.
#[derive(Clone, Debug)]
pub struct At {
    pub pane: PaneId,
    pub typed: String,
    pub selected: usize,
    pub first: usize,
    pub shown: Vec<Offer>,
    pub here: Vec<Offer>,
    pub place: Place,
    /// The folders gone into with Tab, as typed after the @ ("Downloads/",
    /// "src/app/"): the list is that folder's then.
    pub dir: String,
    /// What is below that folder, walked in a thread (fzf's list).
    pub below: std::sync::Arc<std::sync::Mutex<Vec<(String, bool)>>>,
    /// The folders you have been in (places.rs), each with how much it
    /// counts.
    pub places: Vec<(String, f64)>,
}

/// What is below `base`, walked in a thread into the list given back.
fn walk_in_thread(base: Option<PathBuf>) -> std::sync::Arc<std::sync::Mutex<Vec<(String, bool)>>> {
    let out = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    if let Some(base) = base {
        let o = out.clone();
        std::thread::spawn(move || {
            let all = walk_below(&base);
            if let Ok(mut l) = o.lock() {
                *l = all;
            }
        });
    }
    out
}

/// The folders you have been in, as @ offers them: a path each (its
/// slash after it) and how much it counts; not `cwd` itself.
fn places_now(cwd: Option<&Path>) -> Vec<(String, f64)> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    super::places::load().into_iter().filter(|(_, _, p)| Some(p.as_path()) != cwd).map(|(n, w, p)| (format!("{}/", p.display()), super::places::frecency(n, w, now))).collect()
}

/// The folders you have been in that match `typed` (two letters or
/// more), fzf's way, those that count more a little higher.
pub fn place_offers(typed: &str, places: &[(String, f64)]) -> Vec<Offer> {
    if typed.chars().count() < 2 {
        return Vec::new();
    }
    let mut v: Vec<(f64, &String)> = places.iter().filter_map(|(p, w)| fz(typed, p).map(|s| (s as f64 + (1.0 + w).ln() * 4.0, p))).collect();
    v.sort_by(|a, b| b.0.total_cmp(&a.0));
    v.into_iter().take(20).map(|(_, p)| Offer { text: p.clone(), kind: ChipKind::Folder, shown: false, deep: true }).collect()
}

/// Where `q`'s letters fall in `s`, to be lit in the list.
pub fn fz_hits(q: &str, s: &str) -> Vec<usize> {
    fz_align(q, s).unwrap_or_default()
}

/// Rows of @'s list shown at once.
const AT_SHOWN: usize = 10;

/// A chip picked by Backspace: ringed, its flyout open.
#[derive(Clone, Debug)]
pub struct Picked {
    pub pane: PaneId,
    pub chip: Chip,
    /// Its text on the line, quotes and all.
    pub raw: String,
    /// Where it starts on the screen (row from the top of the scrollback,
    /// column), and the line's last row: the flyout goes under that.
    pub at: (u64, u16),
    pub last_row: u64,
    pub flyout: Flyout,
    /// On the prompt, or a row of the pane's long-command editor; there,
    /// where the flyout goes (left, under, over), as last drawn.
    pub place: Place,
    pub anchor: (i32, i32, i32),
}

/// What jot keeps of the prompt's chips.
#[derive(Default)]
pub struct State {
    pub picked: Option<Picked>,
    /// Path mode on a chip (pathmode.rs), and the path last passed at its
    /// speed bump (pane, where it starts, its text): ⌫ deletes there as
    /// usual until it changes.
    pub path: Option<super::pathmode::PathMode>,
    pub passed: Option<(PaneId, (u64, u16), String)>,
    /// An @ typed where a word starts: its list open.
    pub at: Option<At>,
    /// The chips found on the editor's rows, by their text.
    ed_found: HashMap<String, Vec<Chip>>,
    /// Where the flyout was last drawn, and its Copy button (from the
    /// output), for a click.
    pub flyout_at: Option<Rect>,
    pub copy_at: Option<Rect>,
    /// The chips found last, a pane's line at a time: a word looked for
    /// on disk once, not each frame.
    found: HashMap<PaneId, (String, Vec<Chip>)>,
    /// The spans each pane's chips were last drawn on: when they change,
    /// the pane is drawn again whole, so none is left behind.
    drawn: HashMap<PaneId, Vec<(Span, bool)>>,
}

impl App {
    /// The line at pane `id`'s prompt with its chips, when there are to
    /// be any: the setting on, the shell marking its prompts, at one, no
    /// full-screen program up, the prompt as it was drawn.
    pub(super) fn prompt_read(&mut self, id: PaneId) -> Option<PromptLine> {
        if !self.config.prompt_chips {
            return None;
        }
        let p = self.panes.get(&id)?;
        if !p.shell.marked || !p.shell.at_prompt || p.term.alt_screen() {
            return None;
        }
        let (x0, r0) = p.shell.prompt_end?;
        let (cx, crow) = p.term.cursor_now();
        if crow < r0 || (crow == r0 && cx < x0) || crow > r0 + 30 {
            return None;
        }
        let cols = p.cols;
        let mut chars = Vec::new();
        p.term.screen_row_chars(r0, cols, &mut chars);
        let shown: String = chars.iter().take(x0 as usize).copied().collect();
        if shown.trim_end() != p.shell.prompt_shown.trim_end() {
            return None;
        }
        let mut line = PromptLine::default();
        let mut row = r0;
        loop {
            if row != r0 {
                p.term.screen_row_chars(row, cols, &mut chars);
            }
            let from = if row == r0 { x0 as usize } else { 0 };
            for (x, &ch) in chars.iter().enumerate().skip(from) {
                line.text.push(ch);
                line.cells.push((row, x as u16));
            }
            // The line goes on in the next row: the cursor is there, or this
            // one is full to its edge.
            let full = chars.last().is_some_and(|&c| c != ' ');
            if row >= crow && !full || row > crow + 4 || chars.is_empty() {
                break;
            }
            row += 1;
        }
        line.cursor = line.cells.iter().position(|&(r, x)| r == crow && x == cx).unwrap_or(line.text.len());
        let end = line.text.iter().rposition(|c| *c != ' ').map_or(0, |i| i + 1).max(line.cursor);
        line.text.truncate(end);
        line.cells.truncate(end);
        let text: String = line.text.iter().collect();
        if let Some((was, chips)) = self.pchips.found.get(&id) {
            if *was == text {
                line.chips = chips.clone();
                return Some(line);
            }
        }
        let p = self.panes.get(&id)?;
        let remote = self.away(id);
        let cwd = p.pty.cwd();
        // On another machine its files are not here to look at: a word with
        // a slash is taken for a path there, as written.
        line.chips = find_chips(&line.text, &mut |v| match (&cwd, remote) {
            (_, true) => (v.contains('/') && !v.chars().all(|c| c == '/' || c == '.')).then_some(if v.ends_with('/') { ChipKind::Folder } else { ChipKind::File }),
            (Some(cwd), false) => on_disk(v, cwd),
            (None, false) => None,
        });
        self.pchips.found.insert(id, (text, line.chips.clone()));
        Some(line)
    }

    /// The cells of pane `id`'s prompt chips, a span a row, and whether
    /// each is the one picked (ringed). Their being other than last drawn
    /// has the pane drawn whole.
    pub(super) fn prompt_chip_spans(&mut self, id: PaneId) -> Vec<(Span, bool)> {
        let line = self.prompt_read(id);
        let picked = self.prompt_picked(id);
        let mut out: Vec<(Span, bool)> = Vec::new();
        if let (Some(line), Some(p)) = (&line, self.panes.get(&id)) {
            let (_, offset, len) = p.term.scrollbar();
            for (i, chip) in line.chips.iter().enumerate() {
                let ring = picked == Some(i);
                let mut spans: Vec<Span> = Vec::new();
                for &(row, x) in &line.cells[chip.start..chip.end.min(line.cells.len())] {
                    if row < offset || row >= offset + len {
                        continue;
                    }
                    let y = (row - offset) as i32;
                    match spans.last_mut() {
                        Some(s) if s.y == y && s.x1 + 1 == x => s.x1 = x,
                        _ => spans.push(Span { y, x0: x, x1: x }),
                    }
                }
                out.extend(spans.into_iter().map(|s| (s, ring)));
            }
        }
        let was = self.pchips.drawn.get(&id);
        let same = match was {
            Some(w) => w.len() == out.len() && w.iter().zip(&out).all(|(a, b)| a.1 == b.1 && (a.0.y, a.0.x0, a.0.x1) == (b.0.y, b.0.x0, b.0.x1)),
            None => out.is_empty(),
        };
        if !same {
            if let Some(p) = self.panes.get_mut(&id) {
                p.full = true;
            }
            self.pchips.drawn.insert(id, out.clone());
        }
        out
    }

    /// Which of pane `id`'s chips is picked, ringed for its flyout.
    pub(super) fn prompt_picked(&self, id: PaneId) -> Option<usize> {
        let p = self.pchips.picked.as_ref().filter(|p| p.pane == id && p.place == Place::Prompt)?;
        let (_, chips) = self.pchips.found.get(&id)?;
        chips.iter().position(|c| c.start == p.chip.start && c.end == p.chip.end)
    }

    /// The setting turned off: every chip, and all open for them, gone.
    pub(super) fn prompt_chips_off(&mut self) {
        self.pchips = State::default();
    }

    /// The same key `n` times to pane `id`'s shell, as its terminal
    /// sends it (← is ESC [ D, or ESC O D in application mode).
    pub(super) fn send_key_times(&mut self, id: PaneId, code: KeyCode, n: usize) {
        let Some(p) = self.panes.get_mut(&id) else { return };
        let one = p.term.encode_key(crate::keys::ghostty(code), 0, sys::GHOSTTY_KEY_ACTION_PRESS, "", 0);
        p.pty.write(&one.repeat(n));
        // What is on the line is no longer followed key by key.
        p.shell.line = None;
    }

    /// Text typed to pane `id`'s shell, as if by hand.
    pub(super) fn send_text(&mut self, id: PaneId, text: &str) {
        let Some(p) = self.panes.get_mut(&id) else { return };
        p.pty.write(text.as_bytes());
        p.shell.line = None;
    }

    /// The picked chip let go of, nothing changed.
    pub(super) fn prompt_unpick(&mut self) {
        if let Some(p) = self.pchips.picked.take() {
            if let Some(pane) = self.panes.get_mut(&p.pane) {
                pane.full = true;
            }
            self.full = true;
            self.redraw();
        }
    }

    /// A key at pane `id`'s prompt, before the shell has it: on a chip's
    /// edge, it becomes the shell's own keys for the whole chip. True
    /// when it was taken here.
    pub(super) fn prompt_key(&mut self, id: PaneId, code: KeyCode) -> bool {
        let plain = !self.mods.control_key() && !self.mods.alt_key() && !self.mods.super_key() && !self.mods.shift_key();
        if self.pchips.picked.is_some() {
            self.prompt_unpick();
        }
        // Backspace right after a path: path mode's speed bump (pathmode.rs).
        if code == KeyCode::Backspace && plain {
            return match self.path_bump(id) {
                Ok(()) => true,
                // Why not, in the debug log (jot debug on).
                Err(why) => {
                    crate::debuglog::log(format!("path mode: ⌫ not taken: {why}"));
                    false
                }
            };
        }
        let press = match code {
            KeyCode::ArrowLeft => Press::Left,
            KeyCode::ArrowRight => Press::Right,
            // Backspace right after a chip picked it, its flyout open: off
            // for now (the user, 2026-12-16: annoying; to come back done
            // properly). Its code stays (chip_key's Press::Backspace).
            // KeyCode::Backspace => Press::Backspace,
            _ => return false,
        };
        if !plain {
            return false;
        }
        let Some(line) = self.prompt_read(id) else { return false };
        match chip_key(&line.chips, line.cursor, press) {
            Some(Does::Left(n)) => self.send_key_times(id, KeyCode::ArrowLeft, n),
            Some(Does::Right(n)) => self.send_key_times(id, KeyCode::ArrowRight, n),
            Some(Does::Pick(i)) => {
                let chip = line.chips[i].clone();
                let raw: String = line.text[chip.start..chip.end].iter().collect();
                let at = line.cells[chip.start];
                let last_row = line.cells.last().map_or(at.0, |c| c.0);
                let remote = self.away(id);
                let cwd = self.panes.get(&id).and_then(|p| p.pty.cwd()).filter(|_| !remote);
                let flyout = Flyout::new(&chip.value, cwd);
                self.pchips.picked = Some(Picked { pane: id, chip, raw, at, last_row, flyout, place: Place::Prompt, anchor: (0, 0, 0) });
                if let Some(p) = self.panes.get_mut(&id) {
                    p.full = true;
                }
                self.full = true;
            }
            None => return false,
        }
        self.redraw();
        true
    }

    /// Whether a chip's flyout is open: the keys are its.
    pub(super) fn flyout_open(&self) -> bool {
        self.pchips.picked.is_some()
    }

    /// A key to the flyout: Esc leaves it, nothing changed; Backspace, if
    /// nothing was done in it, deletes the chip; Enter puts what it says
    /// in the chip's place; ↑ ↓ pick, Tab goes into a folder or unfolds a
    /// link's parameters, Space keeps or drops one; the rest edit the
    /// field.
    pub(super) fn flyout_key(&mut self, event: &winit::event::KeyEvent) {
        let PhysicalKey::Code(code) = event.physical_key else { return };
        let Some(picked) = self.pchips.picked.as_ref() else { return };
        let id = picked.pane;
        let plain = !self.mods.control_key() && !self.mods.alt_key() && !self.mods.super_key();
        match code {
            KeyCode::Escape => return self.prompt_unpick(),
            // The field already empty: Backspace deletes the chip, as Enter
            // with nothing in it does.
            KeyCode::Backspace if plain && picked.flyout.field.text.is_empty() && picked.place != Place::Output => {
                let (n, place, start) = (picked.chip.end - picked.chip.start, picked.place, picked.chip.start);
                self.pchips.picked = None;
                match place {
                    Place::Prompt => self.send_key_times(id, KeyCode::Backspace, n),
                    Place::Editor(row) => self.editor_replace(id, row, start, n, ""),
                    Place::Output => {}
                }
                self.full = true;
                return self.redraw();
            }
            KeyCode::Enter | KeyCode::NumpadEnter => return self.flyout_take(),
            KeyCode::ArrowUp | KeyCode::ArrowDown if plain => {
                if let Some(p) = self.pchips.picked.as_mut() {
                    p.flyout.step(code == KeyCode::ArrowDown);
                }
            }
            KeyCode::Tab if plain => {
                if let Some(p) = self.pchips.picked.as_mut() {
                    p.flyout.tab();
                }
            }
            _ => {
                if code == KeyCode::Space && plain && self.pchips.picked.as_mut().is_some_and(|p| p.flyout.toggle_param()) {
                    self.full = true;
                    return self.redraw();
                }
                let paste = (self.mods.control_key() && code == KeyCode::KeyV) || (self.mods.shift_key() && code == KeyCode::Insert);
                let pasted = if paste { self.clip_get(false).map(|s| s.trim().to_string()) } else { None };
                let code = if code == KeyCode::Insert { KeyCode::KeyV } else { code };
                let mods = if paste { ModifiersState::CONTROL } else { self.mods };
                let copied = std::cell::RefCell::new(None);
                if let Some(p) = self.pchips.picked.as_mut() {
                    let out = p.flyout.field.key(code, mods, event.text.as_deref(), &mut || pasted.clone(), &mut |s| *copied.borrow_mut() = Some(s));
                    if out == crate::field::Outcome::Changed {
                        p.flyout.changed();
                    } else if out == crate::field::Outcome::Moved {
                        p.flyout.fresh = false;
                    }
                }
                if let Some(s) = copied.into_inner() {
                    self.clip_set(s, false);
                }
            }
        }
        self.full = true;
        self.redraw();
    }

    /// Enter in the flyout: the chip's text rubbed out (a Backspace each)
    /// and what the field says typed in its place, quoted for the pane's
    /// shell; nothing sent when it is the same.
    fn flyout_take(&mut self) {
        let Some(picked) = self.pchips.picked.take() else { return };
        let value = picked.flyout.value();
        // From the output: copied, as it now reads.
        if picked.place == Place::Output {
            if !value.is_empty() {
                self.clip_set(value, false);
                self.copied_flash = Some((self.pointer, Instant::now()));
            }
            self.full = true;
            return self.redraw();
        }
        let id = picked.pane;
        let shell = self.panes.get(&id).and_then(|p| p.pty.foreground()).unwrap_or_default();
        // Emptied: the chip deleted.
        let typed = if value.is_empty() { String::new() } else { quote_for(&shell, &value) };
        if typed != picked.raw {
            match picked.place {
                Place::Prompt => {
                    self.send_key_times(id, KeyCode::Backspace, picked.chip.end - picked.chip.start);
                    if !typed.is_empty() {
                        self.send_text(id, &typed);
                    }
                }
                Place::Editor(row) => self.editor_replace(id, row, picked.chip.start, picked.chip.end - picked.chip.start, &typed),
                Place::Output => {}
            }
        }
        if let Some(p) = self.panes.get_mut(&id) {
            p.full = true;
        }
        self.full = true;
        self.redraw();
    }

    /// The flyout, under the prompt's line from the chip's left (over it
    /// near the pane's foot).
    pub(super) fn draw_flyout(&mut self) {
        let Some(picked) = &self.pchips.picked else { return };
        let id = picked.pane;
        // Its prompt gone (the command ran, a program took the screen), or
        // its editor: it goes too.
        let gone = match picked.place {
            Place::Prompt => self.prompt_read(id).is_none(),
            Place::Editor(_) => !self.editors.iter().any(|e| e.pane == id),
            Place::Output => false,
        };
        if gone {
            self.pchips.picked = None;
            return;
        }
        let Some(picked) = &self.pchips.picked else { return };
        let Some(p) = self.panes.get(&id) else { return };
        let (cw, ch) = self.cell_for(p);
        let (_, offset, _) = p.term.scrollbar();
        let content = p.content;
        let (x, below, above) = match picked.place {
            Place::Prompt => (
                content.x + picked.at.1 as i32 * cw,
                content.y + (picked.last_row.saturating_sub(offset) as i32 + 1) * ch + self.px(4.0),
                content.y + (picked.at.0.saturating_sub(offset) as i32) * ch - self.px(4.0),
            ),
            Place::Editor(_) | Place::Output => picked.anchor,
        };
        let f = picked.flyout.clone();
        let output = picked.place == Place::Output;
        let c = self.cur_theme.chrome();
        let accent = self.cur_accent;
        let scale = self.scale;
        let px = |v: f32| (v * scale).round() as i32;
        let (uh, sh) = (self.fonts.ui.height, self.fonts.small.height);
        let row_h = uh + px(10.0);
        let pad = px(10.0);
        let link = f.is_link();
        // Its parts, top to bottom: the field; a path's folder and its
        // files; a link's parameters, folded or a row each; the keys.
        let field_h = uh + px(14.0);
        let shown: Vec<(usize, Entry)> = if link { Vec::new() } else { f.rows.iter().cloned().enumerate().skip(f.first).take(SHOWN).collect() };
        let list_h = if link {
            match (f.params.is_empty(), f.params_open) {
                (true, _) => 0,
                (false, false) => row_h,
                (false, true) => sh + px(8.0) + f.params.len().min(12) as i32 * row_h,
            }
        } else if f.cwd.is_some() {
            sh + px(8.0) + shown.len() as i32 * row_h
        } else {
            0
        };
        // From the output: a Copy button in its foot.
        let foot_h = if output { uh + px(12.0) } else { sh + px(8.0) };
        let w = px(520.0).min(self.canvas.width - px(16.0));
        let h = pad + field_h + px(8.0) + list_h + (if list_h > 0 { px(6.0) } else { 0 }) + foot_h + pad;
        let x = x.min(self.canvas.width - w - px(8.0)).max(px(8.0));
        let y = if below + h <= self.canvas.height - px(8.0) { below } else { (above - h).max(px(8.0)) };
        let r = Rect { x, y, w, h };
        let area = Rect { x: r.x - px(20.0), y: r.y - px(20.0), w: r.w + px(40.0), h: r.h + px(40.0) };
        self.float_save(area);
        self.canvas.panel(r, px(10.0), c.panel, c.edge);
        // The field: its text scrolled to keep the cursor in view.
        let fr = Rect { x: r.x + pad, y: r.y + pad, w: r.w - 2 * pad, h: field_h };
        self.canvas.round_fill(fr, px(7.0), mix(c.panel, 0x000000, 80), 255);
        self.canvas.ring(fr, px(7.0), 1, c.edge);
        let room = fr.w - px(20.0);
        let upto: String = f.field.text[..f.field.cursor.min(f.field.text.len())].iter().collect();
        let cur_w = self.fonts.ui.width(&upto);
        let shift = (cur_w - room + px(4.0)).max(0);
        let inner = Rect { x: fr.x + px(8.0), y: fr.y, w: fr.w - px(16.0), h: fr.h };
        f.field.draw(&mut self.canvas, &mut self.fonts.ui, inner.x + px(2.0) - shift, fr.y + (field_h - uh) / 2, c.text, mix(c.panel, accent, 120), true, inner);
        let mut top = fr.y + field_h + px(8.0);
        let lx = r.x + pad;
        if link && !f.params.is_empty() {
            if !f.params_open {
                let rr = Rect { x: lx, y: top, w: r.w - 2 * pad, h: row_h };
                let t = format!("Parameters {}", f.params.len());
                self.canvas.text(&mut self.fonts.ui, &t, (lx + px(8.0)) as f32, top + (row_h - uh) / 2, c.dim, rr);
            } else {
                self.canvas.text(&mut self.fonts.small, "Parameters", (lx + px(8.0)) as f32, top + px(4.0), c.dim, r);
                top += sh + px(8.0);
                let key_w = f.params.iter().map(|p| self.fonts.ui.width(&p.0)).max().unwrap_or(0).min(px(180.0));
                for (i, (k, v, keep)) in f.params.iter().enumerate().take(12) {
                    let rr = Rect { x: lx, y: top, w: r.w - 2 * pad, h: row_h };
                    if f.param_sel == Some(i) {
                        self.canvas.round_fill(rr, px(5.0), c.hover, 255);
                    }
                    let color = if *keep { c.text } else { c.faint };
                    let ty = top + (row_h - uh) / 2;
                    let kx = lx + px(8.0);
                    let ke = self.canvas.text_fit(&mut self.fonts.ui, k, kx, ty, key_w, color, rr);
                    let vx = kx + key_w + px(16.0);
                    let ve = self.canvas.text_fit(&mut self.fonts.ui, v, vx, ty, rr.x + rr.w - px(8.0) - vx, color, rr);
                    // Dropped: struck out.
                    if !*keep {
                        let mid = ty + uh / 2;
                        self.canvas.fill(Rect { x: kx, y: mid, w: (ke - kx).max(0), h: 1.max(px(1.0)) }, color);
                        if !v.is_empty() {
                            self.canvas.fill(Rect { x: vx, y: mid, w: (ve - vx).max(0), h: 1.max(px(1.0)) }, color);
                        }
                    }
                    top += row_h;
                }
                top -= row_h * f.params.len().min(12) as i32;
                top -= sh + px(8.0);
            }
            top += list_h + px(6.0);
        } else if !link && f.cwd.is_some() {
            let label = match f.folder() {
                Some((prefix, _)) if !prefix.is_empty() => format!("In {}", prefix.trim_end_matches('/')),
                Some((_, dir)) => format!("In {}", tilde(&dir)),
                None => String::new(),
            };
            self.canvas.text(&mut self.fonts.small, &label, (lx + px(8.0)) as f32, top + px(4.0), c.dim, r);
            let mut ry = top + sh + px(8.0);
            for (i, e) in &shown {
                let rr = Rect { x: lx, y: ry, w: r.w - 2 * pad, h: row_h };
                if f.selected == Some(*i) {
                    self.canvas.round_fill(rr, px(5.0), c.hover, 255);
                }
                let mw = self.fonts.small.width(&e.meta);
                let name = if e.dir { format!("{}/", e.name) } else { e.name.clone() };
                self.canvas.text_fit(&mut self.fonts.ui, &name, lx + px(8.0), ry + (row_h - uh) / 2, rr.w - mw - px(32.0), c.text, rr);
                self.canvas.text(&mut self.fonts.small, &e.meta, (rr.x + rr.w - px(8.0) - mw) as f32, ry + (row_h - sh) / 2, c.dim, rr);
                ry += row_h;
            }
            top += list_h + px(6.0);
        }
        // The keys it takes, dim.
        let dropped = f.params.iter().any(|p| !p.2);
        let mut keys: Vec<&str> = Vec::new();
        if link {
            if !f.params.is_empty() {
                keys.push(if f.params_open { "Tab folds them" } else { "Tab shows them" });
            }
            keys.push(match (output, dropped) {
                (true, true) => "Enter copies it without the trackers",
                (true, false) => "Enter copies",
                (false, true) => "Enter keeps it without the trackers",
                (false, false) => "Enter keeps",
            });
        } else {
            if !f.rows.is_empty() {
                keys.push("↑ ↓ pick");
            }
            keys.push(if output { "Enter copies" } else if f.field.text.is_empty() { "Enter deletes it" } else { "Enter keeps" });
        }
        keys.push("Esc leaves");
        let ky = if output { top + (foot_h - sh) / 2 } else { top + px(2.0) };
        let mut kx = lx + px(4.0);
        for k in keys {
            kx = self.canvas.text(&mut self.fonts.small, k, kx as f32, ky, c.faint, r) + px(14.0);
        }
        // Copy, at the foot's right: as Enter.
        self.pchips.copy_at = None;
        if output {
            let bw = self.fonts.ui.width("Copy") + px(24.0);
            let b = Rect { x: r.x + r.w - pad - bw, y: top, w: bw, h: foot_h };
            self.canvas.round_fill(b, px(7.0), accent, 255);
            self.canvas.text(&mut self.fonts.ui, "Copy", (b.x + px(12.0)) as f32, b.y + (foot_h - uh) / 2, crate::canvas::on(accent), b);
            self.pchips.copy_at = Some(b);
        }
        self.pchips.flyout_at = Some(r);
        self.damage.push(area);
    }
}

impl App {
    /// What @ offers in pane `id`: the paths and links seen in the panes'
    /// output, this one's first, each from its foot up (newest first);
    /// and the files in its folder.
    fn at_gather(&self, id: PaneId) -> (Vec<Offer>, Vec<Offer>) {
        let mut ids: Vec<PaneId> = vec![id];
        ids.extend(self.panes.keys().copied().filter(|k| *k != id));
        let here_cwd = self.panes.get(&id).and_then(|p| p.pty.cwd());
        let mut shown: Vec<Offer> = Vec::new();
        for k in ids {
            let Some(p) = self.panes.get(&k) else { continue };
            let remote = self.away(k);
            let cwd = p.pty.cwd();
            // Its rows as last drawn; in this pane, not the line being typed.
            let (_, offset, _) = p.term.scrollbar();
            let upto = if k == id { p.shell.prompt_end.map_or(p.lines.len(), |(_, r)| r.saturating_sub(offset) as usize) } else { p.lines.len() };
            for (y, row) in p.lines.iter().enumerate().take(upto).rev() {
                let mut found: Vec<Offer> = Vec::new();
                // A name in what `ls sub` printed is in sub.
                let at_row = offset + y as u64;
                let listed = cwd.as_ref().and_then(|cwd| p.shell.blocks.iter().rev().find(|b| b.row < at_row && at_row <= b.end).and_then(|b| super::links::listing_dir(&b.command, cwd)));
                for (s, e) in super::links::urls(row) {
                    found.push(Offer { text: row[s..e].iter().collect(), kind: ChipKind::Url, shown: true, deep: false });
                }
                // (Rows an ssh printed are that machine's: not looked for here.)
                let row_away = !p.logins.is_empty() && !self.place_at(k, Some(at_row)).here();
                if let (Some(cwd), false) = (&cwd, remote || row_away) {
                    let mut i = 0;
                    while i < row.len() {
                        if row[i].is_whitespace() || (i > 0 && !row[i - 1].is_whitespace()) {
                            i += 1;
                            continue;
                        }
                        match listed.as_ref().and_then(|dir| super::links::path_at(row, i, dir)).or_else(|| super::links::path_at(row, i, cwd)) {
                            Some((_, e, target)) => {
                                let (path, kind) = match target {
                                    super::links::Target::File(p, _) => (p, ChipKind::File),
                                    super::links::Target::Folder(p) => (p, ChipKind::Folder),
                                    _ => {
                                        i = e.max(i + 1);
                                        continue;
                                    }
                                };
                                // Not the pane's own folder (its prompt says it);
                                // a folder with its slash, as Here has it.
                                if here_cwd.as_ref() == Some(&path) {
                                    i = e.max(i + 1);
                                    continue;
                                }
                                let mut text = match &here_cwd {
                                    Some(h) => super::transfers::relative_to(&path, h),
                                    None => path.display().to_string(),
                                };
                                if kind == ChipKind::Folder && !text.ends_with('/') {
                                    text.push('/');
                                }
                                if !found.iter().any(|f| f.kind == ChipKind::Url && f.text.contains(&text)) {
                                    found.push(Offer { text, kind, shown: true, deep: false });
                                }
                                i = e.max(i + 1);
                            }
                            None => i += 1,
                        }
                    }
                }
                // A row's own, left to right, after those of the rows under it.
                for o in found {
                    if !shown.iter().any(|s| s.text == o.text) {
                        shown.push(o);
                    }
                }
                if shown.len() >= 60 {
                    break;
                }
            }
        }
        let remote = self.away(id);
        let here = match (&here_cwd, remote) {
            (Some(cwd), false) => listing(cwd, "", false)
                .into_iter()
                .map(|e| Offer { text: if e.dir { format!("{}/", e.name) } else { e.name }, kind: if e.dir { ChipKind::Folder } else { ChipKind::File }, shown: false, deep: false })
                .collect(),
            _ => Vec::new(),
        };
        (shown, here)
    }

    /// What @'s list offers now.
    fn at_offers(&self) -> Vec<Offer> {
        // Those seen and those here; then, fzf's way, those below the
        // folder and, at the top, the folders you have been in.
        let Some(a) = self.pchips.at.as_ref() else { return Vec::new() };
        let mut out = offers(&a.typed, &a.shown, &a.here);
        let below = a.below.lock().map(|l| deep_offers(&a.typed, &l)).unwrap_or_default();
        out.extend(below.into_iter().filter(|o| !out.iter().any(|s| s.text == o.text)).collect::<Vec<_>>());
        if a.dir.is_empty() {
            let base = self.at_base(a.pane, "");
            let places = place_offers(&a.typed, &a.places);
            // One below the folder is there already, by its short path.
            let rel = |p: &str| base.as_ref().and_then(|b| Path::new(p).strip_prefix(b).ok().map(|r| format!("{}/", r.display())));
            out.extend(places.into_iter().filter(|o| !out.iter().any(|s| s.text == o.text || rel(&o.text).as_deref() == Some(s.text.as_str()))).collect::<Vec<_>>());
        }
        out
    }

    pub(super) fn close_at(&mut self) {
        if self.pchips.at.take().is_some() {
            self.full = true;
            self.redraw();
        }
    }

    /// A key at a prompt, for @: an @ where a word starts opens its list
    /// (the @ going to the shell); with it open, what is typed narrows it
    /// (and goes to the shell too), ↑ ↓ pick, Tab or Enter take the pick
    /// in place of the @ and what follows it, Esc closes it with what was
    /// typed left as text, and a second @ straight after the first is one
    /// @, no list. True when the key was the list's.
    pub(super) fn at_key(&mut self, id: PaneId, code: KeyCode, text: &str) -> bool {
        let plain = !self.mods.control_key() && !self.mods.alt_key() && !self.mods.super_key();
        if self.pchips.at.as_ref().is_some_and(|a| a.pane != id) {
            self.close_at();
        }
        let Some(at) = self.pchips.at.clone() else {
            if text == "@" && plain {
                if let Some(line) = self.prompt_read(id) {
                    // The line as followed key by key when it is known: the
                    // screen may not show the last keys yet.
                    let typed: Option<Vec<char>> = self.panes.get(&id).and_then(|p| p.shell.line.as_ref()).map(|l| l.chars().collect());
                    let before = typed.unwrap_or_else(|| line.text[..line.cursor.min(line.text.len())].to_vec());
                    if at_opens(&before) {
                        let (shown, here) = self.at_gather(id);
                        self.pchips.at = Some(At { pane: id, typed: String::new(), selected: 0, first: 0, shown, here, place: Place::Prompt, dir: String::new(), below: walk_in_thread(self.at_base(id, "")), places: places_now(self.at_base(id, "").as_deref()) });
                        self.full = true;
                        self.redraw();
                    }
                }
            }
            return false;
        };
        let n = self.at_offers().len();
        match code {
            KeyCode::Escape => {
                self.close_at();
                true
            }
            KeyCode::ArrowDown | KeyCode::ArrowUp if plain => {
                if let Some(a) = &mut self.pchips.at {
                    a.selected = if code == KeyCode::ArrowDown { (a.selected + 1).min(n.saturating_sub(1)) } else { a.selected.saturating_sub(1) };
                    a.first = a.first.min(a.selected).max((a.selected + 1).saturating_sub(AT_SHOWN));
                }
                self.full = true;
                self.redraw();
                true
            }
            KeyCode::Tab if plain && n > 0 => {
                self.at_tab();
                true
            }
            KeyCode::Enter | KeyCode::NumpadEnter if plain && n > 0 => {
                self.at_take();
                true
            }
            KeyCode::Backspace => {
                if at.typed.is_empty() && !at.dir.is_empty() {
                    self.at_up();
                    return true;
                }
                match self.pchips.at.as_mut() {
                    Some(a) if !a.typed.is_empty() => {
                        a.typed.pop();
                        a.selected = 0;
                        a.first = 0;
                        self.full = true;
                        self.redraw();
                    }
                    _ => self.close_at(),
                }
                false
            }
            // @@: one @, typed; no list.
            _ if text == "@" && at.typed.is_empty() && at.dir.is_empty() => {
                self.close_at();
                true
            }
            _ if plain && !text.is_empty() && !text.chars().any(|c| c.is_control() || c.is_whitespace()) => {
                self.at_typed(text);
                false
            }
            _ => {
                self.close_at();
                false
            }
        }
    }

    /// The pick taken: the @ and what was typed after it rubbed out, and
    /// the pick typed in their place, quoted for the pane's shell. On
    /// the line it is a chip.
    fn at_take(&mut self) {
        let offers = self.at_offers();
        let Some(at) = self.pchips.at.take() else { return };
        let Some(o) = offers.get(at.selected) else { return };
        let shell = self.panes.get(&at.pane).and_then(|p| p.pty.foreground()).unwrap_or_default();
        let n = 1 + at.dir.chars().count() + at.typed.chars().count();
        let whole = format!("{}{}", at.dir, o.text);
        self.at_retype(&at, n, &quote_for(&shell, &whole));
        self.full = true;
        self.redraw();
    }

    /// The last `n` characters before the cursor, where @'s list is, put
    /// as `text`.
    fn at_retype(&mut self, at: &At, n: usize, text: &str) {
        match at.place {
            Place::Prompt | Place::Output => {
                if n > 0 {
                    self.send_key_times(at.pane, KeyCode::Backspace, n);
                }
                if !text.is_empty() {
                    self.send_text(at.pane, text);
                }
            }
            Place::Editor(row) => {
                let col = self.editors.iter().find(|e| e.pane == at.pane).map_or(0, |e| e.col);
                self.editor_replace(at.pane, row, col.saturating_sub(n), n, text);
            }
        }
    }

    /// The folder `dir` (as typed after the @) of the pane's own folder,
    /// on this machine: none on another.
    fn at_base(&self, pane: PaneId, dir: &str) -> Option<PathBuf> {
        let remote = self.away(pane);
        let cwd = self.panes.get(&pane).and_then(|p| p.pty.cwd()).filter(|_| !remote)?;
        Some(match dir.strip_prefix("~/") {
            Some(rest) => crate::pty::home().join(rest),
            None if dir == "~" => crate::pty::home(),
            None => cwd.join(dir),
        })
    }

    /// What is in the folder `dir` (as typed after the @) of the pane's
    /// own folder, for @'s list: none on another machine.
    fn at_dir_offers(&self, pane: PaneId, dir: &str) -> Vec<Offer> {
        let Some(base) = self.at_base(pane, dir) else { return Vec::new() };
        listing(&base, "", false)
            .into_iter()
            .map(|e| Offer { text: if e.dir { format!("{}/", e.name) } else { e.name }, kind: if e.dir { ChipKind::Folder } else { ChipKind::File }, shown: false, deep: false })
            .collect()
    }

    /// @'s list now on the folder `dir`: what was typed after it gone.
    fn at_into(&mut self, dir: String) {
        let (shown, mut here) = if dir.is_empty() { self.pchips.at.as_ref().map(|a| self.at_gather(a.pane)).unwrap_or_default() } else { (Vec::new(), self.pchips.at.as_ref().map(|a| self.at_dir_offers(a.pane, &dir)).unwrap_or_default()) };
        // In a folder: the folder itself first, picked, for Enter to take
        // it (its text empty: what is after the @ is it); gone once
        // something is typed.
        if !dir.is_empty() {
            here.insert(0, Offer { text: String::new(), kind: ChipKind::Folder, shown: false, deep: false });
        }
        let below = walk_in_thread(self.pchips.at.as_ref().and_then(|a| self.at_base(a.pane, &dir)));
        if let Some(a) = &mut self.pchips.at {
            a.below = below;
            a.dir = dir;
            a.typed.clear();
            a.shown = shown;
            a.here = here;
            a.selected = 0;
            a.first = 0;
        }
        self.full = true;
        self.redraw();
    }

    /// Tab: a folder picked is gone into, its name typed after the @
    /// and the list its contents, to narrow and Tab again; anything else
    /// taken, as Enter takes it.
    fn at_tab(&mut self) {
        let offers = self.at_offers();
        let Some(at) = self.pchips.at.clone() else { return };
        let Some(o) = offers.get(at.selected).filter(|o| o.kind == ChipKind::Folder && !o.text.is_empty()) else { return self.at_take() };
        let n = at.typed.chars().count();
        self.at_retype(&at, n, &o.text);
        self.at_into(format!("{}{}", at.dir, o.text));
    }

    /// Backspace with nothing typed in a folder gone into: back out of it,
    /// its name rubbed out after the @.
    fn at_up(&mut self) {
        let Some(at) = self.pchips.at.clone() else { return };
        let up = at.dir.trim_end_matches('/').rfind('/').map_or(String::new(), |i| at.dir[..=i].to_string());
        let n = at.dir.chars().count() - up.chars().count();
        self.at_retype(&at, n, "");
        self.at_into(up);
    }

    /// A key's text typed with the list open: it narrows the list; a /
    /// after a folder's whole name goes into it.
    fn at_typed(&mut self, text: &str) {
        let Some(at) = self.pchips.at.clone() else { return };
        // A / after a folder there: its whole name from the list, or any
        // written as you like it (./, ../, ~/, /tmp/), kept as typed.
        if text == "/" {
            let into = format!("{}{}/", at.dir, at.typed);
            let listed = !at.typed.is_empty() && self.at_offers().iter().any(|o| o.kind == ChipKind::Folder && o.text == format!("{}/", at.typed));
            let remote = self.away(at.pane);
            let there = !remote
                && self.panes.get(&at.pane).and_then(|p| p.pty.cwd()).is_some_and(|cwd| {
                    crate::fsprobe::is_dir(&match into.strip_prefix("~/") {
                        Some(rest) => crate::pty::home().join(rest),
                        None if into == "~/" => crate::pty::home(),
                        None => cwd.join(&into),
                    })
                });
            if listed || there {
                return self.at_into(into);
            }
        }
        if let Some(a) = &mut self.pchips.at {
            a.typed.push_str(text);
            a.selected = 0;
            a.first = 0;
        }
        self.full = true;
        self.redraw();
    }

    /// @'s list, under the cursor (over it near the pane's foot), and the
    /// pick's rest in grey after the cursor.
    pub(super) fn draw_at(&mut self) {
        let Some(at) = self.pchips.at.clone() else { return };
        let gone = match at.place {
            Place::Prompt | Place::Output => self.prompt_read(at.pane).is_none(),
            Place::Editor(_) => !self.editors.iter().any(|e| e.pane == at.pane),
        };
        if gone {
            self.pchips.at = None;
            return;
        }
        let offers = self.at_offers();
        let Some(p) = self.panes.get(&at.pane) else { return };
        let (cw, ch) = self.cell_for(p);
        // Where the cursor is, as the pane or its editor draws it: its cell's
        // top left, the ground there, and the right edge of the text.
        let (cx, cy, dbg, right) = match at.place {
            Place::Prompt | Place::Output => {
                let cur = p.term.cursor();
                (p.content.x + cur.x as i32 * cw, p.content.y + cur.y as i32 * ch, p.term.colors().1, p.content.x + p.content.w)
            }
            Place::Editor(_) => {
                let Some(e) = self.editors.iter().find(|e| e.pane == at.pane) else { return };
                let bg = super::editor::syntax::scheme(&self.config.editor_colors, self.cur_theme).bg;
                (e.origin.0 + e.col as i32 * cw, e.origin.1 + e.row as i32 * ch, bg, e.text_at.x + e.text_at.w)
            }
        };
        let content = Rect { x: cx, y: cy, w: right - cx, h: ch };
        let c = self.cur_theme.chrome();
        let scale = self.scale;
        let px = |v: f32| (v * scale).round() as i32;
        let (uh, sh) = (self.fonts.ui.height, self.fonts.small.height);
        // The pick's rest, after the cursor: what is typed already left off.
        if let Some(o) = offers.get(at.selected) {
            let lower = o.text.to_lowercase();
            let ghost: String = if lower.starts_with(&at.typed.to_lowercase()) { o.text.chars().skip(at.typed.chars().count()).collect() } else { format!(" {}", o.text) };
            let gx = cx;
            let gy = cy;
            let n = ghost.chars().count() as i32;
            let r = Rect { x: gx, y: gy, w: (n * cw).min(content.x + content.w - gx).max(0), h: ch };
            if r.w > 0 {
                self.float_save(r);
                self.canvas.fill(r, dbg);
                let color = mix(dbg, self.cur_theme.fg, 110);
                for (i, chr) in ghost.chars().enumerate() {
                    let g = self.fonts.glyph(chr, 0);
                    self.canvas.glyph(g, gx + i as i32 * cw, gy, color, r);
                }
                // The cursor stays, over the first of it.
                self.canvas.fill(Rect { x: gx, y: gy, w: (cw / 6).max(2), h: ch }, self.cur_theme.fg);
                self.damage.push(r);
            }
        }
        if offers.is_empty() {
            return;
        }
        // The rows shown, a group's name over each group's first.
        let row_h = uh + px(10.0);
        let head_h = sh + px(10.0);
        let shown: Vec<(usize, Offer)> = offers.iter().cloned().enumerate().skip(at.first).take(AT_SHOWN).collect();
        // Its group: seen in panes, here, below, the folders you have been in.
        let section = |o: &Offer| -> u8 {
            match (o.shown, o.deep) {
                (true, _) => 0,
                (false, false) => 1,
                (false, true) if !o.text.starts_with('/') => 2,
                _ => 3,
            }
        };
        let mut heads = 0;
        let mut last: Option<u8> = None;
        for (_, o) in &shown {
            if last != Some(section(o)) {
                heads += 1;
                last = Some(section(o));
            }
        }
        let w = px(440.0).min(self.canvas.width - px(16.0));
        let h = px(8.0) + shown.len() as i32 * row_h + heads * head_h;
        let x = (cx - (1 + at.typed.chars().count() as i32) * cw).min(self.canvas.width - w - px(8.0)).max(px(8.0));
        let below = cy + ch + px(4.0);
        let above = cy - px(4.0);
        let y = if below + h <= self.canvas.height - px(8.0) { below } else { (above - h).max(px(8.0)) };
        let r = Rect { x, y, w, h };
        let area = Rect { x: r.x - px(20.0), y: r.y - px(20.0), w: r.w + px(40.0), h: r.h + px(40.0) };
        self.float_save(area);
        self.canvas.panel(r, px(10.0), c.panel, c.edge);
        let mut top = r.y + px(4.0);
        let mut last: Option<u8> = None;
        for (i, o) in &shown {
            if last != Some(section(o)) {
                let in_dir = format!("In {}", at.dir.trim_end_matches('/').rsplit('/').next().unwrap_or(""));
                let head = match section(o) {
                    0 => "Shown in your panes",
                    1 if at.dir.is_empty() => "Here",
                    1 => in_dir.as_str(),
                    2 => "Below",
                    _ => "Folders you have been in",
                };
                self.canvas.text(&mut self.fonts.small, head, (r.x + px(12.0)) as f32, top + (head_h - sh) / 2, c.dim, r);
                top += head_h;
                last = Some(section(o));
            }
            let rr = Rect { x: r.x + px(4.0), y: top, w: r.w - px(8.0), h: row_h };
            if *i == at.selected {
                self.canvas.round_fill(rr, px(5.0), c.hover, 255);
            }
            let this = o.text.is_empty();
            let label = if this { at.dir.clone() } else { o.text.clone() };
            let kind = match o.kind {
                _ if this => "this folder",
                ChipKind::Url => "link",
                ChipKind::File => "file",
                ChipKind::Folder => "folder",
            };
            let kw = self.fonts.small.width(kind);
            // The text, cut from its front when long (its end is the
            // name), the letters typed lit where they fall.
            let room = rr.w - kw - px(28.0);
            let chars: Vec<char> = label.chars().collect();
            let mut from = 0;
            while from < chars.len() && self.fonts.ui.width(&format!("…{}", chars[from..].iter().collect::<String>())) > room && from + 1 < chars.len() {
                from += 1;
            }
            if self.fonts.ui.width(&label) <= room {
                from = 0;
            }
            let hits = fz_hits(&at.typed, &o.text);
            let lit = mix(self.cur_accent, c.text, 90);
            let ty = top + (row_h - uh) / 2;
            let mut x = rr.x + px(8.0);
            if from > 0 {
                x = self.canvas.text(&mut self.fonts.ui, "…", x as f32, ty, c.dim, rr);
            }
            let mut run = String::new();
            let mut run_lit = false;
            for (k, ch) in chars.iter().enumerate().skip(from) {
                let on = hits.contains(&k);
                if on != run_lit && !run.is_empty() {
                    x = self.canvas.text(&mut self.fonts.ui, &run, x as f32, ty, if run_lit { lit } else { c.text }, rr);
                    run.clear();
                }
                run_lit = on;
                run.push(*ch);
            }
            if !run.is_empty() {
                self.canvas.text(&mut self.fonts.ui, &run, x as f32, ty, if run_lit { lit } else { c.text }, rr);
            }
            self.canvas.text(&mut self.fonts.small, kind, (rr.x + rr.w - px(8.0) - kw) as f32, top + (row_h - sh) / 2, c.faint, rr);
            top += row_h;
        }
        self.damage.push(area);
    }
}

/// The long-command editor's chips: the same, on its rows. There jot
/// owns the text, so a chip's keys are the editor's own, not keystrokes.
impl App {
    /// The chips on each of a pane's editor rows, its words looked for
    /// from the pane's folder.
    pub(super) fn editor_line_chips(&mut self, pane: PaneId, lines: &[Vec<char>]) -> Vec<Vec<Chip>> {
        if !self.config.prompt_chips {
            return vec![Vec::new(); lines.len()];
        }
        let remote = self.away(pane);
        let cwd = self.panes.get(&pane).and_then(|p| p.pty.cwd()).filter(|_| !remote);
        if self.pchips.ed_found.len() > 200 {
            self.pchips.ed_found.clear();
        }
        lines
            .iter()
            .map(|l| {
                let text: String = l.iter().collect();
                let key = format!("{}\0{text}", cwd.as_ref().map(|c| c.display().to_string()).unwrap_or_default());
                if let Some(c) = self.pchips.ed_found.get(&key) {
                    return c.clone();
                }
                let chips = find_chips(l, &mut |v| cwd.as_ref().and_then(|cwd| on_disk(v, cwd)));
                self.pchips.ed_found.insert(key, chips.clone());
                chips
            })
            .collect()
    }

    /// `n` characters of a row of pane `id`'s editor, from `start`, put
    /// in place of by `text`, the cursor after it; one step to undo.
    pub(super) fn editor_replace(&mut self, id: PaneId, row: usize, start: usize, n: usize, text: &str) {
        let Some(e) = self.editors.iter_mut().find(|e| e.pane == id) else { return };
        if row >= e.lines.len() {
            return;
        }
        e.changing();
        e.go((row, start + n), false);
        e.go((row, start), true);
        e.insert(text);
        e.follow_next = true;
        self.full = true;
        self.redraw();
    }

    /// A key to the editor, for its chips first: ← or → at a chip's edge
    /// over all of it, Backspace right after one picks it (its flyout
    /// open), an @ where a word starts opens @'s list, and with that open
    /// its keys. True when the key was taken here.
    pub(super) fn editor_chip_key(&mut self, event: &winit::event::KeyEvent) -> bool {
        let PhysicalKey::Code(code) = event.physical_key else { return false };
        if !self.config.prompt_chips {
            return false;
        }
        let plain = !self.mods.control_key() && !self.mods.alt_key() && !self.mods.super_key();
        let Some(id) = self.focused() else { return false };
        let Some(e) = self.editors.iter().find(|e| e.pane == id) else { return false };
        let (row, col, line, has_sel) = (e.row, e.col, e.lines[e.row].clone(), e.selection().is_some());
        let text = event.text.as_deref().unwrap_or("");
        // @'s list open: what is typed after it narrows it, as at the prompt.
        if let Some(at) = self.pchips.at.clone().filter(|a| a.pane == id && matches!(a.place, Place::Editor(_))) {
            let n = self.at_offers().len();
            match code {
                KeyCode::Escape => {
                    self.close_at();
                    return true;
                }
                KeyCode::ArrowDown | KeyCode::ArrowUp if plain => {
                    if let Some(a) = &mut self.pchips.at {
                        a.selected = if code == KeyCode::ArrowDown { (a.selected + 1).min(n.saturating_sub(1)) } else { a.selected.saturating_sub(1) };
                        a.first = a.first.min(a.selected).max((a.selected + 1).saturating_sub(AT_SHOWN));
                    }
                    self.full = true;
                    self.redraw();
                    return true;
                }
                KeyCode::Tab if plain && n > 0 => {
                    self.at_tab();
                    return true;
                }
                KeyCode::Enter | KeyCode::NumpadEnter if plain && n > 0 => {
                    self.at_take();
                    return true;
                }
                KeyCode::Backspace => {
                    if at.typed.is_empty() && !at.dir.is_empty() {
                        self.at_up();
                        return true;
                    }
                    match self.pchips.at.as_mut() {
                        Some(a) if !a.typed.is_empty() => {
                            a.typed.pop();
                            a.selected = 0;
                            a.first = 0;
                        }
                        _ => self.pchips.at = None,
                    }
                    return false;
                }
                _ if text == "@" && at.typed.is_empty() && at.dir.is_empty() => {
                    self.close_at();
                    return true;
                }
                _ if plain && !text.is_empty() && !text.chars().any(|c| c.is_control() || c.is_whitespace()) => {
                    self.at_typed(text);
                    return false;
                }
                _ => {
                    self.close_at();
                    return false;
                }
            }
        }
        if text == "@" && plain && at_opens(&line[..col.min(line.len())]) {
            let (shown, here) = self.at_gather(id);
            self.pchips.at = Some(At { pane: id, typed: String::new(), selected: 0, first: 0, shown, here, place: Place::Editor(row), dir: String::new(), below: walk_in_thread(self.at_base(id, "")), places: places_now(self.at_base(id, "").as_deref()) });
            return false;
        }
        let press = match code {
            KeyCode::ArrowLeft => Press::Left,
            KeyCode::ArrowRight => Press::Right,
            // Backspace right after a chip picked it, its flyout open: off
            // for now (the user, 2026-12-16: annoying; to come back done
            // properly). Its code stays (chip_key's Press::Backspace).
            // KeyCode::Backspace => Press::Backspace,
            _ => return false,
        };
        if !plain || self.mods.shift_key() || has_sel {
            return false;
        }
        let chips = self.editor_line_chips(id, std::slice::from_ref(&line)).remove(0);
        match chip_key(&chips, col, press) {
            Some(Does::Left(n)) | Some(Does::Right(n)) => {
                let to = if press == Press::Left { col - n } else { col + n };
                if let Some(e) = self.editors.iter_mut().find(|e| e.pane == id) {
                    e.go((row, to), false);
                    e.goal = None;
                    e.follow_next = true;
                }
            }
            Some(Does::Pick(i)) => {
                let chip = chips[i].clone();
                let raw: String = line[chip.start..chip.end].iter().collect();
                let (cw, ch) = (self.fonts.cell_w, self.fonts.cell_h);
                let Some(e) = self.editors.iter().find(|e| e.pane == id) else { return false };
                let x = e.origin.0 + chip.start as i32 * cw;
                let y = e.origin.1 + row as i32 * ch;
                let anchor = (x, y + ch + self.px(4.0), y - self.px(4.0));
                let remote = self.away(id);
                let cwd = self.panes.get(&id).and_then(|p| p.pty.cwd()).filter(|_| !remote);
                let flyout = Flyout::new(&chip.value, cwd);
                self.pchips.picked = Some(Picked { pane: id, chip, raw, at: (0, 0), last_row: 0, flyout, place: Place::Editor(row), anchor });
            }
            None => return false,
        }
        self.full = true;
        self.redraw();
        true
    }

    /// Which chip of row `row` of pane `id`'s editor is picked.
    pub(super) fn editor_picked(&self, id: PaneId, row: usize) -> Option<(usize, usize)> {
        let p = self.pchips.picked.as_ref().filter(|p| p.pane == id && p.place == Place::Editor(row))?;
        Some((p.chip.start, p.chip.end))
    }

    /// Copy as › Edit… on a chip in a pane's output: its text in the
    /// flyout, by the pointer, to change and copy (Enter, or Copy).
    pub(super) fn edit_before_copy(&mut self, pane: PaneId, text: &str) {
        let remote = self.away(pane);
        let cwd = self.panes.get(&pane).and_then(|p| p.pty.cwd()).filter(|_| !remote);
        let kind = if is_url(text) { ChipKind::Url } else { ChipKind::File };
        let chip = Chip { start: 0, end: 0, value: text.to_string(), kind };
        let (x, y) = self.menu_at;
        let anchor = (x, y + self.px(4.0), y - self.px(4.0));
        let flyout = Flyout::new(text, cwd);
        self.pchips.picked = Some(Picked { pane, chip, raw: text.to_string(), at: (0, 0), last_row: 0, flyout, place: Place::Output, anchor });
        self.full = true;
        self.redraw();
    }

    /// A press while a flyout is open: on its Copy button, taken; inside
    /// it, nothing more. True when the press was the flyout's.
    pub(super) fn flyout_click(&mut self) -> bool {
        if self.pchips.picked.is_none() {
            return false;
        }
        let (x, y) = self.pointer;
        if self.pchips.copy_at.is_some_and(|b| b.contains(x, y)) && self.pchips.picked.as_ref().is_some_and(|p| p.place == Place::Output) {
            self.flyout_take();
            return true;
        }
        self.pchips.flyout_at.is_some_and(|r| r.contains(x, y))
    }

    /// Alt ↑ at a shell prompt: the last command run, in the long-command
    /// editor to change and run again.
    pub(super) fn last_in_editor_key(&mut self) -> bool {
        let Some(id) = self.focused() else { return false };
        if self.editors.iter().any(|e| e.pane == id) {
            return false;
        }
        match self.prompt_read(id) {
            Some(line) if line.text.iter().all(|c| c.is_whitespace()) => {}
            _ => return false,
        }
        let Some(last) = self.panes.get(&id).and_then(|p| p.shell.history.last().cloned()) else { return false };
        self.open_editor_with(id, &last, false);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Quoted as each shell wants it: nothing when nothing is needed, a
    /// `~/` kept out, tcsh's `!` outside the quotes.
    #[test]
    fn a_word_is_quoted_for_the_panes_shell() {
        assert_eq!(quote_for("bash", "~/Videos/2026/clip-v2.mp4"), "~/Videos/2026/clip-v2.mp4");
        assert_eq!(quote_for("bash", "/home/jj/My Clips/clip (final) v2.mp4"), "'/home/jj/My Clips/clip (final) v2.mp4'");
        assert_eq!(quote_for("bash", "~/My Clips/a.mp4"), "~/'My Clips/a.mp4'");
        assert_eq!(quote_for("bash", "it's.txt"), "'it'\\''s.txt'");
        assert_eq!(quote_for("bash", "a!b$c"), "'a!b$c'");
        assert_eq!(quote_for("zsh", "a!b$c"), "'a!b$c'");
        assert_eq!(quote_for("tcsh", "a!b$c"), "'a'\\!'b$c'");
        assert_eq!(quote_for("-tcsh", "it's"), "'it'\\''s'");
        assert_eq!(quote_for("fish", "it's"), "'it\\'s'");
        assert_eq!(quote_for("bash", "https://example.com/a?b=1&c=2"), "'https://example.com/a?b=1&c=2'");
        assert_eq!(quote_for("bash", "https://example.com/a/b"), "https://example.com/a/b");
    }

    /// fzf's way: letters in order, where parts start; the folders you
    /// have been in found from anywhere, those below from the folder.
    #[test]
    fn at_matches_as_fzf_does() {
        let p = "/home/jj/scripts/comfyx/";
        let hits = fz_align("homscricomf", p).unwrap();
        let lit: String = hits.iter().map(|&i| p.chars().nth(i).unwrap()).collect();
        assert_eq!(lit, "homscricomf");
        assert_eq!(hits[3], p.find("scripts").unwrap(), "s where scripts starts, not in jj");
        assert_eq!(hits[7], p.find("comfyx").unwrap());
        assert!(fz("xyz", p).is_none());
        assert!(fz("comf", p) > fz("cmfx", p));
        let places = vec![(p.to_string(), 3.0), ("/home/jj/scripts/jot/".to_string(), 9.0)];
        assert_eq!(place_offers("homscricomf", &places)[0].text, p);
        assert_eq!(place_offers("scrjot", &places)[0].text, "/home/jj/scripts/jot/");
        assert!(place_offers("h", &places).is_empty(), "two letters first");
        let below = vec![("Downloads/".to_string(), true), ("Downloads/trips/".to_string(), true), ("Downloads/trips/European Trip 2026.pdf".to_string(), false), ("notes.txt".to_string(), false)];
        let got = deep_offers("eutr", &below);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].text, "Downloads/trips/European Trip 2026.pdf");
        assert!(deep_offers("notes", &below).is_empty(), "the folder's own are Here's");
    }

    /// @ opens its list where a word starts, not inside one.
    #[test]
    fn an_at_where_a_word_starts_opens_the_list() {
        let c = |s: &str| s.chars().collect::<Vec<char>>();
        assert!(at_opens(&c("")));
        assert!(at_opens(&c("cat ")));
        assert!(!at_opens(&c("ssh jj")));
        assert!(!at_opens(&c("cp logo")));
        assert_eq!(fuzzy("not", "notes.txt"), Some(0));
        assert_eq!(fuzzy("tes", "notes.txt"), Some(1));
        assert_eq!(fuzzy("nt", "notes.txt"), Some(2));
        assert_eq!(fuzzy("NOTES", "notes.txt"), Some(0));
        assert_eq!(fuzzy("xyz", "notes.txt"), None);
        let o = |t: &str, shown: bool| Offer { text: t.into(), kind: ChipKind::File, shown, deep: false };
        let shown = vec![o("sub/two.txt", true), o("notes.txt", true), o("https://x.io/n", true)];
        let here = vec![o("design.bin", false), o("notes.txt", false), o("sub/", false)];
        let texts = |v: Vec<Offer>| v.into_iter().map(|o| o.text).collect::<Vec<_>>();
        // Nothing typed: all, those seen first, newest first; none twice.
        assert_eq!(texts(offers("", &shown, &here)), vec!["sub/two.txt", "notes.txt", "https://x.io/n", "design.bin", "sub/"]);
        // A name's start before a match inside it.
        assert_eq!(texts(offers("n", &shown, &here)), vec!["notes.txt", "https://x.io/n", "design.bin"]);
        assert_eq!(texts(offers("tw", &shown, &here)), vec!["sub/two.txt"]);
    }

    #[test]
    fn trackers_are_struck_from_a_link() {
        assert_eq!(strip_trackers("https://example.com/r?page=2&format=json&utm_source=nl&utm_campaign=dec"), "https://example.com/r?page=2&format=json");
        assert_eq!(strip_trackers("https://x.io/?fbclid=abc#top"), "https://x.io/#top");
        assert_eq!(strip_trackers("https://x.io/a?gclid=1&q=rust"), "https://x.io/a?q=rust");
        assert_eq!(strip_trackers("https://x.io/a?q"), "https://x.io/a?q");
        assert!(is_tracker("utm_medium") && is_tracker("fbclid") && is_tracker("gclid") && !is_tracker("utm") && !is_tracker("page"));
        let (base, params, frag) = split_url("https://x.io/p?a=1&b#f");
        assert_eq!((base.as_str(), frag.as_str()), ("https://x.io/p", "#f"));
        assert_eq!(params, vec![("a".to_string(), "1".to_string()), ("b".to_string(), String::new())]);
    }

    /// A chip's flyout: its neighbours listed, its own picked; typing
    /// narrows them, Enter takes the one picked for a name half typed.
    #[test]
    fn a_path_flyout_lists_and_narrows() {
        let dir = std::env::temp_dir().join(format!("jot-flyout-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        for f in ["sub/one.txt", "sub/two.txt", "sub/three.md"] {
            std::fs::write(dir.join(f), "x").unwrap();
        }
        let mut f = Flyout::new("sub/two.txt", Some(dir.clone()));
        let names: Vec<&str> = f.rows.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["one.txt", "three.md", "two.txt"]);
        assert_eq!(f.selected, Some(2));
        assert!(f.fresh);
        f.step(false);
        assert_eq!(f.field.string(), "sub/three.md");
        f.field = crate::field::TextField::new("sub/on");
        f.changed();
        assert_eq!(f.rows.len(), 1);
        assert_eq!(f.value(), "sub/one.txt");
        let link = Flyout::new("https://x.io/a?q=1&utm_source=z", None);
        assert_eq!(link.field.string(), "https://x.io/a?q=1");
        assert_eq!(link.params.len(), 2);
        assert_eq!(link.value(), "https://x.io/a?q=1");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn chips(line: &str, files: &[&str]) -> Vec<(String, ChipKind)> {
        let c: Vec<char> = line.chars().collect();
        find_chips(&c, &mut |v| files.contains(&v).then_some(if v.ends_with('/') { ChipKind::Folder } else { ChipKind::File }))
            .into_iter()
            .map(|ch| (c[ch.start..ch.end].iter().collect(), ch.kind))
            .collect()
    }

    /// "cat 'a b.txt' x": the chip is characters 4 to 13.
    #[test]
    fn keys_at_a_chips_edge_take_it_whole() {
        let chips = vec![Chip { start: 4, end: 13, value: "a b.txt".into(), kind: ChipKind::File }];
        assert_eq!(chip_key(&chips, 13, Press::Left), Some(Does::Left(9)));
        assert_eq!(chip_key(&chips, 4, Press::Right), Some(Does::Right(9)));
        assert_eq!(chip_key(&chips, 13, Press::Backspace), Some(Does::Pick(0)));
        // Not at its edge: the shell's own.
        assert_eq!(chip_key(&chips, 14, Press::Left), None);
        assert_eq!(chip_key(&chips, 13, Press::Right), None);
        assert_eq!(chip_key(&chips, 8, Press::Backspace), None);
        assert_eq!(chip_key(&chips, 4, Press::Left), None);
    }

    #[test]
    fn words_are_split_as_the_shell_splits_them() {
        let c: Vec<char> = "mpv 'My Clips/a b.mp4' x\\ y.txt | grep \"o\"k".chars().collect();
        let w = words(&c);
        let v: Vec<(&str, bool)> = w.iter().map(|w| (w.value.as_str(), w.command)).collect();
        assert_eq!(v, vec![("mpv", true), ("My Clips/a b.mp4", false), ("x y.txt", false), ("grep", true), ("ok", false)]);
        assert_eq!(c[w[1].start..w[1].end].iter().collect::<String>(), "'My Clips/a b.mp4'");
        let open: Vec<char> = "echo 'half".chars().collect();
        assert!(words(&open)[1].open);
    }

    #[test]
    fn paths_and_links_on_a_line_are_chips() {
        let files = ["src/main.rs", "~/Videos/clip.mp4", "out.mp4", "My Clips/a b.mp4", "./run.sh", "Makefile"];
        assert_eq!(
            chips("ffmpeg -i ~/Videos/clip.mp4 -vf scale=1280:-2 out.mp4", &files),
            vec![("~/Videos/clip.mp4".into(), ChipKind::File), ("out.mp4".into(), ChipKind::File)]
        );
        assert_eq!(chips("curl -sL https://example.com/a?b=1 | jq '.rows'", &files), vec![("https://example.com/a?b=1".into(), ChipKind::Url)]);
        assert_eq!(chips("mpv 'My Clips/a b.mp4' --loop", &files), vec![("'My Clips/a b.mp4'".into(), ChipKind::File)]);
        // The command is not one, unless it is a path; a flag, a variable,
        // a pattern, a quote still open, a word not on disk are none.
        assert_eq!(chips("./run.sh Makefile", &files), vec![("./run.sh".into(), ChipKind::File), ("Makefile".into(), ChipKind::File)]);
        assert_eq!(chips("Makefile src/main.rs", &files), vec![("src/main.rs".into(), ChipKind::File)]);
        assert!(chips("ls --file=src/main.rs $HOME/x *.rs 'src/main.rs", &files).is_empty());
        assert!(chips("cat src/mai", &files).is_empty());
        assert!(chips("curl -H \"Accept: json\"", &files).is_empty());
        assert_eq!(chips("cat < src/main.rs > out.mp4", &files).len(), 2);
    }
}
