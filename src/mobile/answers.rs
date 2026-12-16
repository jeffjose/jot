//! Claude's choices as chips (Proposal 3 of Keyboard and typing on the
//! "jot: Android" canvas; the user: "if we can do this, that'll be so
//! good"). When the last lines of the terminal shown are a numbered menu
//! with one picked (Claude Code's "❯ 1. Yes / 2. … / 3. No", a y/n
//! prompt), each choice is a chip over the key row: a tap sends its
//! number, no keyboard. Esc beside them says no.

use super::*;
use crate::canvas::mix;

/// The choices in the last lines of `lines`: (its number, its words), when
/// they are a menu with one of them picked (❯ or › or > before it).
pub(super) fn choices(lines: &[Vec<char>]) -> Vec<(u8, String)> {
    let tail: Vec<String> = lines.iter().rev().map(|l| l.iter().collect::<String>()).filter(|l| !l.trim().is_empty()).take(14).collect();
    let mut found: Vec<(u8, String, bool)> = Vec::new();
    // From the foot up: the menu's lines in one run (a line between them
    // that is no choice, as a wrapped choice's rest, is let be).
    for line in &tail {
        let t = line.trim_start();
        let (picked, rest) = match t.chars().next() {
            Some('❯' | '›' | '>') => (true, t.chars().skip(1).collect::<String>()),
            _ => (false, t.to_string()),
        };
        let rest = rest.trim_start();
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        let after = &rest[digits.len()..];
        if !digits.is_empty() && digits.len() <= 2 && after.starts_with(". ") {
            if let Ok(n) = digits.parse::<u8>() {
                if found.iter().any(|f| f.0 == n) {
                    break;
                }
                found.push((n, after[2..].trim().to_string(), picked));
                continue;
            }
        }
        if !found.is_empty() && found.iter().any(|f| f.0 == 1) {
            break;
        }
    }
    found.reverse();
    // A menu: two or more, from 1 in order, one picked.
    let in_order = found.iter().enumerate().all(|(i, f)| f.0 as usize == i + 1);
    if found.len() < 2 || !in_order || !found.iter().any(|f| f.2) {
        return Vec::new();
    }
    found.into_iter().map(|(n, words, _)| (n, words)).collect()
}

/// A choice's chip: its number and its first words.
fn label(n: u8, words: &str) -> String {
    let mut short: String = words.chars().take(18).collect();
    if words.chars().count() > 18 {
        short = short.trim_end().to_string();
        short.push('…');
    }
    format!("{n} {short}")
}

impl Mobile {
    /// The chips' height when there are choices.
    pub(super) fn answers_h(&self) -> i32 {
        if self.answers.is_empty() || self.home {
            0
        } else {
            dp(self.scale, 46.0)
        }
    }

    /// The choices seen in the terminal shown now; asks for the layout again
    /// when they come or go.
    pub(super) fn see_answers(&mut self) {
        let now = if self.home { Vec::new() } else { choices(&self.wrapped.lines) };
        if now != self.answers {
            let changed_h = now.is_empty() != self.answers.is_empty();
            self.answers = now;
            if changed_h {
                self.fit();
            }
            self.dirty = true;
        }
    }

    /// The chips, over the key row.
    pub(super) fn draw_answers(&mut self) {
        let ah = self.answers_h();
        if ah == 0 {
            return;
        }
        let c = self.theme.chrome();
        let s = self.scale;
        let (w, h) = (self.canvas.width, self.canvas.height);
        let keys = if self.prefs.key_row { self.keys_h() } else { 0 };
        let y = h - self.bottom_inset() - keys - ah;
        self.canvas.fill(Rect { x: 0, y, w, h: ah }, self.theme.bg);
        let ch = dp(s, 36.0);
        let cy = y + (ah - ch) / 2;
        let mut x = dp(s, 8.0);
        let sub_h = self.ty.sub.height;
        let mut items: Vec<(String, Hit, bool)> = self.answers.iter().map(|(n, words)| (label(*n, words), Hit::Answer(*n), *n == 1)).collect();
        items.push(("Esc".into(), Hit::Key(input::Key::Esc), false));
        for (word, hit, first) in items {
            let cw = self.ty.sub.width(&word) + dp(s, 24.0);
            if x + cw > w - dp(s, 8.0) {
                break;
            }
            let r = Rect { x, y: cy, w: cw, h: ch };
            // The first a step brighter: the one most often meant.
            self.canvas.round_fill(r, ch / 2, mix(self.theme.bg, c.text, if first { 64 } else { 30 }), 255);
            self.canvas.text(&mut self.ty.sub, &word, (r.x + dp(s, 12.0)) as f32, r.y + (ch - sub_h) / 2, c.text, r);
            self.hits.push((r, hit));
            x += cw + dp(s, 6.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::choices;

    fn lines(text: &str) -> Vec<Vec<char>> {
        text.lines().map(|l| l.chars().collect()).collect()
    }

    #[test]
    fn claude_codes_permission_menu_is_its_choices() {
        let screen = lines("● Update(src/main.rs)\n  Do you want to make this edit?\n  ❯ 1. Yes\n    2. Yes, and don't ask again this session\n    3. No, and tell Claude what to do differently (esc)\n");
        let got = choices(&screen);
        assert_eq!(got.iter().map(|c| c.0).collect::<Vec<_>>(), vec![1, 2, 3]);
        assert_eq!(got[0].1, "Yes");
    }

    #[test]
    fn a_numbered_list_with_none_picked_is_no_menu() {
        let screen = lines("Steps:\n1. Build it\n2. Test it\n3. Ship it\n$ ");
        assert!(choices(&screen).is_empty());
    }

    #[test]
    fn a_menu_far_above_the_prompt_is_not_seen() {
        let mut text = String::from("❯ 1. Yes\n  2. No\n");
        for i in 0..20 {
            text.push_str(&format!("line {i}\n"));
        }
        assert!(choices(&lines(&text)).is_empty());
    }
}
