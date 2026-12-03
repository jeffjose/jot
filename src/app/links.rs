//! Links in what a pane shows: with Ctrl held, the URL under the pointer
//! is underlined, and a Ctrl click opens it in the browser, as in VS
//! Code's terminal. A URL that runs on past the end of a row, wrapped,
//! is one link across the rows. A path that is there on disk is a link
//! too: a file opens in your editor in a pane to the right, at the line
//! after it (`src/app.rs:42`), and a folder opens a pane in it.

use super::*;
use crate::vt::Span;
use std::path::PathBuf;

/// What a link goes to.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Url(String),
    /// A file, and the line named after it.
    File(PathBuf, Option<u32>),
    Folder(PathBuf),
}

impl Target {
    /// As copied: the URL, or the path (a file's line after it).
    pub fn text(&self) -> String {
        match self {
            Target::Url(u) => u.clone(),
            Target::File(p, Some(n)) => format!("{}:{n}", p.display()),
            Target::File(p, None) | Target::Folder(p) => p.display().to_string(),
        }
    }
}

pub struct Link {
    pub pane: PaneId,
    pub spans: Vec<Span>,
    pub target: Target,
}

/// The URLs in a line of text: where each starts and ends (end not
/// included), by character.
pub fn urls(line: &[char]) -> Vec<(usize, usize)> {
    let text: String = line.iter().collect();
    let mut out = Vec::new();
    let mut from = 0;
    while from < line.len() {
        let rest: String = line[from..].iter().collect();
        let Some(at) = ["https://", "http://", "file://", "ftp://"].iter().filter_map(|s| rest.find(s)).min() else { break };
        // Byte offset to character offset.
        let start = from + rest[..at].chars().count();
        let mut end = start;
        while end < line.len() && !line[end].is_whitespace() && !"<>\"'`|".contains(line[end]) {
            end += 1;
        }
        // A sentence's full stop or a closing bracket is not the link's,
        // unless the link opened that bracket.
        while end > start {
            let c = line[end - 1];
            let opened = |o: char, cl: char| c == cl && line[start..end].iter().filter(|&&x| x == o).count() >= line[start..end].iter().filter(|&&x| x == cl).count();
            if ".,;:!?".contains(c) || (")]}".contains(c) && !(opened('(', ')') || opened('[', ']') || opened('{', '}'))) {
                end -= 1;
            } else {
                break;
            }
        }
        if end - start > 8 {
            out.push((start, end));
        }
        from = end.max(start + 1);
    }
    let _ = text;
    out
}

/// The line of text a cell (`x`, `y`) is in, its rows joined: those of a
/// line the terminal wrapped, and those a program wrapped itself (agy's
/// sign-in URL, broken a column or two short of the edge). A row goes on
/// in the next when its text reaches within two columns of the edge and
/// the next one's begins where its own does, or at the left edge. The
/// text, where the cell is in it, and each character's (row, column).
fn joined_line(rows: &[Vec<char>], cols: usize, y: usize, x: usize) -> Option<(Vec<char>, usize, Vec<(usize, usize)>)> {
    let row = |y: usize| rows.get(y).map(|r| r.as_slice()).unwrap_or(&[]);
    let blank = |c: &char| c.is_whitespace() || *c == '\0';
    let first = |y: usize| row(y).iter().position(|c| !blank(c));
    let end = |y: usize| row(y).iter().rposition(|c| !blank(c)).map(|i| i + 1).unwrap_or(0);
    let goes_on = |y: usize| {
        let (Some(from), Some(next)) = (first(y), first(y + 1)) else { return false };
        end(y) + 2 >= cols && (next == from || next == 0)
    };
    let mut top = y;
    while top > 0 && goes_on(top - 1) {
        top -= 1;
    }
    let mut bottom = y;
    while bottom + 1 < rows.len() && goes_on(bottom) {
        bottom += 1;
    }
    let (mut text, mut cells, mut at) = (Vec::new(), Vec::new(), None);
    for r in top..=bottom {
        // A row the line goes on from: its text up to where it ends (the
        // columns after are not the line's); the next from where it begins.
        let from = if r == top { 0 } else { first(r).unwrap_or(0) };
        let to = if r == bottom { row(r).len().max(x + 1) } else { end(r) };
        for c in from..to {
            if r == y && c == x {
                at = Some(text.len());
            }
            text.push(row(r).get(c).copied().filter(|c| *c != '\0').unwrap_or(' '));
            cells.push((r, c));
        }
    }
    Some((text, at?, cells))
}

impl App {
    /// The link under a cell of a pane, if there is one.
    pub(super) fn link_at(&self, id: PaneId, x: u16, y: u16) -> Option<Link> {
        let p = self.panes.get(&id)?;
        // A link the program put on its text (OSC 8: "Click here", the URL
        // hidden): all the cells of the row that have it, underlined.
        if let Some(uri) = p.term.hyperlink(x, y) {
            let same = |c: u16| p.term.hyperlink(c, y).as_deref() == Some(uri.as_str());
            let (mut x0, mut x1) = (x, x);
            while x0 > 0 && same(x0 - 1) {
                x0 -= 1;
            }
            while x1 + 1 < p.cols && same(x1 + 1) {
                x1 += 1;
            }
            return Some(Link { pane: id, spans: vec![Span { y, x0, x1 }], target: Target::Url(uri) });
        }
        let rows: Vec<Vec<char>> = p.lines.iter().map(|r| r.iter().take(p.cols as usize).copied().collect()).collect();
        let (joined, at, cells) = joined_line(&rows, p.cols as usize, y as usize, x as usize)?;
        let (start, end, target) = match urls(&joined).into_iter().find(|(s, e)| at >= *s && at < *e) {
            Some((s, e)) => (s, e, Target::Url(joined[s..e].iter().collect())),
            None => {
                let cwd = p.pty.cwd()?;
                path_at(&joined, at, &cwd)?
            }
        };
        // Its cells, row by row: an underline a row.
        let mut spans: Vec<Span> = Vec::new();
        for &(ry, rx) in &cells[start..end] {
            match spans.last_mut() {
                Some(s) if s.y as usize == ry && s.x1 as usize + 1 == rx => s.x1 = rx as u16,
                _ => spans.push(Span { y: ry as u16, x0: rx as u16, x1: rx as u16 }),
            }
        }
        Some(Link { pane: id, spans, target })
    }

    /// The link or path at a point of the window, if any.
    pub(super) fn link_at_point(&self, (x, y): (i32, i32)) -> Option<Link> {
        self.pane_at(x, y).and_then(|(id, (cx, cy))| self.link_at(id, cx, cy))
    }

    /// The link under the pointer is the one lit: underlined as the
    /// pointer is on it, a tooltip saying how to open it (tooltip.rs);
    /// with Ctrl held, the hand, and a click opens it.
    pub(super) fn update_link(&mut self) {
        let free = self.palette.is_none() && self.settings.is_none() && self.menu.is_none() && self.drag.is_none() && self.mouse_held.is_none();
        let found = if free { self.link_at_point(self.pointer) } else { None };
        let before = self.link.as_ref().map(|l| (l.pane, l.spans.clone()));
        let after = found.as_ref().map(|l| (l.pane, l.spans.clone()));
        if before != after {
            for id in [before.map(|b| b.0), after.as_ref().map(|a| a.0)].into_iter().flatten() {
                if let Some(p) = self.panes.get_mut(&id) {
                    p.full = true;
                }
            }
            self.link = found;
            self.redraw();
        }
        if let (Some(w), Some(_), true) = (&self.window, &self.link, self.mods.control_key()) {
            w.set_cursor(CursorIcon::Pointer);
        }
    }

    /// Opens the link lit, in the browser. True when there was one.
    pub(super) fn open_link(&mut self) -> bool {
        let Some(link) = self.link.take() else { return false };
        match link.target {
            Target::Url(url) => {
                let _ = std::process::Command::new("xdg-open").arg(&url).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn();
            }
            // A file opens in your editor in a pane to the right, at its line.
            Target::File(path, line) => {
                let editor = std::env::var("VISUAL").or_else(|_| std::env::var("EDITOR")).ok().filter(|e| !e.is_empty()).unwrap_or_else(|| "vi".into());
                let at = line.map(|n| format!(" +{n}")).unwrap_or_default();
                let cwd = path.parent().map(|p| p.to_path_buf()).unwrap_or_else(pty::home);
                let quoted = format!("'{}'", path.display().to_string().replace('\'', "'\\''"));
                self.split_with(Dir::Across, Start { cmd: format!("{editor}{at} {quoted}"), cwd, pane: None, host: None, key: None });
            }
            Target::Folder(path) => self.split_with(Dir::Across, Start { cmd: String::new(), cwd: path, pane: None, host: None, key: None }),
        }
        if let Some(p) = self.panes.get_mut(&link.pane) {
            p.full = true;
        }
        true
    }

    /// The link's underline in pane `id`, if it has the lit one.
    pub(super) fn link_spans(&self, id: PaneId) -> Vec<Span> {
        self.link.as_ref().filter(|l| l.pane == id).map(|l| l.spans.clone()).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::{joined_line, urls};

    /// Rows as a screen 237 wide has them, each `cols` wide.
    fn screen(lines: &[&str], cols: usize) -> Vec<Vec<char>> {
        lines.iter().map(|l| { let mut c: Vec<char> = l.chars().collect(); c.resize(cols, ' '); c }).collect()
    }

    const AGY: [&str; 4] = [
        "https://accounts.google.com/o/oauth2/auth?access_type=offline&client_id=1071006060591-tmhssin2h21lcre235vtolojh4g403ep.apps.googleusercontent.com&code_challenge=Wsku3vH2b8hWI2K57nYexUfrrk4fzIySQQhQn2cD7KE&code_challenge_method=S256&prom",
        "pt=consent&redirect_uri=https%3A%2F%2Fantigravity.google%2Foauth-callback&response_type=code&scope=https%3A%2F%2Fwww.googleapis.com%2Fauth%2Fcloud-platform+https%3A%2F%2Fwww.googleapis.com%2Fauth%2Fuserinfo.email+https%3A%2F%2Fwww.googl",
        "eapis.com%2Fauth%2Fuserinfo.profile+https%3A%2F%2Fwww.googleapis.com%2Fauth%2Fcclog+https%3A%2F%2Fwww.googleapis.com%2Fauth%2Fexperimentsandconfigs+https%3A%2F%2Fwww.googleapis.com%2Fauth%2Faicode+openid&state=QIhBRUB8xh3S9zLKFA_G7Q",
        "Copy and paste the URL or click on the link below:",
    ];

    #[test]
    fn a_url_a_program_wrapped_short_of_the_edge_is_one_link() {
        // agy's sign-in URL: its rows 236 wide on a screen 237 wide.
        let rows = screen(&AGY, 237);
        for (y, x) in [(0, 5), (1, 40), (2, 100)] {
            let (text, at, cells) = joined_line(&rows, 237, y, x).unwrap();
            let found: Vec<String> = urls(&text).into_iter().filter(|(s, e)| at >= *s && at < *e).map(|(s, e)| text[s..e].iter().collect()).collect();
            assert_eq!(found, vec![format!("{}{}{}", AGY[0], AGY[1], AGY[2])], "from row {y}");
            assert_eq!(cells[text.len() - 1].0, 2, "the link ends on the third row");
        }
    }

    #[test]
    fn a_short_row_does_not_go_on_in_the_next() {
        let rows = screen(&["see https://example.com/a", "and more"], 80);
        let (text, _, _) = joined_line(&rows, 80, 0, 6).unwrap();
        assert_eq!(text.iter().collect::<String>().trim_end(), "see https://example.com/a");
    }

    fn found(s: &str) -> Vec<String> {
        let c: Vec<char> = s.chars().collect();
        urls(&c).into_iter().map(|(a, b)| c[a..b].iter().collect()).collect()
    }

    #[test]
    fn finds_urls() {
        assert_eq!(found("see https://example.com/a?b=1."), vec!["https://example.com/a?b=1"]);
        assert_eq!(found("(https://en.wikipedia.org/wiki/Rust_(language))"), vec!["https://en.wikipedia.org/wiki/Rust_(language)"]);
        assert_eq!(found("a http://x.io/1 and https://y.io/2"), vec!["http://x.io/1", "https://y.io/2"]);
        assert!(found("no links here").is_empty());
    }
}

/// The path around character `at` of a line, if there is one on disk:
/// a word with a slash or a dot in it, `~` for home, relative to `cwd`,
/// with a `:line` (and `:column`) after it kept for a file.
pub fn path_at(line: &[char], at: usize, cwd: &std::path::Path) -> Option<(usize, usize, Target)> {
    let stop = |c: char| c.is_whitespace() || "\"'`<>()[]{}|,;".contains(c);
    if at >= line.len() || stop(line[at]) {
        return None;
    }
    let mut start = at;
    while start > 0 && !stop(line[start - 1]) {
        start -= 1;
    }
    let mut end = at;
    while end < line.len() && !stop(line[end]) {
        end += 1;
    }
    // A full stop or a colon at the end belongs to the sentence.
    while end > start && ".:".contains(line[end - 1]) {
        end -= 1;
    }
    let word: String = line[start..end].iter().collect();
    if !word.contains('/') && !word.contains('.') {
        return None;
    }
    // `path:line:col`, the numbers taken off.
    let mut parts: Vec<&str> = word.split(':').collect();
    let mut numbers = Vec::new();
    while parts.len() > 1 && parts.last().is_some_and(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit())) {
        numbers.insert(0, parts.pop().unwrap().parse::<u32>().ok()?);
    }
    let name = parts.join(":");
    let name = name.strip_prefix("a/").or_else(|| name.strip_prefix("b/")).filter(|_| !std::path::Path::new(&name).exists()).unwrap_or(&name);
    let path = if let Some(rest) = name.strip_prefix("~/") {
        crate::pty::home().join(rest)
    } else {
        cwd.join(name)
    };
    let meta = std::fs::metadata(&path).ok()?;
    let target = if meta.is_dir() { Target::Folder(path) } else { Target::File(path, numbers.first().copied()) };
    Some((start, end, target))
}
