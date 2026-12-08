//! Links in what a pane shows: the URL under the pointer has a chip, a
//! soft tint, behind it and the hand, and a click opens it in the browser
//! (a Ctrl click in a program that takes the mouse). A URL that runs on
//! past the end of a row, wrapped, is one link across the rows. A path that is there on disk is a link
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

#[derive(Clone)]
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

/// Addresses with no scheme a server prints ("listening on
/// 192.168.1.20:8080"): an IPv4 address (with a port or not), localhost or
/// an IPv6 one in brackets with a port, and a path after either: where
/// each starts and ends, and the URL it opens (http://). Not one inside a
/// URL `urls` found, nor a version (v1.2.3.4, 10.0.19041.1).
pub fn hosts(line: &[char]) -> Vec<(usize, usize, String)> {
    let taken = urls(line);
    let mut out = Vec::new();
    let mut i = 0;
    while i < line.len() {
        // Begins a word: nothing of a name, a number or a path before it.
        let fresh = i == 0 || !(line[i - 1].is_alphanumeric() || "._-/:@[".contains(line[i - 1]));
        let found = if fresh && !taken.iter().any(|(s, e)| i >= *s && i < *e) { host_at(line, i) } else { None };
        match found {
            Some(end) => {
                let text: String = line[i..end].iter().collect();
                out.push((i, end, format!("http://{text}")));
                i = end;
            }
            None => i += 1,
        }
    }
    out
}

/// Where an address that begins at `i` ends, if one does (see hosts).
fn host_at(line: &[char], i: usize) -> Option<usize> {
    let digits = |mut j: usize| {
        let from = j;
        while j < line.len() && line[j].is_ascii_digit() {
            j += 1;
        }
        (j > from).then_some(j)
    };
    let starts = |j: usize, s: &str| s.chars().enumerate().all(|(k, c)| line.get(j + k) == Some(&c));
    // The host, and whether a port must follow (no address is a bare word).
    let (mut end, needs_port) = if starts(i, "localhost") {
        (i + "localhost".len(), true)
    } else if line[i] == '[' {
        let close = (i + 1..line.len()).take_while(|&j| line[j].is_ascii_hexdigit() || line[j] == ':' || line[j] == ']').find(|&j| line[j] == ']')?;
        (close > i + 2 && line[i + 1..close].contains(&':')).then_some((close + 1, true))?
    } else {
        let mut j = i;
        for part in 0..4 {
            if part > 0 {
                (line.get(j) == Some(&'.')).then_some(())?;
                j += 1;
            }
            let e = digits(j)?;
            let n: String = line[j..e].iter().collect();
            (e - j <= 3 && n.parse::<u32>().ok()? <= 255).then_some(())?;
            j = e;
        }
        (j, false)
    };
    // Not a fifth part, nor a name going on (10.0.19041.1, 1.2.3.4a).
    if line.get(end).is_some_and(|c| c.is_alphanumeric() || *c == '_') || (line.get(end) == Some(&'.') && line.get(end + 1).is_some_and(|c| c.is_ascii_digit())) {
        return None;
    }
    if line.get(end) == Some(&':') {
        match digits(end + 1) {
            Some(e) if e - end - 1 <= 5 && !line.get(e).is_some_and(|c| c.is_alphanumeric() || *c == '.' && line.get(e + 1).is_some_and(|c| c.is_ascii_digit())) => end = e,
            _ if needs_port => return None,
            _ => {}
        }
    } else if needs_port {
        return None;
    }
    // A path after it, as a URL's goes (its last full stop or unopened
    // bracket not its own).
    if line.get(end) == Some(&'/') {
        let start = end;
        while end < line.len() && !line[end].is_whitespace() && !"<>\"'`|".contains(line[end]) {
            end += 1;
        }
        while end > start + 1 && ".,;:!?)]}".contains(line[end - 1]) {
            end -= 1;
        }
    }
    Some(end)
}

/// The folder a listing command (`ls media`, `eza -l src`, `ll ~/x`)
/// lists, when it names one: the names it prints are in it.
pub fn listing_dir(command: &str, cwd: &std::path::Path) -> Option<std::path::PathBuf> {
    let mut words = command.split_whitespace();
    let program = words.next()?.rsplit('/').next()?;
    if !["ls", "ll", "la", "l", "lsd", "exa", "eza", "dir", "tree"].contains(&program) {
        return None;
    }
    let dir = words.filter(|w| !w.starts_with('-')).last()?;
    let dir = dir.trim_matches(|c| c == '"' || c == '\'');
    let path = match dir.strip_prefix("~/") {
        Some(rest) => crate::pty::home().join(rest),
        None if dir == "~" => crate::pty::home(),
        None => cwd.join(dir),
    };
    path.is_dir().then_some(path)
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
    // A program wraps its text at a width of its own, an indent in and some
    // columns short of the edge (agy's sign-in URL): the width the rows of
    // a run at one indent (no blank row between) reach at most.
    let width_of_run = |y: usize| {
        let Some(indent) = first(y) else { return 0 };
        let same = |r: usize| first(r) == Some(indent);
        let (mut a, mut b) = (y, y);
        while a > 0 && same(a - 1) {
            a -= 1;
        }
        while b + 1 < rows.len() && same(b + 1) {
            b += 1;
        }
        (a..=b).map(end).max().unwrap_or(0)
    };
    let goes_on = |y: usize| {
        let (Some(from), Some(next)) = (first(y), first(y + 1)) else { return false };
        if next != from && next != 0 {
            return false;
        }
        // Wrapped by the terminal, at its edge.
        if end(y) + 2 >= cols {
            return true;
        }
        // Wrapped by the program: the row as wide as its run is, the run wide,
        // and the next row not a link of its own (a list of URLs stays apart).
        let next_text: String = row(y + 1)[next..].iter().take(8).collect();
        let wide = width_of_run(y);
        let new_link = ["http:", "https:", "file:", "ftp:"].iter().any(|s| next_text.starts_with(s));
        end(y) >= wide && wide * 10 >= cols * 6 && !new_link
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
        // hidden): all the cells of the row that have it.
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
        let url = urls(&joined).into_iter().find(|(s, e)| at >= *s && at < *e).map(|(s, e)| (s, e, joined[s..e].iter().collect::<String>()));
        // Else an address a server printed, with no scheme (opened over http).
        let url = url.or_else(|| hosts(&joined).into_iter().find(|(s, e, _)| at >= *s && at < *e));
        let (start, end, target) = match url {
            Some((s, e, u)) => (s, e, Target::Url(u)),
            None => {
                let cwd = p.pty.cwd()?;
                // A name in what `ls media` printed is in media: looked for
                // there first, then in the pane's folder.
                let (_, offset, _) = p.term.scrollbar();
                let row = offset + y as u64;
                let listed = p.shell.blocks.iter().rev().find(|b| b.row < row && row <= b.end).and_then(|b| listing_dir(&b.command, &cwd));
                listed.and_then(|dir| path_at(&joined, at, &dir)).or_else(|| path_at(&joined, at, &cwd))?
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

    /// The link under the pointer is the one lit: a chip behind it as the
    /// pointer is on it, and the hand where a click opens it.
    pub(super) fn update_link(&mut self) {
        // On the link's card (card.rs): the link is that one still, whatever
        // asks again (a modifier said changed as the window takes a click).
        if self.card.as_ref().is_some_and(|c| c.rect.contains(self.pointer.0, self.pointer.1)) {
            return;
        }
        let free =self.palette.is_none() && self.settings.is_none() && self.menu.is_none() && self.drag.is_none() && self.mouse_held.is_none();
        let found = if free { self.link_at_point(self.pointer) } else { None };
        let before = self.link.as_ref().map(|l| (l.pane, l.spans.clone()));
        let after = found.as_ref().map(|l| (l.pane, l.spans.clone()));
        if before != after {
            for id in [before.map(|b| b.0), after.as_ref().map(|a| a.0)].into_iter().flatten() {
                if let Some(p) = self.panes.get_mut(&id) {
                    p.full = true;
                }
            }
            // Another link (or none): its card, if one was open, goes; the
            // new one's opens once the pointer rests on it (card.rs).
            if self.card.is_some() {
                self.close_card();
            }
            self.card_due = found.as_ref().map(|_| Instant::now() + super::card::CARD_AFTER);
            self.link = found;
            self.redraw();
        }
        if let (Some(w), Some(_)) = (&self.window, &self.link) {
            w.set_cursor(CursorIcon::Pointer);
        }
    }

    /// Whether a click opens a link: one is lit (its chip shown). A click
    /// on it is the link's even in a program that takes the mouse (Claude
    /// Code, an editor, a pager): the chip and the hand say so.
    pub(super) fn link_clicks(&self) -> bool {
        self.link.is_some()
    }

    /// Opens the link lit, in the browser. True when there was one.
    pub(super) fn open_link(&mut self) -> bool {
        let Some(link) = self.link.take() else { return false };
        match link.target {
            Target::Url(url) => {
                let _ = std::process::Command::new("xdg-open").arg(&url).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn();
            }
            // A file opens in your editor in a pane to the right, at its line.
            // A picture or a video opens in jog (the desktop's viewer without it).
            Target::File(path, _) if super::card::media_of(&path).is_some() => {
                if super::card::jog() {
                    super::card::open_in_jog(&path);
                } else {
                    let _ = std::process::Command::new("xdg-open").arg(&path).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn();
                }
            }
            Target::File(path, line) => {
                let editor =std::env::var("VISUAL").or_else(|_| std::env::var("EDITOR")).ok().filter(|e| !e.is_empty()).unwrap_or_else(|| "vi".into());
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
    use super::{hosts, joined_line, urls};

    /// The addresses in a line, as their text and the URL each opens.
    fn addrs(line: &str) -> Vec<(String, String)> {
        let c: Vec<char> = line.chars().collect();
        hosts(&c).into_iter().map(|(s, e, u)| (c[s..e].iter().collect(), u)).collect()
    }

    #[test]
    fn an_ip_address_a_server_prints_is_a_link() {
        assert_eq!(addrs("listening on 192.168.1.20:8080, ok"), [("192.168.1.20:8080".into(), "http://192.168.1.20:8080".into())]);
        assert_eq!(addrs("ping 10.0.0.1."), [("10.0.0.1".into(), "http://10.0.0.1".into())]);
        assert_eq!(addrs("(127.0.0.1:3000/api/v1)"), [("127.0.0.1:3000/api/v1".into(), "http://127.0.0.1:3000/api/v1".into())]);
        assert_eq!(addrs("Local: localhost:5173/"), [("localhost:5173/".into(), "http://localhost:5173/".into())]);
        assert_eq!(addrs("bound [::1]:8080"), [("[::1]:8080".into(), "http://[::1]:8080".into())]);
    }

    #[test]
    fn what_only_looks_like_an_address_is_not() {
        for line in ["v1.2.3.4", "build 10.0.19041.1", "999.1.1.1", "1.2.3", "on localhost here", "a1.2.3.4", "1.2.3.4a", "x/1.2.3.4", "see https://10.0.0.1:80/x"] {
            assert!(addrs(line).is_empty(), "{line}: {:?}", addrs(line));
        }
    }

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
    fn a_url_a_program_wrapped_an_indent_in_and_short_of_the_edge_is_one_link() {
        // agy's sign-in, as it came: one column in, its rows 131 wide on a
        // screen 140 wide, a blank row and a rule after.
        let lines = [
            " Your browser should open automatically. If not:",
            "",
            " https://accounts.google.com/o/oauth2/auth?access_type=offline&client_id=1071006060591-tmhssin2h21lcre235vtolojh4g403ep.apps.googleu",
            " sercontent.com&code_challenge=Wsku3vH2b8hWI2K57nYexUfrrk4fzIySQQhQn2cD7KE&code_challenge_method=S256&prompt=consent&redirect_uri=ht",
            " tps%3A%2F%2Fantigravity.google%2Foauth-callback&response_type=code&scope=https%3A%2F%2Fwww.googleapis.com%2Fauth%2Fcloud-platform+h",
            " auth%2Faicode+openid&state=QIhBRUB8xh3S9zLKFA_G7Q",
            "",
            " Copy and paste the URL or click on the link below:",
        ];
        let rows = screen(&lines, 140);
        let whole: String = lines[2..6].iter().map(|l| l.trim()).collect();
        for (y, x) in [(2, 10), (4, 60), (5, 5)] {
            let (text, at, _) = joined_line(&rows, 140, y, x).unwrap();
            let found: Vec<String> = urls(&text).into_iter().filter(|(s, e)| at >= *s && at < *e).map(|(s, e)| text[s..e].iter().collect()).collect();
            assert_eq!(found, vec![whole.clone()], "from row {y}");
        }
    }

    #[test]
    fn a_list_of_urls_stays_apart() {
        let lines = [
            " https://example.com/a-very-long-path/that/goes/on/and/on/for/a/while/here/and/there/some/more",
            " https://example.com/b",
        ];
        let rows = screen(&lines, 140);
        let (text, _, _) = joined_line(&rows, 140, 0, 5).unwrap();
        assert!(!text.iter().collect::<String>().contains("/morehttps"), "{}", text.iter().collect::<String>());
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
    // A bare word (ls's `src`, `Makefile`) only when it is a file or
    // folder in the pane's own folder; one with a slash or a dot anywhere.
    if !word.contains('/') && !word.contains('.') && (word.chars().count() < 2 || !cwd.join(&word).exists()) {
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

#[cfg(test)]
mod bare_tests {
    use super::{path_at, Target};

    #[test]
    fn a_bare_name_in_the_folder_is_a_path() {
        let dir = std::env::temp_dir().join(format!("jot-bare-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("notes.txt"), "x").unwrap();
        let line: Vec<char> = "media  notes.txt  src".chars().collect();
        let got = path_at(&line, 19, &dir);
        assert!(matches!(got, Some((18, 21, Target::Folder(_)))), "{got:?}");
        assert!(path_at(&line, 1, &dir).is_none(), "media is not there");
        // What `ls media` prints is in media.
        std::fs::create_dir_all(dir.join("media")).unwrap();
        std::fs::write(dir.join("media/red.png"), "x").unwrap();
        let media = super::listing_dir("ls --color=auto media", &dir).unwrap();
        assert_eq!(media, dir.join("media"));
        assert!(super::listing_dir("ls", &dir).is_none());
        assert!(super::listing_dir("cat media", &dir).is_none());
        let line: Vec<char> = "green.mp4  red.png  shots".chars().collect();
        assert!(matches!(path_at(&line, 12, &media), Some((11, 18, Target::File(..)))));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
