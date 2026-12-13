//! The quick bar (PC08 on the "jot: not built yet" canvas): a row under
//! a pane's header, Ctrl Shift B to show or hide it, per pane. At its left
//! the commands kept for the pane's folder (its git repo's root, else the
//! folder), each with how it last went here; after them, greyed, the
//! scripts its Makefile, package.json or justfile has, one click from
//! kept. A click runs it at the prompt; the pane busy, or Shift held, in
//! the background (Tools). At its right, what Tools has for the pane:
//! background runs, the next timer, notes, the last run's errors; a click
//! opens that tab.

use super::*;
use crate::canvas::{icons, mix};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Default, Serialize, Deserialize)]
pub struct QuickStore {
    /// The panes (their terminals) with the bar shown.
    #[serde(default)]
    pub shown: Vec<u64>,
    /// The commands kept, by folder.
    #[serde(default)]
    pub kept: std::collections::BTreeMap<String, Vec<String>>,
}

impl QuickStore {
    fn path() -> PathBuf {
        crate::persist::state_dir().join("quickbar.toml")
    }
    pub fn load() -> QuickStore {
        std::fs::read_to_string(Self::path()).ok().and_then(|t| toml::from_str(&t).ok()).unwrap_or_default()
    }
    fn save(&self) {
        let _ = std::fs::create_dir_all(crate::persist::state_dir());
        if let Ok(t) = toml::to_string(self) {
            let _ = std::fs::write(Self::path(), t);
        }
    }
}

/// What can be pressed on a bar.
#[derive(Clone, PartialEq, Debug)]
pub enum QHit {
    /// A command: kept, or found (not kept yet).
    Run(String, bool),
    /// The last command run here, kept.
    Keep,
    /// One of Tools' tabs.
    Open(tools::Tab),
}

/// The folder a pane's commands are kept for: its git repo's root, else
/// the folder itself.
fn root_of(dir: &Path) -> PathBuf {
    let mut d = Some(dir);
    while let Some(p) = d {
        if crate::fsprobe::exists(&p.join(".git")) {
            return p.to_path_buf();
        }
        d = p.parent();
    }
    dir.to_path_buf()
}

/// The scripts a folder's files name: make's targets, npm's scripts,
/// just's recipes; a few of each.
fn found_in(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let targets = |text: &str| -> Vec<String> {
        text.lines()
            .filter_map(|l| {
                let (name, rest) = l.split_once(':')?;
                let ok = !name.is_empty() && !rest.starts_with('=') && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') && !l.starts_with([' ', '\t', '.', '#']);
                ok.then(|| name.to_string())
            })
            .collect()
    };
    if let Some(t) = crate::fsprobe::local_read(&root.join("Makefile")) {
        out.extend(targets(&t).into_iter().filter(|n| n != "all").take(4).map(|n| format!("make {n}")));
    }
    if let Some(t) = crate::fsprobe::local_read(&root.join("justfile")).or_else(|| crate::fsprobe::local_read(&root.join("Justfile"))) {
        out.extend(targets(&t).into_iter().take(4).map(|n| format!("just {n}")));
    }
    if let Some(t) = crate::fsprobe::local_read(&root.join("package.json")) {
        out.extend(npm_scripts(&t).into_iter().take(4).map(|n| format!("npm run {n}")));
    }
    out
}

/// The names under package.json's "scripts", read without a JSON parser:
/// the keys of the object after it.
fn npm_scripts(text: &str) -> Vec<String> {
    let Some(at) = text.find("\"scripts\"") else { return Vec::new() };
    let rest = &text[at + 9..];
    let Some(open) = rest.find('{') else { return Vec::new() };
    let body = &rest[open + 1..];
    let mut out = Vec::new();
    let (mut depth, mut i) = (0i32, 0usize);
    let bytes = body.as_bytes();
    let mut expect_key = true;
    while i < bytes.len() {
        match bytes[i] {
            b'{' | b'[' => depth += 1,
            b'}' | b']' => {
                if depth == 0 {
                    break;
                }
                depth -= 1;
            }
            b',' if depth == 0 => expect_key = true,
            b'"' => {
                let start = i + 1;
                let mut j = start;
                while j < bytes.len() && bytes[j] != b'"' {
                    j += if bytes[j] == b'\\' { 2 } else { 1 };
                }
                if expect_key && depth == 0 {
                    out.push(body[start..j.min(bytes.len())].to_string());
                    expect_key = false;
                }
                i = j;
            }
            _ => {}
        }
        i += 1;
    }
    out
}

impl App {
    /// Whether pane `id` shows its quick bar.
    pub(super) fn qbar_on(&self, id: PaneId) -> bool {
        self.qbar.shown.contains(&crate::mux::base_id(id))
    }

    /// The bar's height in pane `id` (0 when it is not shown).
    pub(super) fn qbar_height(&self, id: PaneId) -> i32 {
        if self.qbar_on(id) {
            self.fonts.small.height + self.px(16.0)
        } else {
            0
        }
    }

    /// Ctrl Shift B: the bar shown or hidden in pane `id`.
    pub(super) fn toggle_qbar(&mut self, id: PaneId) {
        let base = crate::mux::base_id(id);
        if self.qbar_on(id) {
            self.qbar.shown.retain(|b| *b != base);
        } else {
            self.qbar.shown.push(base);
        }
        self.qbar.save();
        if let Some(p) = self.panes.get_mut(&id) {
            p.full = true;
        }
        self.full = true;
        self.relayout();
    }

    /// The folder pane `id`'s commands are kept for.
    fn qbar_root(&self, id: PaneId) -> Option<PathBuf> {
        let cwd = self.panes.get(&id)?.pty.cwd()?;
        Some(root_of(&cwd))
    }

    /// What the bar shows: the commands kept, then those found not kept.
    fn qbar_commands(&mut self, id: PaneId) -> (Vec<String>, Vec<String>) {
        let Some(root) = self.qbar_root(id) else { return (Vec::new(), Vec::new()) };
        let key = root.to_string_lossy().to_string();
        let kept = self.qbar.kept.get(&key).cloned().unwrap_or_default();
        // Its files read again now and then, not each frame.
        let stale = self.qbar_found.get(&root).is_none_or(|(at, _)| at.elapsed() > Duration::from_secs(30));
        if stale && crate::mux::split_id(id).0 == 0 {
            let found = found_in(&root);
            self.qbar_found.insert(root.clone(), (Instant::now(), found));
        }
        let found = self.qbar_found.get(&root).map(|(_, f)| f.clone()).unwrap_or_default();
        let found: Vec<String> = found.into_iter().filter(|f| !kept.contains(f)).collect();
        (kept, found)
    }

    /// How `cmd` last went in pane `id`: well or not, how long.
    fn qbar_last(&self, id: PaneId, cmd: &str) -> Option<(bool, Duration)> {
        let p = self.panes.get(&id)?;
        let b = p.shell.blocks.iter().rev().find(|b| commands::without_cd(&b.command).trim() == cmd)?;
        Some((b.exit.is_none_or(|e| e == 0), b.took))
    }

    /// `cmd` kept on the bar of pane `id`'s folder (or no longer).
    pub(super) fn qbar_keep(&mut self, id: PaneId, cmd: &str, keep: bool) {
        let Some(root) = self.qbar_root(id) else { return };
        let list = self.qbar.kept.entry(root.to_string_lossy().to_string()).or_default();
        list.retain(|c| c != cmd);
        if keep {
            list.push(cmd.to_string());
        }
        self.qbar.save();
        if !self.qbar_on(id) && keep {
            self.toggle_qbar(id);
            return;
        }
        if let Some(p) = self.panes.get_mut(&id) {
            p.full = true;
        }
        self.redraw();
    }

    pub(super) fn draw_qbar(&mut self, id: PaneId) {
        self.qbar_hits.retain(|(_, p, _)| *p != id);
        let h = self.qbar_height(id);
        if h == 0 {
            return;
        }
        let Some(rect) = self.panes.get(&id).map(|p| p.rect) else { return };
        let area = Rect { x: rect.x, y: rect.y + self.caption_h(), w: rect.w, h };
        let c = self.cur_theme.chrome();
        let t = self.cur_theme;
        let lift = if t.dark { 0xFFFFFF } else { 0x000000 };
        let ground = mix(t.bg, lift, if t.dark { 7 } else { 4 });
        self.canvas.fill(area, ground);
        self.canvas.fill(Rect { y: area.y + area.h - 1, h: 1, ..area }, mix(t.bg, lift, 16));
        let scale = self.scale;
        let px = move |v: f32| (v * scale).round() as i32;
        let small = self.fonts.small.height;
        let ch = small + px(8.0);
        let cy = area.y + (h - ch) / 2;
        let iw = px(12.0);
        let lit = self.qbar_lit.clone().filter(|(p, _)| *p == id).map(|(_, h)| h);
        let mut hits: Vec<(Rect, QHit)> = Vec::new();
        // At the right first (they are few), what Tools has for the pane.
        let running = self.bg_runs.get(&id).map_or(0, |r| r.iter().filter(|r| r.running()).count());
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let next = self.timers.iter().filter(|t| t.pane == id).map(|t| t.next.saturating_sub(now)).min();
        let notes = self.pane_notes.v.notes.iter().any(|n| self.owner(&n.of) == Some(crate::mux::base_id(id)));
        let errors = self.panes.get(&id).and_then(|p| p.shell.blocks.last().map(|b| (b.out, b.end))).map_or(0, |(from, to)| (from..=to.min(from + 4000)).filter(|r| tools::is_error(&self.row_text(id, *r))).count());
        let mut right = area.x + area.w - px(8.0);
        let mut summary: Vec<(QHit, char, String, u32)> = Vec::new();
        if errors > 0 {
            summary.push((QHit::Open(tools::Tab::Find), icons::DANGER, errors.to_string(), 0xE5484D));
        }
        if notes {
            summary.push((QHit::Open(tools::Tab::Notes), icons::PENCIL, String::new(), 0xF0B43C));
        }
        if let Some(s) = next {
            let words = if s < 3600 { format!("{}:{:02}", s / 60, s % 60) } else { format!("{}h", s / 3600) };
            summary.push((QHit::Open(tools::Tab::Timers), '\u{0}', words, c.dim));
        }
        if running > 0 {
            summary.push((QHit::Open(tools::Tab::Background), icons::LAYERS, running.to_string(), 0x8B7CF6));
        }
        for (hit, icon, words, tone) in summary {
            let w = iw + if words.is_empty() { 0 } else { px(5.0) + self.fonts.small.width(&words) } + px(14.0);
            let r = Rect { x: right - w, y: cy, w, h: ch };
            if lit.as_ref() == Some(&hit) {
                self.canvas.round_fill(r, px(5.0), mix(ground, c.text, 30), 255);
            }
            let ir = Rect { x: r.x + px(7.0), y: r.y + (ch - iw) / 2, w: iw, h: iw };
            if icon == '\u{0}' {
                self.draw_clock(ir, mix(c.dim, tone, 160));
            } else {
                self.canvas.icon_in(icon, ir, iw, mix(c.dim, tone, 200));
            }
            if !words.is_empty() {
                self.canvas.text(&mut self.fonts.small, &words, (ir.x + iw + px(5.0)) as f32, r.y + (ch - small) / 2, c.text, r);
            }
            hits.push((r, hit));
            right = r.x - px(2.0);
        }
        // At the left: the commands kept, then those found.
        let (kept, found) = self.qbar_commands(id);
        let mut x = area.x + px(8.0);
        let room_end = right - px(8.0);
        let chips: Vec<(String, bool)> = kept.into_iter().map(|k| (k, true)).chain(found.into_iter().map(|f| (f, false))).collect();
        let mut seen_found = false;
        for (cmd, is_kept) in chips {
            if !is_kept && !seen_found {
                seen_found = true;
                if x > area.x + px(8.0) {
                    self.canvas.fill(Rect { x: x + px(2.0), y: cy + px(4.0), w: 1, h: ch - px(8.0) }, mix(ground, c.text, 40));
                    x += px(8.0);
                }
            }
            let label: String = if cmd.chars().count() > 26 { format!("{}…", cmd.chars().take(25).collect::<String>()) } else { cmd.clone() };
            let last = if is_kept { self.qbar_last(id, &cmd) } else { None };
            let badge = last.map(|(ok, took)| (ok, if took.as_millis() < 100 { String::new() } else { commands::short_time(took) }));
            let bw = badge.as_ref().map_or(0, |(_, t)| px(6.0) + iw + if t.is_empty() { 0 } else { px(3.0) + self.fonts.small.width(t) });
            let w = iw + px(6.0) + self.fonts.small.width(&label) + bw + px(16.0);
            if x + w > room_end {
                break;
            }
            let r = Rect { x, y: cy, w, h: ch };
            let hit = QHit::Run(cmd.clone(), is_kept);
            if lit.as_ref() == Some(&hit) {
                self.canvas.round_fill(r, px(5.0), mix(ground, c.text, 30), 255);
            }
            let ink = if is_kept { c.text } else { c.faint };
            self.canvas.icon_in(if is_kept { icons::PLAY } else { icons::PLUS }, Rect { x: x + px(8.0), y: cy + (ch - iw) / 2, w: iw, h: iw }, iw, if is_kept { c.dim } else { c.faint });
            let end = self.canvas.text(&mut self.fonts.small, &label, (x + px(8.0) + iw + px(6.0)) as f32, cy + (ch - small) / 2, ink, r);
            if let Some((ok, took)) = badge {
                let bx = end + px(6.0);
                let (icon, tone) = if ok { (icons::CHECK, 0x3DBB7E) } else { (icons::CLOSE, 0xE5484D) };
                self.canvas.icon_in(icon, Rect { x: bx, y: cy + (ch - iw) / 2, w: iw, h: iw }, iw - px(2.0), mix(c.dim, tone, 210));
                if !took.is_empty() {
                    self.canvas.text(&mut self.fonts.small, &took, (bx + iw + px(3.0)) as f32, cy + (ch - small) / 2, c.faint, r);
                }
            }
            hits.push((r, hit));
            x += w + px(2.0);
        }
        // Keep the last command: + at the end of what is kept.
        let has_last = self.panes.get(&id).is_some_and(|p| !p.shell.blocks.is_empty());
        if has_last && x + ch <= room_end {
            let r = Rect { x, y: cy, w: ch, h: ch };
            if lit.as_ref() == Some(&QHit::Keep) {
                self.canvas.round_fill(r, px(5.0), mix(ground, c.text, 30), 255);
            }
            self.canvas.icon_in(icons::PLUS, r, iw, c.faint);
            hits.push((r, QHit::Keep));
        }
        self.damage.push(area);
        for (r, h) in hits {
            self.qbar_hits.push((r, id, h));
        }
    }

    /// The pointer over a bar: its chip lit. True when on one.
    pub(super) fn qbar_hover(&mut self, x: i32, y: i32) -> bool {
        let on = self.qbar_hits.iter().find(|(r, _, _)| r.contains(x, y)).map(|(_, id, h)| (*id, h.clone()));
        if on != self.qbar_lit {
            for id in [self.qbar_lit.as_ref().map(|l| l.0), on.as_ref().map(|o| o.0)].into_iter().flatten() {
                if let Some(p) = self.panes.get_mut(&id) {
                    p.full = true;
                }
            }
            self.qbar_lit = on.clone();
            self.redraw();
        }
        if on.is_some() {
            if let Some(w) = &self.window {
                w.set_cursor(CursorIcon::Default);
            }
        }
        on.is_some()
    }

    /// A press on a bar: what it is on done. True when it was on one.
    pub(super) fn qbar_click(&mut self, right: bool) -> bool {
        let (x, y) = self.pointer;
        let Some((id, hit)) = self.qbar_hits.iter().find(|(r, _, _)| r.contains(x, y)).map(|(_, id, h)| (*id, h.clone())) else { return false };
        self.set_focus(id);
        match hit {
            QHit::Run(cmd, kept) if right => {
                let pane = id as u64;
                let item = |label: &str, action| Some(crate::palette::Item { label: label.into(), hint: String::new(), action });
                let items = vec![
                    item("Run", crate::palette::Action::QuickRun(pane, cmd.clone(), false)),
                    item("Run in the background", crate::palette::Action::QuickRun(pane, cmd.clone(), true)),
                    None,
                    if kept { item("Remove from the bar", crate::palette::Action::QuickKeep(pane, cmd.clone(), false)) } else { item("Keep on the bar", crate::palette::Action::QuickKeep(pane, cmd.clone(), true)) },
                ];
                self.open_items_menu(items);
            }
            QHit::Run(cmd, kept) => {
                if !kept {
                    // Found: kept, and run.
                    self.qbar_keep(id, &cmd, true);
                }
                let shift = self.mods.shift_key();
                self.quick_run(id, &cmd, shift);
            }
            QHit::Keep => {
                let last = self.panes.get(&id).and_then(|p| p.shell.blocks.last()).map(|b| commands::without_cd(&b.command).trim().to_string());
                if let Some(cmd) = last.filter(|c| !c.is_empty()) {
                    self.qbar_keep(id, &cmd, true);
                    self.toast("Kept on the quick bar", &cmd, None, None);
                }
            }
            QHit::Open(tab) => {
                self.tools_show(id, tab);
                if tab == tools::Tab::Find {
                    if let Some(v) = self.tools.get_mut(&id) {
                        v.find.errors = true;
                        v.find.last = true;
                    }
                    self.find_refresh(id);
                }
                self.tools_focus = None;
            }
        }
        true
    }

    /// A bar's command run: at the prompt when the pane is at one, in the
    /// background when it is busy (or `background`).
    pub(super) fn quick_run(&mut self, id: PaneId, cmd: &str, background: bool) {
        if background || !self.pane_waiting(id) {
            self.bg_start(id, cmd);
            self.toast("Running in the background", cmd, None, None);
        } else {
            self.run_or_queue(id, cmd.to_string());
        }
    }

    /// What a bar's chip does, for its tooltip.
    pub(super) fn qbar_tip(&self) -> Option<(Rect, String)> {
        let (x, y) = self.pointer;
        let (r, id, h) = self.qbar_hits.iter().find(|(r, _, _)| r.contains(x, y))?;
        let words = match h {
            QHit::Run(cmd, true) if self.pane_waiting(*id) => format!("{cmd}  ·  Shift: in the background"),
            QHit::Run(cmd, true) => format!("{cmd}  ·  in the background (the pane is busy)"),
            QHit::Run(cmd, false) => format!("{cmd}  ·  keep it, and run it"),
            QHit::Keep => "Keep the last command here".into(),
            QHit::Open(tools::Tab::Background) => "Running in the background".into(),
            QHit::Open(tools::Tab::Timers) => "The next timer".into(),
            QHit::Open(tools::Tab::Notes) => "Notes".into(),
            QHit::Open(tools::Tab::Find) => "Errors in the last run".into(),
            QHit::Open(_) => return None,
        };
        Some((*r, words))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_json_scripts_are_read() {
        let t = r#"{ "name": "x", "scripts": { "dev": "vite", "build": "vite build --mode \"p\"", "test": "vitest" }, "deps": {"a": "1"} }"#;
        assert_eq!(npm_scripts(t), ["dev", "build", "test"]);
        assert!(npm_scripts("{}").is_empty());
    }
}
