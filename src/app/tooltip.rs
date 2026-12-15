//! Tooltips, as jog draws them: what a button does, and its key, in a
//! small box of its own with a little shadow, standing clear of the button
//! (under it, the buttons being along the tops of panes), kept inside the
//! window. Shown once the pointer has rested on the button a moment (at
//! once while one was just up), gone as it leaves.

use super::ease;
use super::*;

/// How long after a tooltip goes the next comes up without fading in.
pub(super) const TIP_WARM: Duration = Duration::from_millis(600);
/// How long the pointer rests on a button before its tooltip comes up.
pub(super) const TIP_DELAY: Duration = Duration::from_millis(500);

impl App {
    /// What the pointer is on that has a tooltip: the button's place, and
    /// what to say.
    pub(super) fn tooltip(&mut self) -> Option<(Rect, String)> {
        // A menu's chips: their keys (overlay.rs).
        if self.menu.is_some() {
            let (x, y) = self.pointer;
            let (i, r) = self.top_chip_at(x, y)?;
            let key = self.menu.as_ref()?.top.as_ref()?.chips[i].key;
            return (!key.is_empty()).then(|| (r, key.to_string()));
        }
        if let Some(tip) = self.settings_tip() {
            return Some(tip);
        }
        if self.menu.is_some() || self.palette.is_some() || self.settings.is_some() || self.drag.is_some() || self.switcher.is_some() {
            return None;
        }
        let (x, y) = self.pointer;
        // A selection's copy button (card.rs).
        let copy_button = self.sel_copy.as_ref().filter(|s| s.copied.is_none()).and_then(|s| s.hits.iter().find(|(r, d)| *d == super::card::SelDo::Copy && r.contains(x, y)).map(|(r, _)| *r));
        if let Some(r) = copy_button {
            return Some((r, "Copy  ·  Ctrl Shift C".to_string()));
        }
        // The split button's row; a pane's Tools (splitpop.rs, tools/).
        if let Some(tip) = self.split_pop_tip().or_else(|| self.tools_tip()).or_else(|| self.qbar_tip()) {
            return Some(tip);
        }
        // The title bar's buttons that are an icon alone.
        if let Some(tip) = self.title_tip() {
            return Some(tip);
        }
        // A machine's cog in the machines panel (hosts.rs).
        if let Some(tip) = self.hosts_tip() {
            return Some(tip);
        }
        // A running command's card's bell (jobcard.rs).
        if let Some(tip) = self.job_card_tip() {
            return Some(tip);
        }
        // The history popover's icons (histpop.rs).
        if let Some(tip) = self.histpop_tip() {
            return Some(tip);
        }
        // The next-command line's buttons (bar.rs).
        if let Some(tip) = self.bar_tip() {
            return Some(tip);
        }
        // A pane's ↓, scrolled back (scrollbar.rs).
        if let Some(tip) = self.down_tip() {
            return Some(tip);
        }
        // A link's buttons (card.rs): what Copy copies, where Open opens it.
        if let Some(card) = &self.card {
            if let Some((r, act)) = card.hits.iter().find(|(r, _)| r.contains(x, y)) {
                use super::card::Do;
                use super::links::Target;
                // (A button's word says it, but for where Open opens it.)
                let words = match (act, &card.link.target) {
                    (Do::Copy(_) | Do::Chip(_), _) => return None,
                    (Do::As, _) => "Copy as".to_string(),
                    (Do::More, _) => "More".to_string(),
                    (Do::Open, Target::Text(..)) => return None,
                    (Do::Open, Target::Url(_)) => "Open in browser".to_string(),
                    (Do::Open, Target::Folder(_)) => "Open a pane here".to_string(),
                    (Do::Open, Target::File(..)) if card.media.is_some() => if super::card::jog() { "Open in jog" } else { "Open" }.to_string(),
                    (Do::Open, Target::File(_, Some(n))) => format!("Open at line {n}"),
                    (Do::Open, Target::File(..)) => "Open in editor".to_string(),
                    (Do::Insert, _) => "Insert at prompt".to_string(),
                    (Do::Peek, _) => return None,
                };
                return Some((*r, words));
            }
        }
        // A pane's caption: its buttons and its tags.
        if let Some((r, id, kind)) = self.multi_tags.iter().find(|(r, _, _)| r.contains(x, y)) {
            let zoomed = self.tree_of(*id).is_some_and(|w| w.zoom.is_some());
            let tee = self.panes.get(id).and_then(|p| p.tee.as_ref().map(|t| t.path.display().to_string())).unwrap_or_default();
            let words = match kind {
                watch::Tag::Close => "Close pane  ·  Alt X  ·  it runs on".to_string(),
                watch::Tag::Port(port) => format!("Open localhost:{port}"),
                // The badge says its name; a click says the rest.
                watch::Tag::Project => return None,
                watch::Tag::PaneCog => "More".to_string(),
                watch::Tag::Pin => "Roamer".to_string(),
                watch::Tag::History => "History".to_string(),
                watch::Tag::Focus if zoomed => "Show all panes  ·  Alt Shift F".to_string(),
                watch::Tag::Focus => "Maximize  ·  Alt Shift F".to_string(),
                watch::Tag::Split if self.split_pop.is_some() => return None,
                watch::Tag::Split if self.split_way(*id) == Dir::Down => "Split down  ·  rest on it for more".to_string(),
                watch::Tag::Split => "Split right  ·  rest on it for more".to_string(),
                watch::Tag::Minimize => "Minimize to a row  ·  it runs on".to_string(),
                watch::Tag::Keep => "Shown for a look, gone after a restart  ·  click or type to keep it".to_string(),
                watch::Tag::TextSize => "Its own text size  ·  click for the window's  ·  Ctrl Shift 0".to_string(),
                watch::Tag::Multi => "Multi  ·  click to leave it out".to_string(),
                watch::Tag::Tee => format!("Writing to {tee}  ·  click for more"),
                watch::Tag::TeeStop => "Stop writing to the file".to_string(),
                watch::Tag::Filter => "Only the lines that match  ·  click to stop".to_string(),
                watch::Tag::Notify => "Told when it ends  ·  click to stop".to_string(),
                // Running: its card instead (jobcard.rs).
                watch::Tag::Job if self.pane_doing(*id).is_some_and(|d| d.ok.is_none()) => return None,
                watch::Tag::Job => self.job_tip(*id),
                watch::Tag::Bell if self.panes.get(id).is_some_and(|p| p.shell.notify) => "Told when it ends  ·  click to stop".to_string(),
                watch::Tag::Bell => "Tell me when it ends".to_string(),
                watch::Tag::Stop => "Stop  ·  Ctrl C  ·  Shift: kill".to_string(),
            };
            return Some((*r, words));
        }
        // The project bar's machine, and its workspaces' dots.
        if let Some(r) = self.foot_button.filter(|r| r.contains(x, y)) {
            return Some((r, "Another machine's workspaces".to_string()));
        }
        if let Some(r) = self.foot_plus.filter(|r| r.contains(x, y)) {
            return Some((r, "New workspace  ·  Ctrl T".to_string()));
        }
        if let Some((r, d)) = self.foot_dots.iter().find(|(r, _)| r.contains(x, y)) {
            return Some((*r, self.foot_dot_words(*d)));
        }
        // The quake window's bar.
        if let Some((r, hit)) = self.quake_hits.iter().find(|(r, _)| r.contains(x, y)) {
            let words = match hit {
                quake::QuakeHit::Term(_) => return None,
                quake::QuakeHit::Machine => "Another machine's terminals".to_string(),
                quake::QuakeHit::Grip => "Drag to make it taller or shorter".to_string(),
                quake::QuakeHit::Hide => "Hide  ·  jot --quake".to_string(),
                quake::QuakeHit::Window => "Open in jot window  ·  Ctrl Shift N".to_string(),
                quake::QuakeHit::New => "New terminal".to_string(),
                quake::QuakeHit::Full => "Full width  ·  or double-click a side".to_string(),
                quake::QuakeHit::Height => "Default height".to_string(),
                // (Its words there: nothing more to say.)
                quake::QuakeHit::Update if r.w > self.px(60.0) => return None,
                quake::QuakeHit::Update => "Restart to update".to_string(),
            };
            return Some((*r, words));
        }
        // The sidebar's buttons (its rows say what they are).
        if x < self.sidebar_w() || self.side_toggle.is_some_and(|r| r.contains(x, y)) {
            if let Some(r) = self.side_toggle.filter(|r| r.contains(x, y)) {
                return Some((r, "Show the sidebar".to_string()));
            }
            let hit = self.side_hits.iter().filter(|(r, _)| r.contains(x, y)).min_by_key(|(r, _)| r.w);
            if let Some((r, hit)) = hit {
                let words = match hit {
                    sidebar::SideHit::Toggle => "Hide the sidebar".to_string(),
                    sidebar::SideHit::AddMachine => "Add a machine".to_string(),
                    sidebar::SideHit::Kill(..) => "Kill terminal".to_string(),
                    sidebar::SideHit::NewTerminal(k) => {
                        let name = self.machines.get(*k).and_then(|m| m.host.clone()).unwrap_or_else(|| "this machine".into());
                        format!("New terminal on {name}")
                    }
                    _ => return None,
                };
                return Some((*r, words));
            }
        }
        None
    }

    /// The tooltip, over everything else.
    pub(super) fn draw_tooltip(&mut self) {
        let Some((anchor, words)) = self.tip_shown.clone() else { return };
        let c = self.cur_theme.chrome();
        let pad = self.px(7.0);
        let small = self.fonts.small.height;
        // A line each, the first in full ink, the rest dimmer (a running
        // command's: the command, then when, where and what it holds).
        let lines: Vec<&str> = words.lines().collect();
        let line_h = small + self.px(3.0);
        let widest = lines.iter().map(|l| self.fonts.small.width(l)).max().unwrap_or(0);
        let (w, h) = (widest.min(self.canvas.width / 2) + pad * 2, line_h * lines.len() as i32 - self.px(3.0) + pad);
        let margin = self.px(4.0);
        let x = (anchor.x + anchor.w / 2 - w / 2).clamp(margin, (self.canvas.width - w - margin).max(margin));
        // Under the button; over it when there is no room below.
        let below = anchor.y + anchor.h + self.px(6.0);
        // Over it too where under it is a link's peek (card.rs), not to hide it.
        let on_peek = self.card.as_ref().and_then(|c| c.peek_rect).is_some_and(|p| x < p.x + p.w && x + w > p.x && below < p.y + p.h && below + h > p.y);
        let y = if below + h + margin > self.canvas.height || on_peek { anchor.y - h - self.px(6.0) } else { below };
        let r = Rect { x, y, w, h };
        let s = self.px(16.0);
        let area = Rect { x: r.x - s, y: r.y - s, w: r.w + 2 * s, h: r.h + 2 * s };
        self.float_save(area);
        self.canvas.panel(r, self.px(6.0), c.panel, c.edge);
        for (i, line) in lines.iter().enumerate() {
            let ink = if i == 0 || lines.len() == 1 { c.text } else { c.dim };
            self.canvas.text_fit(&mut self.fonts.small, line, x + pad, y + pad / 2 + line_h * i as i32, w - pad * 2, ink, r);
        }
        self.damage.push(area);
        // Faded in, not moved: it is read where it is (appear.rs). Once: one
        // up a moment ago (the pointer going along a row of buttons, through
        // the gaps between them) means this one is simply there, as Chrome's.
        let warm = self.tip_last.is_some_and(|t| t.elapsed() < TIP_WARM);
        if warm && !self.appear_at.contains_key("tip") {
            self.appear_at.insert("tip".into(), Instant::now() - ease::QUICK);
        }
        self.appear_float("tip", area, 0, 0);
    }
}

impl App {
    /// A tooltip waited for: the time to wake for it, and once that has
    /// come, drawn (it shows at once from then on).
    pub(super) fn tip_tick(&mut self) -> Option<Instant> {
        let (r, at, now) = self.tip_wait?;
        if now || self.tip_shown.is_some() {
            return None;
        }
        let due = at + TIP_DELAY;
        if due > Instant::now() {
            return Some(due);
        }
        self.tip_wait = Some((r, at, true));
        self.redraw();
        None
    }
}
