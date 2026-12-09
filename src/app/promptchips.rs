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
    let meta = std::fs::metadata(expand(value, cwd)).ok()?;
    Some(if meta.is_dir() { ChipKind::Folder } else { ChipKind::File })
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

/// What jot keeps of the prompt's chips.
#[derive(Default)]
pub struct State {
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
        let mut cells = Vec::new();
        let norm = |c: char| if c == '\0' { ' ' } else { c };
        p.term.screen_row(r0, cols, &mut cells);
        let shown: String = cells.iter().take(x0 as usize).map(|c| norm(c.ch)).collect();
        if shown.trim_end() != p.shell.prompt_shown.trim_end() {
            return None;
        }
        let mut line = PromptLine::default();
        let mut row = r0;
        loop {
            if row != r0 {
                p.term.screen_row(row, cols, &mut cells);
            }
            let from = if row == r0 { x0 as usize } else { 0 };
            for (x, c) in cells.iter().enumerate().skip(from) {
                line.text.push(norm(c.ch));
                line.cells.push((row, x as u16));
            }
            // The line goes on in the next row: the cursor is there, or this
            // one is full to its edge.
            let full = cells.last().is_some_and(|c| norm(c.ch) != ' ');
            if row >= crow && !full || row > crow + 4 || cells.is_empty() {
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
        let remote = crate::mux::split_id(id).0 != 0 || p.pty.remote();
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
                    let y = (row - offset) as u16;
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
    pub(super) fn prompt_picked(&self, _id: PaneId) -> Option<usize> {
        None
    }

    /// The setting turned off: every chip, and all open for them, gone.
    pub(super) fn prompt_chips_off(&mut self) {
        self.pchips = State::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chips(line: &str, files: &[&str]) -> Vec<(String, ChipKind)> {
        let c: Vec<char> = line.chars().collect();
        find_chips(&c, &mut |v| files.contains(&v).then_some(if v.ends_with('/') { ChipKind::Folder } else { ChipKind::File }))
            .into_iter()
            .map(|ch| (c[ch.start..ch.end].iter().collect(), ch.kind))
            .collect()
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
