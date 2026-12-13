//! To-do (the "Side panels" boards): one list, each a pane's or global
//! (scope.rs). A pane's Tools shows its pane's, jot's own panel all of them,
//! the global ones first, then each pane's under its name. The field adds
//! one, to whom its chip says (Tab or a click: the other); a row's chip says
//! whose it is and changes it; dragged, it goes where it is put, under
//! another pane's name that pane's. Start opens a Claude beside, its words
//! the prompt; once that is done the row asks to be ticked.

use super::scope::Of;
use super::*;
use crate::palette::{Action, Item};
use serde::{Deserialize, Serialize};

#[derive(Clone, Default, Serialize, Deserialize, Debug, PartialEq)]
pub struct Todo {
    pub id: u64,
    pub text: String,
    /// When it was ticked, seconds since 1970; 0: not yet.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub done: u64,
    /// When it was started, and the terminal its Claude is in.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub run_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<Of>,
    #[serde(flatten)]
    pub of: Of,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

#[derive(Default, Serialize, Deserialize)]
pub struct TodoStore {
    #[serde(default, rename = "todo")]
    pub todos: Vec<Todo>,
}

impl TodoStore {
    fn get(&mut self, id: u64) -> Option<&mut Todo> {
        self.todos.iter_mut().find(|t| t.id == id)
    }

    fn add(&mut self, text: &str, of: Of) {
        let id = self.todos.iter().map(|t| t.id).max().unwrap_or(0) + 1;
        self.todos.push(Todo { id, text: text.to_string(), of, ..Default::default() });
    }

    /// `id` put before or after `beside`, and `of`'s from now on.
    fn put(&mut self, id: u64, beside: Option<(u64, bool)>, of: Of) {
        let Some(i) = self.todos.iter().position(|t| t.id == id) else { return };
        let mut t = self.todos.remove(i);
        t.of = of;
        let at = match beside.and_then(|(b, after)| self.todos.iter().position(|t| t.id == b).map(|p| p + after as usize)) {
            Some(at) => at,
            None => i.min(self.todos.len()),
        };
        self.todos.insert(at, t);
    }
}

/// The tab's own state: what is being typed, the one being changed, where
/// the next one goes when not where the view's do, the one just taken out
/// of this view.
#[derive(Default)]
pub struct TodoTab {
    pub field: TextField,
    pub edit: Option<(u64, TextField)>,
    to: Option<Of>,
    said: Option<(u64, Of, std::time::Instant)>,
}

/// One held: the view, the to-do, where it was pressed, whether it has
/// moved, and the row it would go before.
pub struct TodoDrag {
    view: PaneId,
    id: u64,
    from: (i32, i32),
    moving: bool,
    at: Option<usize>,
}

/// A row of the list.
#[derive(Clone, Debug, PartialEq)]
enum Row {
    /// A pane's name, over its own.
    Head(PaneId),
    Todo(u64),
    /// The one taken out of this view, and Undo.
    Said,
    Clear,
}

/// How one started is getting on.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Run {
    Working,
    /// It waits on you.
    Waits,
    /// Claude is at its prompt again, or gone.
    Done,
}

/// The rows of a list: in jot's panel (`view` none) the global ones, then
/// each pane's; in a pane's, its own. The ticked after the rest of theirs.
/// `owner` says whose one is.
fn rows_of(todos: &[Todo], view: Option<PaneId>, owner: &dyn Fn(&Of) -> Option<PaneId>) -> Vec<Row> {
    let mut groups: Vec<(Option<PaneId>, Vec<&Todo>)> = vec![(view, Vec::new())];
    for t in todos {
        let o = owner(&t.of);
        match groups.iter_mut().find(|(g, _)| *g == o) {
            Some((_, v)) => v.push(t),
            None if view.is_none() => groups.push((o, vec![t])),
            None => {}
        }
    }
    let mut out = Vec::new();
    for (g, v) in &groups {
        if let (None, Some(p)) = (view, g) {
            out.push(Row::Head(*p));
        }
        out.extend(v.iter().filter(|t| t.done == 0).chain(v.iter().filter(|t| t.done != 0)).map(|t| Row::Todo(t.id)));
    }
    if groups.iter().any(|(_, v)| v.iter().any(|t| t.done != 0)) {
        out.push(Row::Clear);
    }
    out
}

/// `text` as one word of a shell's, for `sh -c`.
fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

impl App {
    fn todo_rows(&self, id: PaneId) -> Vec<Row> {
        let view = (id != PANEL).then(|| crate::mux::base_id(id));
        let mut rows = rows_of(&self.todos.v.todos, view, &|of| self.owner(of));
        let said = self.tools.get(&id).and_then(|v| v.todo.said.as_ref()).is_some_and(|(_, _, at)| at.elapsed() < std::time::Duration::from_secs(8));
        if said {
            let at = rows.iter().position(|r| *r == Row::Clear).unwrap_or(rows.len());
            rows.insert(at, Row::Said);
        }
        rows
    }

    fn todo(&self, id: u64) -> Option<&Todo> {
        self.todos.v.todos.iter().find(|t| t.id == id)
    }

    /// Whose the next one written in view `id` is.
    fn todo_to(&self, id: PaneId) -> Of {
        self.tools.get(&id).and_then(|v| v.todo.to.clone()).unwrap_or_else(|| self.of_view(id))
    }

    /// The other: in a pane's, global; in jot's, the pane you are in.
    fn todo_turn(&mut self, id: PaneId) {
        let other = if id == PANEL { self.focused().map(|f| self.of_view(f)).unwrap_or_default() } else { Of::default() };
        if let Some(v) = self.tools.get_mut(&id) {
            v.todo.to = if v.todo.to.is_some() { None } else { Some(other) };
        }
    }

    fn todo_of(&mut self, id: u64, of: Of) {
        self.todos.edit(|s| {
            if let Some(t) = s.get(id) {
                t.of = of;
            }
        });
    }

    /// What a chip says of it, in view `id`.
    pub(super) fn todo_whose(&self, id: PaneId, of: &Of) -> String {
        match self.owner(of) {
            None => "Global".into(),
            Some(p) if id != PANEL && p == crate::mux::base_id(id) => "This pane".into(),
            Some(p) => self.owner_named(p).1,
        }
    }

    fn todo_run(&self, t: &Todo) -> Option<(PaneId, Run)> {
        let pane = self.owner(t.run.as_ref()?)?;
        let Some(p) = self.views(pane).first().and_then(|v| self.panes.get(v)) else { return Some((pane, Run::Working)) };
        if crate::app::clips::now_secs().saturating_sub(t.run_at) < 8 {
            return Some((pane, Run::Working));
        }
        // Claude Code puts ✳ in its title at its prompt, a spinner there
        // while it works.
        let title = p.term.title();
        let idle = title.trim_start().starts_with('✳') || !p.pty.busy();
        Some((pane, match &p.shell.need {
            Some((3, ..)) if !idle => Run::Waits,
            _ if idle => Run::Done,
            _ => Run::Working,
        }))
    }

    /// How all those started are, to draw again as one changes.
    pub(in crate::app) fn todo_runs_said(&self) -> Vec<(u64, u8)> {
        self.todos.v.todos.iter().filter(|t| t.done == 0).filter_map(|t| self.todo_run(t).map(|(_, r)| (t.id, r as u8))).collect()
    }

    /// A small button at a row's right, ending at `right`: its words, an
    /// icon before them or ⌄ after. Where it begins.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn tools_chip(&mut self, right: i32, row: Rect, words: &str, icon: Option<char>, more: bool, lit: bool, hit: Hit, ink: Ink, hits: &mut Vec<(Rect, Hit)>) -> i32 {
        let px = self.pxer();
        let uh = self.fonts.ui.height;
        let h = uh + px(2.0);
        let iw = px(12.0);
        // (A long name cut: the row's own words matter more.)
        let ww = self.fonts.ui.width(words).min(row.w * 2 / 5);
        let w = px(7.0) + icon.map_or(0, |_| iw + px(5.0)) + ww + if more { px(14.0) } else { 0 } + px(7.0);
        let r = Rect { x: right - w, y: row.y + (row.h - h) / 2, w, h };
        self.canvas.round_fill(r, px(4.0), mix(ink.body, ink.text, if lit { 54 } else { 36 }), 255);
        let ty = r.y + (h - uh) / 2;
        let color = if lit { ink.text } else { mix(ink.dim, ink.text, 150) };
        let mut x = r.x + px(7.0);
        if let Some(i) = icon {
            self.canvas.icon_in(i, Rect { x, y: r.y, w: iw, h }, iw, color);
            x += iw + px(5.0);
        }
        self.canvas.text_fit(&mut self.fonts.ui, words, x, ty, ww + 1, color, r);
        if more {
            let cw = px(10.0);
            self.canvas.icon_in(icons::CHEVRON_DOWN, Rect { x: r.x + r.w - px(6.0) - cw, y: r.y, w: cw, h }, cw, color);
        }
        hits.push((r, hit));
        r.x
    }

    /// A pane's name over what is its, in jot's panel.
    pub(super) fn tools_head(&mut self, pane: PaneId, r: Rect, lit: bool, ink: Ink) {
        let px = self.pxer();
        let (mark, name, ws) = self.owner_named(pane);
        let sh = self.fonts.small.height;
        let y = r.y + r.h - sh - px(4.0);
        let iw = px(12.0);
        let x = r.x + px(12.0);
        self.canvas.icon_in(mark, Rect { x, y, w: iw, h: sh }, iw, ink.dim);
        let room = r.w - px(36.0);
        let end = self.canvas.text_fit(&mut self.fonts.small, &name, x + iw + px(6.0), y, room * 2 / 3, if lit { ink.text } else { mix(ink.dim, ink.text, 150) }, r);
        if !ws.is_empty() && ws != name {
            self.canvas.text_fit(&mut self.fonts.small, &ws, end + px(6.0), y, (r.x + r.w - px(8.0) - end).max(0), ink.faint, r);
        }
    }

    pub(super) fn draw_todo_tab(&mut self, id: PaneId, r: Rect, ink: Ink, hits: &mut Vec<(Rect, Hit)>) {
        let px = self.pxer();
        let pad = px(6.0);
        let uh = self.fonts.ui.height;
        let editing = self.tools.get(&id).and_then(|v| v.todo.edit.as_ref().map(|(t, _)| *t));
        let typing = self.tools_focus == Some(id);
        // The field at the top, its chip in it.
        let fr = Rect { x: r.x + pad, y: r.y + pad, w: r.w - 2 * pad, h: uh + px(10.0) };
        let whose = self.todo_whose(id, &self.todo_to(id));
        let chip_w = self.fonts.ui.width(&whose).min(fr.w * 2 / 5) + px(18.0);
        if editing.is_some() {
            // The keys are the row's being changed.
            self.canvas.round_fill(fr, px(6.0), ink.field, 255);
            self.canvas.ring(fr, px(6.0), 1, ink.edge);
            self.canvas.text(&mut self.fonts.ui, "Add one…", (fr.x + px(10.0)) as f32, fr.y + (fr.h - uh) / 2, ink.faint, fr);
            hits.push((fr, Hit::Choice(1)));
        } else {
            self.tools_field_in(id, fr, "Add one…", chip_w, ink, hits);
        }
        let lit = self.tools_lit(id, Hit::Choice(0));
        self.tools_chip(fr.x + fr.w - px(4.0), fr, &whose, None, false, lit, Hit::Choice(0), ink, hits);
        let top = fr.y + fr.h + px(6.0);
        let list = Rect { x: r.x, y: top, w: r.w, h: (r.y + r.h - top - pad).max(0) };
        let rows = self.todo_rows(id);
        let held = self.todo_drag.as_ref().filter(|d| d.view == id && d.moving).map(|d| (d.id, d.at));
        let (from, to, rh) = self.tools_window(id, list, rows.len());
        for (k, row) in rows.iter().enumerate().take(to).skip(from) {
            let rr = Rect { x: r.x + pad, y: list.y + (k - from) as i32 * rh, w: r.w - 2 * pad, h: rh };
            let on = held.is_none() && (self.tools_lit(id, Hit::Row(k)) || (0..5).any(|a| self.tools_lit(id, Hit::Act(k, a))));
            match row {
                Row::Head(pane) => {
                    hits.push((rr, Hit::Row(k)));
                    self.tools_head(*pane, Rect { x: r.x, w: r.w, ..rr }, on, ink);
                }
                Row::Said => {
                    let Some((t, _, _)) = self.tools.get(&id).and_then(|v| v.todo.said.clone()) else { continue };
                    let Some((text, now)) = self.todo(t).map(|t| (t.text.clone(), self.todo_whose(id, &t.of))) else { continue };
                    let lit = self.tools_lit(id, Hit::Choice(2));
                    let x = self.tools_chip(rr.x + rr.w - px(4.0), rr, "Undo", None, false, lit, Hit::Choice(2), ink, hits);
                    let tail = format!(" → {now}");
                    let tw = self.fonts.ui.width(&tail);
                    let end = self.canvas.text_fit(&mut self.fonts.ui, &text, rr.x + px(6.0), rr.y + (rh - uh) / 2, (x - rr.x - tw - px(14.0)).max(0), ink.faint, rr);
                    self.canvas.text(&mut self.fonts.ui, &tail, end as f32, rr.y + (rh - uh) / 2, ink.faint, rr);
                }
                Row::Clear => {
                    let lit = self.tools_lit(id, Hit::Choice(3));
                    let words = "Clear done";
                    let w = self.fonts.ui.width(words) + px(12.0);
                    let b = Rect { x: rr.x, y: rr.y, w, h: rh };
                    self.canvas.text(&mut self.fonts.ui, words, (b.x + px(6.0)) as f32, rr.y + (rh - uh) / 2, if lit { ink.text } else { ink.faint }, rr);
                    hits.push((b, Hit::Choice(3)));
                }
                Row::Todo(t) => {
                    let Some(t) = self.todo(*t).cloned() else { continue };
                    let gone = held.is_some_and(|(h, _)| h == t.id);
                    self.tools_row_ground(rr, on, ink);
                    hits.push((rr, Hit::Row(k)));
                    let bs = px(15.0);
                    let b = Rect { x: rr.x + px(6.0), y: rr.y + (rh - bs) / 2, w: bs, h: bs };
                    let over = self.tools_lit(id, Hit::Act(k, 0));
                    self.canvas.ring(b, px(4.0), px(1.4).max(1), if t.done != 0 { mix(ink.dim, ink.ok, 210) } else if over { ink.text } else { ink.faint });
                    if t.done != 0 || over {
                        self.canvas.icon_in(icons::CHECK, b, px(11.0), if t.done != 0 { mix(ink.dim, ink.ok, 210) } else { ink.dim });
                    }
                    hits.push((Rect { x: rr.x, y: rr.y, w: bs + px(12.0), h: rh }, Hit::Act(k, 0)));
                    let tx = b.x + bs + px(8.0);
                    let ty = rr.y + (rh - uh) / 2;
                    if editing == Some(t.id) {
                        let er = Rect { x: tx - px(4.0), y: rr.y + 1, w: rr.x + rr.w - tx + px(2.0), h: rh - 2 };
                        self.canvas.round_fill(er, px(4.0), ink.field, 255);
                        self.canvas.ring(er, px(4.0), 1, ink.faint);
                        if let Some((_, f)) = self.tools.get(&id).and_then(|v| v.todo.edit.clone()) {
                            f.draw(&mut self.canvas, &mut self.fonts.ui, tx, ty, ink.text, mix(ink.accent, ink.body, 140), typing, Rect { w: er.w - px(6.0), x: er.x + px(2.0), ..er });
                        }
                        // (Where the caret goes is told from the field's own
                        // left, ten in from its box: see tools_field_press.)
                        hits.push((Rect { x: tx - px(10.0), ..er }, Hit::Field));
                        continue;
                    }
                    let mut right = rr.x + rr.w - px(4.0);
                    let run = if t.done == 0 { self.todo_run(&t) } else { None };
                    if on {
                        let words = self.todo_whose(id, &t.of);
                        let lit = self.tools_lit(id, Hit::Act(k, 1));
                        right = self.tools_chip(right, rr, &words, None, true, lit, Hit::Act(k, 1), ink, hits) - px(4.0);
                    }
                    match run {
                        Some((_, Run::Done)) => {
                            let lit = self.tools_lit(id, Hit::Act(k, 4));
                            right = self.tools_chip(right, rr, "Done?", Some(icons::CHECK), false, lit, Hit::Act(k, 4), ink, hits) - px(4.0);
                        }
                        Some((_, how)) => {
                            let m = Rect { x: right - px(20.0), y: rr.y, w: px(20.0), h: rh };
                            let lit = self.tools_lit(id, Hit::Act(k, 3));
                            self.canvas.icon_in(icons::PROG_CLAUDE, m, px(13.0), if how == Run::Waits { ink.warn } else if lit { ink.text } else { ink.dim });
                            hits.push((m, Hit::Act(k, 3)));
                            right = m.x - px(2.0);
                        }
                        None if on && t.done == 0 => {
                            let lit = self.tools_lit(id, Hit::Act(k, 2));
                            right = self.tools_chip(right, rr, "Start", Some(icons::PROG_CLAUDE), false, lit, Hit::Act(k, 2), ink, hits) - px(4.0);
                        }
                        None => {}
                    }
                    let color = if t.done != 0 || gone { ink.faint } else { ink.text };
                    let end = self.canvas.text_fit(&mut self.fonts.ui, &t.text, tx, ty, (right - tx - px(4.0)).max(0), color, rr);
                    if t.done != 0 {
                        self.canvas.fill(Rect { x: tx, y: ty + uh * 11 / 20, w: end - tx, h: 1 }, ink.faint);
                    }
                }
            }
        }
        // Where the one held would go.
        if let Some((_, Some(at))) = held {
            if at >= from && at <= to {
                let y = list.y + (at - from) as i32 * rh;
                self.canvas.round_fill(Rect { x: r.x + pad + px(4.0), y: y - px(1.0), w: r.w - 2 * pad - px(8.0), h: px(2.0).max(2) }, px(1.0), ink.text, 200);
            }
        }
    }

    pub(super) fn todo_tab_click(&mut self, id: PaneId, h: Hit) {
        self.todo_edit_end(id);
        let rows = self.todo_rows(id);
        let at = |k: usize| match rows.get(k) {
            Some(Row::Todo(t)) => Some(*t),
            _ => None,
        };
        match h {
            Hit::Choice(0) => {
                self.todo_turn(id);
                self.tools_focus = Some(id);
            }
            Hit::Choice(1) => self.tools_focus = Some(id),
            Hit::Choice(2) => {
                if let Some((t, of, _)) = self.tools.get_mut(&id).and_then(|v| v.todo.said.take()) {
                    self.todo_of(t, of);
                }
            }
            Hit::Choice(3) => {
                let these: Vec<u64> = rows.iter().filter_map(|r| if let Row::Todo(t) = r { Some(*t) } else { None }).collect();
                self.todos.edit(|s| s.todos.retain(|t| t.done == 0 || !these.contains(&t.id)));
            }
            Hit::Row(k) => match rows.get(k) {
                Some(Row::Head(pane)) => self.go_owner(*pane),
                // Held: let go where it is, its words are changed; moved, it
                // goes there.
                Some(Row::Todo(t)) => self.todo_drag = Some(TodoDrag { view: id, id: *t, from: self.pointer, moving: false, at: None }),
                _ => {}
            },
            Hit::Act(k, 0 | 4) => {
                if let Some(t) = at(k) {
                    self.todo_tick(t);
                }
            }
            Hit::Act(k, 1) => {
                if let Some(t) = at(k) {
                    self.todo_scope_menu(id, t);
                }
            }
            Hit::Act(k, 2) => {
                if let Some(t) = at(k) {
                    self.todo_start(t);
                }
            }
            Hit::Act(k, 3) => {
                if let Some((p, _)) = at(k).and_then(|t| self.todo(t)).and_then(|t| self.todo_run(t)) {
                    self.go_owner(p);
                }
            }
            _ => {}
        }
    }

    fn todo_tick(&mut self, id: u64) {
        let now = crate::app::clips::now_secs();
        self.todos.edit(|s| {
            if let Some(t) = s.get(id) {
                t.done = if t.done == 0 { now } else { 0 };
                if t.done != 0 {
                    t.run = None;
                }
            }
        });
    }

    fn todo_scope_menu(&mut self, view: PaneId, id: u64) {
        let Some(now) = self.todo(id).map(|t| self.owner(&t.of)) else { return };
        let used = self.todos.v.todos.iter().filter_map(|t| self.owner(&t.of)).collect();
        self.scope_menu(view, now, used, &|p| Action::TodoScope(view, id, p));
    }

    /// Whose a note or a to-do is: a menu, `now` ticked. From a pane, its
    /// own or global; from jot's panel, the panes on screen and those with
    /// some too (`used`).
    pub(super) fn scope_menu(&mut self, view: PaneId, now: Option<PaneId>, used: Vec<PaneId>, act: &dyn Fn(PaneId) -> Action) {
        let row = |label: String, hint: String, p: PaneId| Some(Item { label, hint, action: act(p) });
        let (mut items, mut at) = (Vec::new(), Vec::new());
        if view == PANEL {
            items.push(row("Global".into(), String::new(), 0));
            at.push(None);
            for p in crate::app::roamer::drawn_in(self.ws()).into_iter().chain(self.roam_drawn()).map(crate::mux::base_id).chain(used) {
                if !at.contains(&Some(p)) {
                    let (_, name, ws) = self.owner_named(p);
                    items.push(row(name, ws, p));
                    at.push(Some(p));
                }
            }
        } else {
            let p = crate::mux::base_id(view);
            items.extend([row("This pane".into(), String::new(), p), row("Global".into(), String::new(), 0)]);
            at.extend([Some(p), None]);
        }
        self.open_items_menu(items);
        let dim = self.cur_theme.chrome().dim;
        if let Some(m) = &mut self.menu {
            m.icons = at.iter().map(|p| (*p == now).then_some((icons::CHECK, dim))).collect();
        }
    }

    /// From that menu: `id` pane `p`'s from now on (0: global).
    pub(in crate::app) fn todo_scope(&mut self, view: PaneId, id: u64, p: PaneId) {
        let Some(was) = self.todo(id).map(|t| t.of.clone()) else { return };
        let of = self.of_view(p);
        if was == of {
            return;
        }
        self.todo_of(id, of);
        if view != PANEL {
            if let Some(v) = self.tools.get_mut(&view) {
                v.todo.said = Some((id, was, std::time::Instant::now()));
            }
        }
        self.tools_touch_all();
    }

    /// A row's own menu, on a right click.
    pub(super) fn todo_row_menu(&mut self, view: PaneId, k: usize) {
        let Some(Row::Todo(t)) = self.todo_rows(view).get(k).cloned() else { return };
        let Some((done, text)) = self.todo(t).map(|t| (t.done != 0, t.text.clone())) else { return };
        let row = |label: &str, action| Some(Item { label: label.into(), hint: String::new(), action });
        let mut items = Vec::new();
        if !done {
            items.push(row("Start with Claude", Action::TodoStart(t)));
        }
        items.extend([row("Edit", Action::TodoEdit(view, t)), row("Copy", Action::CopyText(text)), None, row("Delete", Action::TodoDelete(t))]);
        self.open_items_menu(items);
    }

    pub(in crate::app) fn todo_delete(&mut self, id: u64) {
        self.todos.edit(|s| s.todos.retain(|t| t.id != id));
        self.tools_touch_all();
    }

    /// Its words changed where they are.
    pub(in crate::app) fn todo_edit(&mut self, view: PaneId, id: u64) {
        let Some(text) = self.todo(id).map(|t| t.text.clone()) else { return };
        if let Some(v) = self.tools.get_mut(&view) {
            v.todo.edit = Some((id, TextField::new(&text)));
        }
        self.tools_focus = Some(view);
        self.tools_touch(view);
    }

    /// The words being changed, kept; none left, and it goes.
    pub(in crate::app) fn todo_edit_end(&mut self, view: PaneId) {
        let Some((id, f)) = self.tools.get_mut(&view).and_then(|v| v.todo.edit.take()) else { return };
        let text = f.string().trim().to_string();
        if self.todo(id).is_some_and(|t| t.text != text) {
            self.todos.edit(|s| {
                if text.is_empty() {
                    s.todos.retain(|t| t.id != id);
                } else if let Some(t) = s.get(id) {
                    t.text = text;
                }
            });
        }
        self.tools_touch(view);
    }

    pub(super) fn todo_tab_key(&mut self, id: PaneId, code: KeyCode) -> bool {
        let editing = self.tools.get(&id).is_some_and(|v| v.todo.edit.is_some());
        match code {
            KeyCode::Enter | KeyCode::NumpadEnter if editing => self.todo_edit_end(id),
            KeyCode::Enter | KeyCode::NumpadEnter => {
                let of = self.todo_to(id);
                let Some(v) = self.tools.get_mut(&id) else { return false };
                let text = v.todo.field.string().trim().to_string();
                v.todo.field = TextField::default();
                v.todo.to = None;
                if !text.is_empty() {
                    self.todos.edit(|s| s.add(&text, of));
                }
            }
            KeyCode::Tab if !editing => self.todo_turn(id),
            _ => return false,
        }
        true
    }

    /// A Claude opened on it, its words the prompt: beside its pane, or the
    /// one you are in. The keys stay where they were.
    pub(in crate::app) fn todo_start(&mut self, id: u64) {
        let Some(t) = self.todo(id).cloned() else { return };
        if let Some(v) = self.owner(&t.of).and_then(|p| self.views(p).into_iter().next()) {
            if self.popout_of(v).is_none() {
                self.go_pane(v);
            }
        }
        let Some(was) = self.focused() else { return };
        let cwd = self.panes.get(&was).and_then(|p| p.pty.cwd()).unwrap_or_else(crate::pty::home);
        self.run_once = Some(format!("claude {}", quoted(&t.text)));
        let dir = self.split_way(was);
        self.split_with(dir, Start { cmd: String::new(), cwd, pane: None, host: None, key: None });
        self.run_once = None;
        let Some(new) = self.focused().filter(|f| *f != was) else { return };
        let run = self.of_view(new);
        let now = crate::app::clips::now_secs();
        self.todos.edit(|s| {
            if let Some(t) = s.get(id) {
                (t.run, t.run_at) = (Some(run), now);
            }
        });
        self.set_focus(was);
        self.tools_touch_all();
    }

    /// One held, the pointer moved: where it would go. True while one is.
    pub(super) fn todo_drag_move(&mut self, x: i32, y: i32) -> bool {
        let Some(d) = &self.todo_drag else { return false };
        let (view, from, moving) = (d.view, d.from, d.moving);
        if !moving && (x - from.0).abs().max((y - from.1).abs()) < self.px(5.0) {
            return true;
        }
        // The row under it, its upper half before it, its lower after.
        let rows = self.tools_hits.iter().filter(|(_, v, _)| *v == view).filter_map(|(r, _, h)| if let Hit::Row(k) = h { Some((*k, *r)) } else { None });
        let at = rows.min_by_key(|(_, r)| (r.y + r.h / 2 - y).abs()).map(|(k, r)| if y < r.y + r.h / 2 { k } else { k + 1 });
        // Over jot's first head: at the end of the global ones, that head
        // being under them.
        if let Some(d) = &mut self.todo_drag {
            (d.moving, d.at) = (true, at);
        }
        if let Some(w) = &self.window {
            w.set_cursor(CursorIcon::Grabbing);
        }
        self.tools_dirty = true;
        self.redraw();
        true
    }

    /// Let go: there, whose the row over it is; not moved, its words
    /// changed.
    pub(super) fn todo_drag_end(&mut self) -> bool {
        let Some(d) = self.todo_drag.take() else { return false };
        if !d.moving {
            self.todo_edit(d.view, d.id);
            return true;
        }
        self.tools_dirty = true;
        self.redraw();
        let Some(at) = d.at else { return true };
        let rows = self.todo_rows(d.view);
        let (above, below) = (at.checked_sub(1).and_then(|k| rows.get(k)), rows.get(at));
        let of = match above {
            Some(Row::Todo(t)) => self.todo(*t).map(|t| t.of.clone()).unwrap_or_default(),
            Some(Row::Head(p)) => self.of_view(*p),
            _ => self.of_view(d.view),
        };
        let beside = match (above, below) {
            (_, Some(Row::Todo(b))) if *b != d.id => Some((*b, false)),
            (Some(Row::Todo(a)), _) if *a != d.id => Some((*a, true)),
            _ => None,
        };
        self.todos.edit(|s| s.put(d.id, beside, of));
        self.tools_touch_all();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn todo(id: u64, pane: u64, done: u64) -> Todo {
        Todo { id, text: format!("t{id}"), done, of: Of { pane, ..Default::default() }, ..Default::default() }
    }
    fn owner(of: &Of) -> Option<PaneId> {
        // 9's terminal has ended.
        (of.pane != 0 && of.pane != 9).then_some(of.pane)
    }

    #[test]
    fn one_list_seen_from_a_pane_and_from_jot() {
        let all = [todo(1, 0, 0), todo(2, 5, 0), todo(3, 0, 7), todo(4, 9, 0), todo(5, 5, 8), todo(6, 5, 0), todo(7, 6, 0)];
        // All: global first (the ended pane's among them), then by pane.
        assert_eq!(rows_of(&all, None, &owner), vec![Row::Todo(1), Row::Todo(4), Row::Todo(3), Row::Head(5), Row::Todo(2), Row::Todo(6), Row::Todo(5), Row::Head(6), Row::Todo(7), Row::Clear]);
        assert_eq!(rows_of(&all, Some(5), &owner), vec![Row::Todo(2), Row::Todo(6), Row::Todo(5), Row::Clear]);
        assert_eq!(rows_of(&all, Some(6), &owner), vec![Row::Todo(7)]);
        assert_eq!(rows_of(&all, Some(8), &owner), vec![]);
    }

    #[test]
    fn put_beside_another_it_is_whose_that_is() {
        let mut s = TodoStore { todos: vec![todo(1, 0, 0), todo(2, 5, 0), todo(3, 5, 0)] };
        let of = Of { pane: 5, ..Default::default() };
        s.put(1, Some((3, false)), of.clone());
        assert_eq!(s.todos.iter().map(|t| (t.id, t.of.pane)).collect::<Vec<_>>(), [(2, 5), (1, 5), (3, 5)]);
        s.put(2, Some((3, true)), Of::default());
        assert_eq!(s.todos.iter().map(|t| (t.id, t.of.pane)).collect::<Vec<_>>(), [(1, 5), (3, 5), (2, 0)]);
        // Nowhere said: where it was.
        s.put(3, None, of);
        assert_eq!(s.todos.iter().map(|t| t.id).collect::<Vec<_>>(), [1, 3, 2]);
    }

    #[test]
    fn kept_and_read_back() {
        let mut s = TodoStore::default();
        s.add("it's \"one\"", Of { pane: 4, era: 12, ..Default::default() });
        s.add("two", Of::default());
        s.todos[0].run = Some(Of { pane: 8, ..Default::default() });
        s.todos[0].run_at = 3;
        let back: TodoStore = toml::from_str(&toml::to_string(&s).unwrap()).unwrap();
        assert_eq!(back.todos, s.todos);
    }

    #[test]
    fn words_are_one_argument() {
        assert_eq!(quoted("it's $HOME !x"), "'it'\\''s $HOME !x'");
    }
}
