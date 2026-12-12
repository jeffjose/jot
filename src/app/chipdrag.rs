//! A chip dragged ("jot: send to, and machines" canvas, board 2, and the
//! chip drag on the chip menus canvas): a path, a link, a hash, pressed on
//! and moved past a few pixels, follows the pointer. Over a pane of the
//! same machine the pane says "Insert path" and a drop puts the path at its
//! cursor (relative to its folder when the file is under it); over a pane on
//! another machine a file says "Send to skyfall" and a drop sends it there,
//! its path pasted at that pane once it has all come. A file dropped from
//! the desktop does the same.

use super::*;
use std::path::PathBuf;

/// What is being dragged over the panes.
#[derive(Clone)]
pub(super) enum Carried {
    Chip(links::Link),
    /// A file from the desktop, held over the window.
    File(PathBuf),
}

/// What a drop on a pane does.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum DropDo {
    /// This text put at its cursor.
    Insert(String),
    /// The file at this path, on machine `from`, sent to the pane's
    /// machine and its path pasted there.
    Send(usize, String),
}

impl App {
    /// What dropping `what` on pane `on` does, and what the pane says of it.
    pub(super) fn drop_on(&self, what: &Carried, on: PaneId) -> Option<(DropDo, String)> {
        let to = crate::mux::split_id(on).0;
        let cwd = self.panes.get(&on).and_then(|p| p.pty.cwd());
        let as_path = |path: &std::path::Path| {
            let written = match &cwd {
                Some(c) => transfers::relative_to(path, c),
                None => path.display().to_string(),
            };
            // (Quoted, as the pane needs, when it is dropped: drop_word.)
            written
        };
        match what {
            Carried::File(path) => {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                if to == 0 {
                    Some((DropDo::Insert(as_path(path)), "Insert path".into()))
                } else if crate::fsprobe::is_file(path) {
                    Some((DropDo::Send(0, path.display().to_string()), format!("Send {name} to {}", self.machine_name(to))))
                } else {
                    None
                }
            }
            Carried::Chip(link) => {
                let from = crate::mux::split_id(link.pane).0;
                match &link.target {
                    links::Target::File(path, _) | links::Target::Folder(path) if from == to => Some((DropDo::Insert(as_path(path)), "Insert path".into())),
                    links::Target::File(path, _) => Some((DropDo::Send(from, path.display().to_string()), format!("Send to {}", self.machine_name(to)))),
                    links::Target::Folder(_) => None,
                    links::Target::Url(u) => Some((DropDo::Insert(u.clone()), "Insert link".into())),
                    links::Target::Text(t, _) => Some((DropDo::Insert(t.clone()), "Insert".into())),
                }
            }
        }
    }

    /// The pane under the pointer, while something is carried over it.
    fn drop_target(&self) -> Option<PaneId> {
        self.pane_at(self.pointer.0, self.pointer.1).map(|(id, _)| id)
    }

    /// A press on a chip, moved past a few pixels: the chip is carried, and
    /// the selection the press began is not made.
    pub(super) fn chip_drag_start(&mut self, link: links::Link) {
        if let Some(p) = self.panes.get_mut(&link.pane) {
            p.term.clear_selection();
            p.full = true;
        }
        self.close_card();
        self.carried = Some(Carried::Chip(link));
        self.redraw();
    }

    /// Let go: dropped on the pane under the pointer.
    pub(super) fn carried_drop(&mut self) {
        let Some(what) = self.carried.take() else { return };
        self.full = true;
        self.redraw();
        let Some(on) = self.drop_target() else { return };
        match self.drop_on(&what, on).map(|(d, _)| d) {
            Some(DropDo::Insert(text)) => {
                let text = self.drop_word(on, &text);
                if let Some(p) = self.panes.get(&on) {
                    p.pty.write(&p.term.encode_paste(&text));
                }
                self.set_focus(on);
            }
            Some(DropDo::Send(from, path)) => {
                self.send_file(from, &path, crate::mux::split_id(on).0, Some(on));
                self.set_focus(on);
            }
            None => {}
        }
    }

    /// The pane under the pointer said what a drop on it does, and the
    /// chip by the pointer.
    pub(super) fn draw_carried(&mut self) {
        let Some(what) = self.carried.clone() else { return };
        let c = self.cur_theme.chrome();
        let scale = self.scale;
        let px = |v: f32| (v * scale).round() as i32;
        if let Some(on) = self.drop_target() {
            if let (Some((_, say)), Some(r)) = (self.drop_on(&what, on), self.panes.get(&on).map(|p| p.rect)) {
                let inner = Rect { x: r.x + px(10.0), y: r.y + px(10.0), w: r.w - px(20.0), h: r.h - px(20.0) };
                self.float_save(inner);
                self.canvas.round_fill(inner, px(8.0), 0x000000, 110);
                self.canvas.ring(inner, px(8.0), px(1.5).max(1), c.dim);
                let tw = self.fonts.ui.width(&say);
                let ty = inner.y + (inner.h - self.fonts.ui.height) / 2;
                self.canvas.text(&mut self.fonts.ui, &say, (inner.x + (inner.w - tw) / 2) as f32, ty, c.text, inner);
                self.damage.push(inner);
            }
        }
        if let Carried::Chip(link) = &what {
            let label = match &link.target {
                links::Target::File(p, _) | links::Target::Folder(p) => p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                other => other.text(),
            };
            let w = (self.fonts.ui.width(&label) + px(18.0)).min(px(320.0));
            let h = self.fonts.ui.height + px(10.0);
            let r = Rect { x: self.pointer.0 + px(12.0), y: self.pointer.1 + px(10.0), w, h };
            self.float_save(r);
            self.canvas.round_fill(r, px(6.0), mix(c.panel, c.text, 40), 255);
            self.canvas.text_fit(&mut self.fonts.ui, &label, r.x + px(9.0), r.y + px(5.0), w - px(18.0), c.text, r);
            self.damage.push(r);
        }
    }

    /// A file from the desktop held over the window, dropped, or taken away.
    pub(super) fn file_hovered(&mut self, path: Option<PathBuf>) {
        self.carried = path.map(Carried::File);
        self.desk_pointer();
        self.full = true;
        self.redraw();
    }

    pub(super) fn file_dropped(&mut self, path: PathBuf) {
        self.desk_pointer();
        self.carried = Some(Carried::File(path));
        self.carried_drop();
    }

    /// While a file from the desktop is held over the window winit says
    /// nothing of the pointer: where it is is asked of X, and the window
    /// drawn again as it moves (follow_desk_file).
    fn desk_pointer(&mut self) {
        let Some(w) = self.window.clone() else { return };
        let (Some((sx, sy)), Ok(at)) = (quake::screen_pointer(), w.inner_position()) else { return };
        let p = (sx - at.x, sy - at.y);
        if p != self.pointer {
            self.pointer = p;
            self.full = true;
        }
    }

    /// While a file is held over the window: the pointer asked after again,
    /// and the window drawn again when it moved. True while one is.
    pub(super) fn follow_desk_file(&mut self) -> bool {
        if !matches!(self.carried, Some(Carried::File(_))) {
            return false;
        }
        let was = self.pointer;
        self.desk_pointer();
        if self.pointer != was {
            self.redraw();
        }
        true
    }
}

impl App {
    /// What a drop types at pane `on`: at a shell's prompt, quoted as that
    /// shell needs, and only when it would read it otherwise (a link's ?
    /// and &, a path's space); not inside a quote already opened on the
    /// line; in a program that is not the shell (claude, vim), as it is.
    pub(super) fn drop_word(&self, on: PaneId, raw: &str) -> String {
        let Some(p) = self.panes.get(&on) else { return raw.to_string() };
        if !self.at_shell(on) || p.term.alt_screen() {
            return raw.to_string();
        }
        let shell = p.pty.foreground().or_else(|| std::env::var("SHELL").ok()).unwrap_or_default();
        smart_quote(raw, &shell, p.shell.line.as_deref().unwrap_or(""))
    }
}

/// `raw` as a word for `shell`, typed after `before` on its line: as it
/// is when nothing in it means anything to a shell, or when `before`
/// leaves a quote open (the drop is inside it); else quoted for it.
pub(super) fn smart_quote(raw: &str, shell: &str, before: &str) -> String {
    let (mut single, mut double, mut escaped) = (false, false, false);
    for c in before.chars() {
        match c {
            _ if escaped => escaped = false,
            '\\' if !single => escaped = true,
            '\'' if !double => single = !single,
            '"' if !single => double = !double,
            _ => {}
        }
    }
    if single || double {
        return raw.to_string();
    }
    super::promptchips::quote_for(shell, raw)
}

#[cfg(test)]
mod smart_quote_tests {
    use super::smart_quote;

    #[test]
    fn only_what_a_shell_would_read_otherwise_is_quoted() {
        assert_eq!(smart_quote("https://github.com/jeffjose/jot", "bash", "git clone "), "https://github.com/jeffjose/jot");
        assert_eq!(smart_quote("src/app/chip.rs", "tcsh", "vim "), "src/app/chip.rs");
        assert_eq!(smart_quote("https://x.com/s?q=a&page=2", "bash", "curl "), "'https://x.com/s?q=a&page=2'");
        assert_eq!(smart_quote("My Docs/a b.txt", "zsh", "cat "), "'My Docs/a b.txt'");
        assert_eq!(smart_quote("https://x.com/#!/a", "tcsh", ""), "'https://x.com/#'\\!'/a'");
    }

    #[test]
    fn inside_a_quote_already_open_it_goes_as_it_is() {
        assert_eq!(smart_quote("https://x.com/s?q=a&b=2", "bash", "curl \""), "https://x.com/s?q=a&b=2");
        assert_eq!(smart_quote("https://x.com/s?q=a&b=2", "bash", "curl '"), "https://x.com/s?q=a&b=2");
        assert_eq!(smart_quote("a&b", "bash", "echo 'x' "), "'a&b'");
    }
}

#[cfg(test)]
mod every_shell_tests {
    use super::smart_quote;

    /// One awkward link, as each shell is to be handed it.
    #[test]
    fn each_shell_gets_it_in_its_own_way() {
        let link = "https://x.com/a?b=1&c=it's!";
        // tcsh and csh: ! is history even in single quotes, so outside them;
        // a login shell's -tcsh is tcsh.
        let csh = "'https://x.com/a?b=1&c=it'\\''s'\\!''";
        for shell in ["tcsh", "/usr/bin/tcsh", "-tcsh", "csh"] {
            assert_eq!(smart_quote(link, shell, ""), csh, "{shell}");
        }
        // bash, zsh, sh, dash, ksh: single quotes keep ! and $ as they are.
        let posix = "'https://x.com/a?b=1&c=it'\\''s!'";
        for shell in ["bash", "-bash", "zsh", "sh", "dash", "ksh", "/bin/bash"] {
            assert_eq!(smart_quote(link, shell, ""), posix, "{shell}");
        }
        // fish: \' inside its single quotes.
        assert_eq!(smart_quote(link, "fish", ""), "'https://x.com/a?b=1&c=it\\'s!'");
    }

    #[test]
    fn plain_words_go_bare_in_every_shell() {
        for shell in ["tcsh", "bash", "zsh", "fish", "sh"] {
            assert_eq!(smart_quote("https://github.com/jeffjose/jot", shell, ""), "https://github.com/jeffjose/jot");
            assert_eq!(smart_quote("src/app/chip.rs:120", shell, ""), "src/app/chip.rs:120");
            assert_eq!(smart_quote("~/scripts/jot", shell, ""), "~/scripts/jot");
        }
        // A space in a path after ~/ keeps ~ outside the quotes, so it is home.
        assert_eq!(smart_quote("~/My Docs", "tcsh", ""), "~/'My Docs'");
    }
}

impl App {
    /// A link's card's ↓: the path (relative to the pane's folder when under
    /// it), the link or the text typed at its pane's prompt, quoted as its
    /// shell needs, a space before it when the line has a word right there.
    pub(super) fn insert_link(&mut self, link: &links::Link) {
        let on = link.pane;
        let cwd = self.panes.get(&on).and_then(|p| p.pty.cwd());
        let raw = match &link.target {
            links::Target::File(path, _) | links::Target::Folder(path) => match &cwd {
                Some(c) => transfers::relative_to(path, c),
                None => path.display().to_string(),
            },
            links::Target::Url(u) => u.clone(),
            links::Target::Text(t, _) => t.clone(),
        };
        self.insert_word(on, &raw);
    }

    /// `raw` typed at pane `on`'s prompt as a word: quoted as its shell
    /// needs (drop_word), a space before it when the line has a word
    /// right there; the pane focused.
    pub(super) fn insert_word(&mut self, on: PaneId, raw: &str) {
        let word = self.drop_word(on, raw);
        let Some(p) = self.panes.get(&on) else { return };
        let joined = p.shell.line.as_deref().is_some_and(|l| !l.is_empty() && !l.ends_with(char::is_whitespace));
        let text = if joined { format!(" {word}") } else { word };
        p.pty.write(&p.term.encode_paste(&text));
        self.set_focus(on);
    }
}
