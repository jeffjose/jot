//! A pane's own text size. Ctrl = and Ctrl − change the window's, every
//! pane's; Ctrl Shift = and Ctrl Shift − this pane's alone, a step at a
//! time, and Ctrl Shift 0 gives it back the window's. A pane keeps its
//! steps over the window's, not a size: made two larger, it stays two
//! larger as the window's grows. Kept with the pane's own look (a theme,
//! a color: projects.rs), over a restart, for this computer's terminals.
//!
//! The window has its fonts (self.fonts) and one more set for each step a
//! pane is at. A pane at another step is drawn with its set swapped in
//! (draw_pane), and what turns its pixels into cells and back (layout, the
//! mouse, its cards and popups) asks its cell's size of cell_for.

use super::*;

/// How far a pane's text goes from the window's, either way.
const MOST: i32 = 12;

impl App {
    /// The size of a cell of pane `p`'s text, in pixels.
    pub(super) fn cell_for(&self, p: &Pane) -> (i32, i32) {
        match self.pane_fonts.get(&p.font_step).filter(|_| p.font_step != 0) {
            Some(f) => (f.cell_w, f.cell_h),
            None => (self.fonts.cell_w, self.fonts.cell_h),
        }
    }

    /// The same, by the pane's id (the window's, for none).
    pub(super) fn pane_cell(&self, id: PaneId) -> (i32, i32) {
        match self.panes.get(&id) {
            Some(p) => self.cell_for(p),
            None => (self.fonts.cell_w, self.fonts.cell_h),
        }
    }

    /// The fonts for a pane `step`s from the window's, made once.
    pub(super) fn ensure_pane_fonts(&mut self, step: i32) {
        if step == 0 || self.pane_fonts.contains_key(&step) {
            return;
        }
        let mut choice = self.font_choice();
        choice.size = (self.font_size + step as f32).clamp(6.0, 48.0);
        self.pane_fonts.insert(step, Fonts::new(&choice, self.scale));
    }

    /// The window's fonts made again (its size, its scale, a setting): each
    /// pane's made again from them, for the steps panes are at.
    pub(super) fn rebuild_pane_fonts(&mut self) {
        self.pane_fonts.clear();
        let steps: Vec<i32> = self.panes.values().map(|p| p.font_step).filter(|s| *s != 0).collect();
        for s in steps {
            self.ensure_pane_fonts(s);
        }
    }

    /// The pane's fonts in the window's place while it is drawn (true when
    /// they were swapped: swapped back the same way).
    pub(super) fn swap_pane_fonts(&mut self, id: PaneId) -> bool {
        let step = self.panes.get(&id).map_or(0, |p| p.font_step);
        if step == 0 {
            return false;
        }
        self.ensure_pane_fonts(step);
        match self.pane_fonts.get_mut(&step) {
            Some(f) => {
                std::mem::swap(&mut self.fonts, f);
                true
            }
            None => false,
        }
    }

    pub(super) fn unswap_pane_fonts(&mut self, id: PaneId) {
        let step = self.panes.get(&id).map_or(0, |p| p.font_step);
        if let Some(f) = self.pane_fonts.get_mut(&step) {
            std::mem::swap(&mut self.fonts, f);
        }
    }

    /// The pane you are in, its text a step larger (1) or smaller (-1), or
    /// (None) the window's again; kept with its look, and laid out again.
    pub(super) fn pane_text_step(&mut self, by: Option<i32>) {
        let Some(id) = self.focused() else { return };
        let Some(p) = self.panes.get_mut(&id) else { return };
        let step = match by {
            Some(d) => (p.font_step + d).clamp(-MOST, MOST),
            None => 0,
        };
        // (No smaller than the window's smallest, nor larger than its largest.)
        let step = step.clamp((6.0 - self.font_size).round() as i32, (48.0 - self.font_size).round() as i32);
        if step == p.font_step {
            return;
        }
        p.font_step = step;
        p.full = true;
        let (machine, sid) = (p.pty.machine, p.pty.pane);
        self.ensure_pane_fonts(step);
        // Kept with its own look, as its theme is: this computer's terminals.
        if machine == 0 {
            super::projects::change(|b| {
                let l = b.pane_looks.entry(sid).or_default();
                l.size = (step != 0).then_some(step);
                if l.is_empty() {
                    b.pane_looks.remove(&sid);
                }
            });
        }
        self.relayout();
        self.full = true;
        self.redraw();
    }

    /// What a pane's header says of its own text size: "+2", "−1"; none at
    /// the window's.
    pub(super) fn pane_step_label(&self, id: PaneId) -> Option<String> {
        let s = self.panes.get(&id)?.font_step;
        match s {
            0 => None,
            s if s > 0 => Some(format!("+{s}")),
            s => Some(format!("−{}", -s)),
        }
    }
}
