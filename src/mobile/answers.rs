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
/// Zero-allocation `&[char]` scan: only allocates `String`s if a valid menu is found.
pub(super) fn choices(lines: &[Vec<char>]) -> Vec<(u8, String)> {
    // Stack buffer for up to 14 candidate slices (number, trimmed char slice, picked).
    let mut found: [(u8, &[char], bool); 14] = [(0, &[], false); 14];
    let mut found_len = 0usize;
    let mut seen_non_empty = 0usize;
    // From the foot up: the menu's lines in one run (a line between them
    // that is no choice, as a wrapped choice's rest, is let be).
    for line in lines.iter().rev() {
        // Trim leading/trailing whitespace on `&[char]` directly.
        let mut s = 0usize;
        let mut e = line.len();
        while s < e && line[s].is_whitespace() {
            s += 1;
        }
        while e > s && line[e - 1].is_whitespace() {
            e -= 1;
        }
        if s == e {
            continue;
        }
        seen_non_empty += 1;
        let mut t = &line[s..e];
        let picked = matches!(t[0], '❯' | '›' | '>');
        if picked {
            t = &t[1..];
            while !t.is_empty() && t[0].is_whitespace() {
                t = &t[1..];
            }
        }
        let mut d = 0usize;
        while d < t.len() && d < 3 && t[d].is_ascii_digit() {
            d += 1;
        }
        if d > 0 && d <= 2 && t.len() >= d + 2 && t[d] == '.' && t[d + 1] == ' ' {
            let n = if d == 1 {
                (t[0] as u8) - b'0'
            } else {
                ((t[0] as u8) - b'0') * 10 + ((t[1] as u8) - b'0')
            };
            if found[..found_len].iter().any(|f| f.0 == n) {
                break;
            }
            let mut body = &t[d + 2..];
            while !body.is_empty() && body[0].is_whitespace() {
                body = &body[1..];
            }
            while !body.is_empty() && body[body.len() - 1].is_whitespace() {
                body = &body[..body.len() - 1];
            }
            found[found_len] = (n, body, picked);
            found_len += 1;
        } else if found_len > 0 && found[..found_len].iter().any(|f| f.0 == 1) {
            break;
        }
        if seen_non_empty >= 14 {
            break;
        }
    }
    if found_len < 2 {
        return Vec::new();
    }
    let slice = &mut found[..found_len];
    slice.reverse();
    // A menu: two or more, from 1 in order, one picked.
    let in_order = slice.iter().enumerate().all(|(i, f)| f.0 as usize == i + 1);
    if !in_order || !slice.iter().any(|f| f.2) {
        return Vec::new();
    }
    slice.iter().map(|&(n, body, _)| (n, body.iter().collect())).collect()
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
