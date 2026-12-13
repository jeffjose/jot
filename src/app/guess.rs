//! What is typed shown at once, before the program has answered: over a
//! slow link (a browser, or another machine, far away) each key's echo is
//! a trip there and back late. As mosh does it: the key is drawn where it
//! will go and sent; when the screen says what became of it, the guess is
//! done with, right or wrong. The screen is the session's alone, and the
//! only truth: another window typing there too, or a program that does
//! something else with a key, makes a guess wrong, and it goes.
//!
//! Nothing is guessed until it is known that what is typed is shown: at a
//! shell's prompt, or where the program has shown a key since the last one
//! that was not text (Enter, an arrow, Ctrl C). So a password typed at
//! sudo is not: nothing says it would be, and nothing shows it.
//!
//! And nothing is drawn while the answers come at once (QUICK): then this
//! only watches, for how long they take.

use super::*;
use crate::vt::Cell;

/// Answers faster than this need no guess.
const QUICK: Duration = Duration::from_millis(20);
/// A key not answered in this time (or four times what one takes) is not
/// going to be shown.
const LOST: Duration = Duration::from_millis(1200);
/// What a key that was not text did has been seen after this long (or
/// three times what an answer takes).
const SETTLED: Duration = Duration::from_millis(300);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Typed {
    Char(char),
    Back,
    /// Anything else sent: what it does is not guessed.
    Other,
}

/// The line the cursor is on, as the screen has it.
pub struct Seen {
    /// The cursor's column.
    pub x: usize,
    pub line: Vec<char>,
    /// The shell's marks say it is at its prompt.
    pub prompt: bool,
}

#[derive(Default)]
pub struct Guess {
    /// The column where what is typed begins; not known until the screen
    /// has shown some of it, or at a prompt.
    at: Option<usize>,
    /// What stands from there on the screen, then after each key sent and
    /// not yet answered, with when it was.
    states: Vec<(String, Option<Instant>)>,
    /// Whether what is typed is known to be shown.
    sure: bool,
    /// A key that was not text was sent then, and what it does not seen
    /// yet; whether the prompt has gone since.
    after: Option<Instant>,
    gone: bool,
    /// How many characters before `at` were typed, and seen: those may be
    /// rubbed out.
    own: usize,
    /// How long an answer takes.
    lag: Duration,
    /// Drawn: to be drawn again, and the row it was on.
    pub stale: bool,
    pub drawn: Option<u16>,
    /// The cursor a program draws itself, as Claude Code does, its own
    /// hidden: where it was found.
    pub soft: Option<(u16, u16)>,
}

impl Guess {
    /// Whether an answer is waited for.
    #[cfg(test)]
    pub fn pending(&self) -> bool {
        self.states.len() > 1 || self.after.is_some()
    }

    /// What to draw: from which column, and the text.
    pub fn shown(&self) -> Option<(usize, &str)> {
        let (last, _) = self.states.last().filter(|_| self.states.len() > 1)?;
        Some((self.at.filter(|_| self.sure && self.lag >= QUICK)?, last))
    }

    fn drop_all(&mut self) {
        self.states.clear();
        (self.at, self.sure, self.own) = (None, false, 0);
    }

    /// A key sent, with the screen as it is.
    pub fn key(&mut self, k: Typed, seen: &Seen, now: Instant) {
        if self.states.is_empty() && k != Typed::Other {
            if self.after.is_some_and(|t| now - t > SETTLED.max(self.lag * 3)) && seen.prompt {
                self.after = None;
            }
            self.sure |= seen.prompt && self.after.is_none();
            self.at = (self.sure && self.after.is_none()).then_some(seen.x);
            if self.at.is_none() {
                self.own = 0;
            }
        }
        let last = self.states.last().map_or("", |s| s.0.as_str());
        let next = match k {
            // At the line's end only: what is after the cursor moves in its
            // own way in each program.
            Typed::Char(_) if self.states.is_empty() && self.at.is_some() && seen.line.iter().skip(seen.x).any(|c| *c != ' ') => None,
            Typed::Char(c) => Some(format!("{last}{c}")),
            Typed::Back if !last.is_empty() => {
                let mut s = last.to_string();
                s.pop();
                Some(s)
            }
            Typed::Back => match self.at.filter(|x| *x > 0 && self.own > 0).and_then(|x| Some((x - 1, *seen.line.get(x - 1)?))) {
                // One already on the screen: what stands begins before it.
                Some((x, c)) => {
                    (self.at, self.own) = (Some(x), self.own - 1);
                    for s in &mut self.states {
                        s.0.insert(0, c);
                    }
                    if self.states.is_empty() {
                        self.states.push((c.to_string(), None));
                    }
                    Some(String::new())
                }
                None => None,
            },
            Typed::Other => None,
        };
        let fits = |s: &String| self.at.is_none_or(|x| x + s.chars().count() + 1 < seen.line.len());
        match next.filter(fits) {
            Some(s) => {
                if self.states.is_empty() {
                    self.states.push((String::new(), None));
                }
                self.states.push((s, Some(now)));
            }
            None => {
                self.drop_all();
                (self.after, self.gone) = (Some(now), false);
            }
        }
    }

    /// Something was printed, the shell at its prompt or not then. Whether
    /// the screen is wanted, for keys waiting to be seen on it.
    pub fn printed(&mut self, prompt: bool) -> bool {
        if self.after.is_some() {
            if !prompt {
                self.gone = true;
            } else if self.gone {
                self.after = None;
            }
        }
        self.states.len() > 1
    }

    /// The screen as it is now, after something was printed.
    pub fn heard(&mut self, seen: &Seen, now: Instant) {
        if let Some(t) = self.after {
            // What comes this soon was said before the key was heard.
            if now - t < self.lag {
                return;
            }
        }
        if self.states.len() < 2 {
            return;
        }
        let before = &seen.line[..seen.x.min(seen.line.len())];
        let mut clash = false;
        if let Some(x) = self.at {
            let stands: Option<String> = before.get(x..).map(|s| s.iter().collect());
            if let Some(i) = stands.and_then(|s| self.states.iter().position(|(t, _)| *t == s)) {
                return self.answered(i, now);
            }
            // Not as guessed: typed into by another window too, or a key the
            // program did something else with.
            (self.at, self.sure, self.own) = (None, false, 0);
            clash = true;
        }
        let ends = |s: &str| s.chars().any(|c| c != ' ') && s.chars().rev().zip(before.iter().rev()).filter(|(a, b)| a == *b).count() == s.chars().count();
        if let Some(i) = (1..self.states.len()).rev().find(|i| ends(&self.states[*i].0)) {
            self.at = Some(before.len() - self.states[i].0.chars().count());
            self.after = None;
            self.answered(i, now);
        } else if clash {
            // Begun again with the next key, once the screen has it.
            self.drop_all();
            (self.after, self.gone) = (Some(now), false);
        }
    }

    /// The screen has what stood after the `i`th key.
    fn answered(&mut self, i: usize, now: Instant) {
        if i == 0 {
            return;
        }
        if let Some(t) = self.states[i].1 {
            let took = now - t;
            self.lag = if self.lag.is_zero() { took } else { (self.lag * 7 + took * 3) / 10 };
        }
        self.sure = true;
        let n = self.states[i].0.chars().count();
        if i + 1 == self.states.len() {
            self.own += n;
            self.states.clear();
        } else {
            self.states.drain(..i);
        }
    }

    /// When the oldest key is given up on, if one waits.
    pub fn until(&self) -> Option<Instant> {
        Some(self.states.get(1)?.1? + LOST.max(self.lag * 4))
    }

    /// The oldest key was not answered: not shown, then, and nor are those
    /// after it.
    pub fn give_up(&mut self, now: Instant) -> bool {
        let late = self.until().is_some_and(|t| t <= now);
        if late {
            self.drop_all();
        }
        late
    }
}

/// The row a guess is on, with it written in: `x` where it begins, `real`
/// where the cursor is on the screen, `soft` when the program draws that.
fn written(cells: &[Cell], x: usize, text: &str, real: usize, soft: bool) -> Vec<Cell> {
    let mut row = cells.to_vec();
    // As what was typed before it is drawn.
    let like = x.checked_sub(1).and_then(|i| row.get(i)).filter(|c| c.ch != ' ' && c.ch != '\0').copied().unwrap_or_default();
    let cursor = row.get(real).copied().unwrap_or_default();
    let blank = Cell { ch: ' ', bg: like.bg, ..Cell::default() };
    let n = text.chars().count();
    for c in row.iter_mut().take((real + soft as usize).max(x + n)).skip(x) {
        *c = blank;
    }
    for (c, ch) in row.iter_mut().skip(x).zip(text.chars()) {
        *c = Cell { ch, flags: like.flags & !(vt::INVERSE | vt::INVISIBLE), selected: false, vs: 0, ..like };
    }
    if soft {
        if let Some(c) = row.get_mut(x + n) {
            *c = Cell { ch: ' ', ..cursor };
        }
    }
    row
}

/// What of a guess a pane's drawing needs.
pub(super) struct Drawn {
    pub y: u16,
    x: usize,
    text: String,
    real: usize,
    soft: bool,
}

impl Drawn {
    pub fn cells(&self, cells: &[Cell]) -> Vec<Cell> {
        written(cells, self.x, &self.text, self.real, self.soft)
    }
}

impl Pane {
    /// The cursor: its column, its row of the screen, and whether it is the
    /// program's own drawing: one cell alone in reverse, the terminal's
    /// cursor hidden.
    fn caret(&self) -> Option<(u16, u16, bool)> {
        let (x, y) = self.term.cursor_now();
        let (total, _, _) = self.term.scrollbar();
        let top = total.saturating_sub(self.rows as u64);
        if self.term.cursor().visible {
            return Some((x, (y - top.min(y)) as u16, false));
        }
        let mut row = Vec::new();
        let mut alone = |y: u16| {
            self.term.screen_row(top + y as u64, self.cols, &mut row);
            let on = |i: usize| row.get(i).is_some_and(|c| c.flags & vt::INVERSE != 0);
            let mut found = (0..row.len()).filter(|i| on(*i) && !on(i + 1) && (*i == 0 || !on(i - 1)));
            found.next().filter(|_| found.next().is_none()).map(|x| (x as u16, y))
        };
        // Where it was, or near: else every row looked at, from the last.
        let near = self.guess.soft.map_or(self.rows, |(_, y)| y);
        let rows = [near, near.saturating_sub(1), near + 1].into_iter().filter(|y| *y < self.rows);
        rows.chain((0..self.rows).rev()).find_map(&mut alone).map(|(x, y)| (x, y, true))
    }

    fn seen(&mut self) -> Option<Seen> {
        let (x, y, soft) = self.caret()?;
        self.guess.soft = soft.then_some((x, y));
        let (total, _, _) = self.term.scrollbar();
        let mut line = Vec::new();
        self.term.screen_row_chars(total.saturating_sub(self.rows as u64) + y as u64, self.cols, &mut line);
        Some(Seen { x: x as usize, line, prompt: self.shell.at_prompt })
    }

    /// `bytes` on their way to the program: the key they are, guessed at.
    pub(super) fn guess_key(&mut self, k: Typed) {
        let was = self.guess.shown().is_some();
        match self.seen() {
            Some(seen) => self.guess.key(k, &seen, Instant::now()),
            None => self.guess.key(Typed::Other, &Seen { x: 0, line: Vec::new(), prompt: false }, Instant::now()),
        }
        self.guess.stale |= was || self.guess.shown().is_some();
    }

    /// The program printed something: the guesses held against it.
    pub(super) fn guess_heard(&mut self) {
        if !self.guess.printed(self.shell.at_prompt) {
            return;
        }
        let was = self.guess.shown().is_some();
        match self.seen() {
            Some(seen) => self.guess.heard(&seen, Instant::now()),
            None => self.guess.drop_all(),
        }
        self.guess.stale |= was;
    }

    /// What is guessed, for drawing over the screen's row; `cursor` moved
    /// past it.
    pub(super) fn guess_drawn(&self, cursor: &mut vt::Cursor) -> Option<Drawn> {
        let (x, text) = self.guess.shown()?;
        if !self.term.at_bottom() {
            return None;
        }
        let (real, y, soft) = match self.guess.soft {
            Some((sx, sy)) => (sx as usize, sy, true),
            None if cursor.visible => (cursor.x as usize, cursor.y, false),
            None => return None,
        };
        if !soft {
            cursor.x = (x + text.chars().count()) as u16;
        }
        Some(Drawn { y, x, text: text.to_string(), real, soft })
    }
}

/// The key `bytes` say, when it is text or Backspace alone.
pub(super) fn typed(bytes: &[u8]) -> Typed {
    if matches!(bytes, [0x7f] | [0x08]) {
        return Typed::Back;
    }
    let mut c = std::str::from_utf8(bytes).unwrap_or("").chars();
    match (c.next(), c.next()) {
        // One column wide, as these are.
        (Some(c), None) if matches!(c, ' '..='~' | '\u{a1}'..='\u{17f}') && c != '\u{ad}' => Typed::Char(c),
        _ => Typed::Other,
    }
}

impl App {
    /// Keys not answered in their time let go of; when to look next.
    pub(super) fn guess_tick(&mut self) -> Option<Instant> {
        let now = Instant::now();
        let mut next = None;
        for p in self.panes.values_mut() {
            let was = p.guess.shown().is_some();
            if p.guess.give_up(now) && was {
                p.guess.stale = true;
                if let Some(w) = &self.window {
                    w.request_redraw();
                }
            }
            next = [next, p.guess.until()].into_iter().flatten().min();
        }
        next
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A program on the far side of a link: its line as it is, and as the
    /// screen here has it.
    struct Far {
        g: Guess,
        t: Instant,
        line: String,
        prompt: bool,
    }

    const WAY: Duration = Duration::from_millis(80);

    impl Far {
        fn new(line: &str, prompt: bool) -> Far {
            Far { g: Guess { lag: WAY, ..Guess::default() }, t: Instant::now(), line: line.into(), prompt }
        }
        fn seen(&self) -> Seen {
            let mut line: Vec<char> = self.line.chars().collect();
            let x = line.len();
            line.resize(80, ' ');
            Seen { x, line, prompt: self.prompt }
        }
        fn types(&mut self, keys: &str) {
            for c in keys.chars() {
                let k = match c {
                    '<' => Typed::Back,
                    '\n' => Typed::Other,
                    c => Typed::Char(c),
                };
                self.t += Duration::from_millis(5);
                self.g.key(k, &self.seen(), self.t);
            }
        }
        /// The screen becomes this, a trip later.
        fn says(&mut self, line: &str) {
            self.t += WAY;
            self.line = line.into();
            if self.g.printed(self.prompt) {
                self.g.heard(&self.seen(), self.t);
            }
        }
        fn shows(&self) -> String {
            match self.g.shown() {
                Some((x, s)) => format!("{}{s}", self.line.chars().take(x).collect::<String>()),
                None => self.line.clone(),
            }
        }
    }

    #[test]
    fn at_a_prompt_a_key_shows_at_once() {
        let mut f = Far::new("$ ", true);
        f.types("l");
        assert_eq!(f.shows(), "$ l");
        f.types("s -");
        assert_eq!(f.shows(), "$ ls -");
        // Answered one after another, what is still on its way stays.
        for line in ["$ l", "$ ls", "$ ls ", "$ ls -"] {
            f.says(line);
            assert_eq!(f.shows(), "$ ls -");
        }
        assert!(!f.g.pending());
    }

    #[test]
    fn a_password_is_never_shown() {
        let mut f = Far::new("$ ", true);
        f.types("sudo ls");
        f.says("$ sudo ls");
        // Typed before the question has come, and after.
        f.types("\nhun");
        assert_eq!(f.shows(), "$ sudo ls");
        f.prompt = false;
        f.says("[sudo] password for me: ");
        assert_eq!(f.shows(), "[sudo] password for me: ");
        f.types("ter2 ");
        assert_eq!(f.shows(), "[sudo] password for me: ");
        f.says("[sudo] password for me: ");
        assert_eq!(f.shows(), "[sudo] password for me: ");
    }

    #[test]
    fn typed_ahead_of_the_next_prompt_it_shows_once_one_is_seen() {
        let mut f = Far::new("$ ", true);
        f.types("a\nls -l");
        assert_eq!(f.shows(), "$ ");
        f.says("$ a");
        f.says("$ l");
        assert_eq!(f.shows(), "$ ls -l");
        f.says("$ ls");
        assert_eq!(f.shows(), "$ ls -l");
    }

    #[test]
    fn a_program_is_trusted_once_it_has_shown_a_key() {
        let mut f = Far::new("> ", false);
        f.types("hi");
        assert_eq!(f.shows(), "> ");
        f.says("> h");
        assert_eq!(f.shows(), "> hi");
        f.types(" th");
        assert_eq!(f.shows(), "> hi th");
        // Enter: not until it has shown one again.
        f.types("\nx");
        assert_eq!(f.shows(), "> h");
    }

    #[test]
    fn another_window_typing_there_too_the_screen_is_right() {
        let mut f = Far::new("$ ", true);
        f.types("abc");
        assert_eq!(f.shows(), "$ abc");
        // Its keys came between ours: what the session made of them.
        f.says("$ aX");
        assert_eq!(f.shows(), "$ aX");
        f.says("$ aXbc");
        assert_eq!(f.shows(), "$ aXbc");
        // And guessing goes on from there, once it has shown a key.
        f.types("d");
        f.says("$ aXbcd");
        assert_eq!(f.shows(), "$ aXbcd");
        f.types("e");
        assert_eq!(f.shows(), "$ aXbcde");
        f.says("$ aXbcde");
        assert!(!f.g.pending());
    }

    #[test]
    fn backspace_rubs_out_what_was_typed_and_not_the_prompt() {
        let mut f = Far::new("$ ", true);
        f.types("lx<s");
        assert_eq!(f.shows(), "$ ls");
        for line in ["$ l", "$ lx", "$ l", "$ ls"] {
            f.says(line);
            assert_eq!(f.shows(), "$ ls", "the screen at {line:?}");
        }
        // On the screen already: guessed as far back as was typed.
        f.types("<<");
        assert_eq!(f.shows(), "$ ");
        f.types("<<");
        assert_eq!(f.line, "$ ls");
        assert!(f.shows().starts_with("$ "));
    }

    #[test]
    fn a_key_not_answered_is_let_go_of() {
        let mut f = Far::new("$ ", true);
        f.types("j");
        assert_eq!(f.shows(), "$ j");
        assert!(!f.g.give_up(f.t + WAY * 2));
        assert!(f.g.give_up(f.t + Duration::from_secs(2)));
        assert_eq!(f.shows(), "$ ");
    }

    #[test]
    fn a_quick_link_shows_only_the_screen() {
        let mut f = Far::new("$ ", true);
        f.g.lag = Duration::from_millis(2);
        f.types("ls");
        assert_eq!(f.shows(), "$ ");
    }

    #[test]
    fn not_in_the_middle_of_a_line() {
        let mut f = Far::new("$ ", true);
        let mut seen = f.seen();
        (seen.x, seen.line[2], seen.line[3]) = (2, 'l', 's');
        f.g.key(Typed::Char('x'), &seen, f.t);
        assert_eq!(f.g.shown(), None);
    }

    #[test]
    fn keys_are_told_from_what_is_sent() {
        assert_eq!(typed(b"a"), Typed::Char('a'));
        assert_eq!(typed("é".as_bytes()), Typed::Char('é'));
        assert_eq!(typed(b"\x7f"), Typed::Back);
        for other in [&b"\r"[..], b"\x1b[A", b"\x03", b"\t", b"ab", "漢".as_bytes(), b"\xff"] {
            assert_eq!(typed(other), Typed::Other, "{other:?}");
        }
    }

    #[test]
    fn a_programs_own_cursor_moves_with_it() {
        let cell = |ch, flags| Cell { ch, flags, ..Cell::default() };
        let row = [cell('>', 0), cell(' ', 0), cell(' ', vt::INVERSE), cell(' ', 0), cell(' ', 0)];
        let w = written(&row, 2, "hi", 2, true);
        assert_eq!(w.iter().map(|c| c.ch).collect::<String>(), "> hi ");
        assert_eq!(w.iter().map(|c| c.flags).collect::<Vec<_>>(), [0, 0, 0, 0, vt::INVERSE]);
    }
}
