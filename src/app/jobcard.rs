//! A running command's card (14b on the "jot: not built yet" canvas),
//! rested on its header chip a moment: how it is first, in a sentence only
//! when it is not well (amber: heavy; red: this machine short of memory),
//! then its memory against the machine's, its CPU over the last minute (bars
//! against its own peak, words in cores),
//! the GPU's memory when it has any, its own processes biggest
//! first, and what can be done (Pause, Stop; Kill when the machine is in
//! trouble; the bell, told when it ends). The pointer can go into it; it
//! goes as the pointer leaves it and the chip, with a click elsewhere or a
//! key.

use super::jobrow::{self, HIST_LEN};
use super::*;
use crate::canvas::{icons, mix};

/// How long the pointer rests on the chip before the card opens.
const CARD_AFTER: Duration = Duration::from_millis(350);

const GREEN: u32 = 0x8BE0AE;
const AMBER: u32 = 0xFFB37A;
const RED: u32 = 0xFF8A8A;

pub(super) struct JobCard {
    pane: PaneId,
    anchor: Rect,
    rect: Rect,
    hits: Vec<(Rect, CardDo)>,
    lit: Option<CardDo>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum CardDo {
    Pause,
    Stop,
    Kill,
    Notify,
}

/// How a command is: fine, heavy, or holding memory the machine is short of.
#[derive(Clone, Copy, PartialEq)]
enum Health {
    Fine,
    Heavy,
    Short,
}

impl App {
    /// The command running in pane `id` and since when (its job, else
    /// what is in the foreground).
    fn job_now(&self, id: PaneId) -> Option<(String, Instant)> {
        if self.pane_doing(id).is_none_or(|d| d.ok.is_some()) {
            return None;
        }
        let p = self.panes.get(&id)?;
        match self.running_job(id) {
            Some((_, since, cmd)) => Some((cmd, since)),
            None => Some((p.pty.foreground()?, p.fg_since.1)),
        }
    }

    /// The pointer moved: the card opened after a rest on a running
    /// command's chip, its buttons lit, or closed off it and the chip. True
    /// when the pointer is on the card (the move is its).
    pub(super) fn job_card_track(&mut self, x: i32, y: i32) -> bool {
        let slack = self.px(6.0);
        let grow = |r: Rect| Rect { x: r.x - slack, y: r.y - slack, w: r.w + 2 * slack, h: r.h + 2 * slack };
        if let Some(card) = self.job_card.as_mut() {
            // The chip, the card, and the gap between them.
            let (a, r) = (card.anchor, card.rect);
            let top = a.y.min(r.y);
            let bottom = (a.y + a.h).max(r.y + r.h);
            let bridge = Rect { x: a.x.max(r.x), y: top, w: (a.x + a.w).min(r.x + r.w) - a.x.max(r.x), h: bottom - top };
            if grow(r).contains(x, y) {
                let lit = card.hits.iter().find(|(h, _)| h.contains(x, y)).map(|(_, d)| *d);
                if lit != card.lit {
                    card.lit = lit;
                    self.full = true;
                    self.redraw();
                }
                if let Some(w) = &self.window {
                    w.set_cursor(CursorIcon::Default);
                }
                return true;
            }
            if grow(a).contains(x, y) || bridge.contains(x, y) {
                return false;
            }
            self.close_job_card();
            return false;
        }
        let on = self.multi_tags.iter().find(|(r, _, k)| *k == watch::Tag::Job && r.contains(x, y)).map(|(r, id, _)| (*id, *r));
        match on {
            Some((id, r)) if self.job_now(id).is_some() => {
                if self.job_card_due.is_none_or(|(d, _, _)| d != id) {
                    self.job_card_due = Some((id, r, Instant::now() + CARD_AFTER));
                }
            }
            _ => self.job_card_due = None,
        }
        false
    }

    /// When the card is due: opened then. The time to wake for it.
    pub(super) fn job_card_tick(&mut self) -> Option<Instant> {
        let (id, anchor, due) = self.job_card_due?;
        if due > Instant::now() {
            return Some(due);
        }
        self.job_card_due = None;
        if self.job_now(id).is_some() && self.histpop.is_none() && self.menu.is_none() && anchor.contains(self.pointer.0, self.pointer.1) {
            self.sample_load(id);
            self.job_card = Some(JobCard { pane: id, anchor, rect: Rect::default(), hits: Vec::new(), lit: None });
            self.full = true;
            self.redraw();
        }
        None
    }

    pub(super) fn close_job_card(&mut self) {
        self.job_card_due = None;
        if self.job_card.take().is_some() {
            self.full = true;
            self.redraw();
        }
    }

    /// A press while it is up: its button done (true); elsewhere it goes,
    /// and the press goes on to what is there (false).
    pub(super) fn job_card_click(&mut self) -> bool {
        let (x, y) = self.pointer;
        let Some(card) = self.job_card.as_ref() else { return false };
        if !card.rect.contains(x, y) {
            self.close_job_card();
            return false;
        }
        let id = card.pane;
        match card.hits.iter().find(|(r, _)| r.contains(x, y)).map(|(_, d)| *d) {
            Some(CardDo::Pause) => {
                self.close_job_card();
                self.pause_job(id);
            }
            Some(CardDo::Stop) => {
                self.close_job_card();
                self.stop_job(id);
            }
            Some(CardDo::Kill) => {
                self.close_job_card();
                self.kill_job(id);
            }
            Some(CardDo::Notify) => {
                let on = self.panes.get(&id).is_some_and(|p| p.shell.notify);
                self.set_notify(id, !on);
                self.full = true;
                self.redraw();
            }
            None => {}
        }
        true
    }

    /// What the card says about how it is, and in what color.
    fn job_health(&self, id: PaneId) -> (Health, Option<String>) {
        let Some(l) = self.job_load.get(&id) else { return (Health::Fine, None) };
        let gb = |kb: f64| info::memory(&format!("{kb} kB"));
        if let Some((total, avail)) = jobrow::machine_memory() {
            if avail < (total * 0.08).max(1024.0 * 1024.0) && l.kb > total * 0.25 {
                return (Health::Short, Some(format!("This machine has {} free. This job holds {}; the system may start killing processes.", gb(avail), gb(l.kb))));
            }
            if l.kb >= jobrow::HEAVY_KB {
                let share = (l.kb / total * 100.0).round();
                let climbing = if self.climbing(id) { ", and climbing" } else { "" };
                return (Health::Heavy, Some(format!("Using {}, {share:.0}% of this machine's memory{climbing}.", gb(l.kb))));
            }
        }
        if let Some(since) = self.busy_since(id) {
            let cores = (l.pct / 100.0).round() as u32;
            return (Health::Heavy, Some(format!("Keeping {cores} of {} cores busy for {}.", jobrow::cores(), commands::short_time(since.elapsed()))));
        }
        (Health::Fine, None)
    }

    /// When it might end, from the last time the same command ran here and
    /// went well.
    fn job_eta(&self, id: PaneId, cmd: &str, since: Instant) -> Option<String> {
        let p = self.panes.get(&id)?;
        let last = p.shell.blocks.iter().rev().find(|b| commands::without_cd(&b.command).trim() == cmd && b.exit.is_none_or(|e| e == 0) && b.took >= Duration::from_secs(5))?;
        let now = since.elapsed();
        Some(if now < last.took {
            format!("About {} left · last run {}", jobrow::clock(last.took - now), commands::short_time(last.took))
        } else {
            format!("Longer than last run ({})", commands::short_time(last.took))
        })
    }

    pub(super) fn draw_job_card(&mut self) {
        let Some(card) = self.job_card.as_ref() else { return };
        let (id, anchor, lit) = (card.pane, card.anchor, card.lit);
        let Some((cmd, since)) = self.job_now(id) else {
            self.job_card = None;
            return;
        };
        let c = self.cur_theme.chrome();
        let scale = self.scale;
        let px = move |v: f32| (v * scale).round() as i32;
        let (uh, sh, mh) = (self.fonts.ui.height, self.fonts.small.height, self.fonts.mono.height);
        let pad = px(14.0);
        let w = px(380.0).min(self.canvas.width - px(16.0));
        let inner = w - pad * 2;
        let (health, said) = self.job_health(id);
        let tone = match health {
            Health::Fine => GREEN,
            Health::Heavy => AMBER,
            Health::Short => RED,
        };
        let eta = self.job_eta(id, &cmd, since);
        let notify = self.panes.get(&id).is_some_and(|p| p.shell.notify);
        let load = self.job_load.get(&id).map(|l| (l.kb, l.pct, l.hist.iter().copied().collect::<Vec<f32>>(), l.procs.iter().map(|p| (p.pid, p.name.clone(), p.pct, p.kb)).collect::<Vec<_>>()));
        let machine = jobrow::machine_memory();
        let cores = jobrow::cores();
        // The GPU, read only while the card is up, and only for a command
        // on it.
        let gpu = load.as_ref().and_then(|_| jobrow::gpu());
        let gpu_of = |pid: i32| gpu.as_ref().and_then(|g| g.per_pid.get(&pid).copied()).unwrap_or(0);
        let gpu_mib: u64 = load.as_ref().map_or(0, |l| l.3.iter().map(|p| gpu_of(p.0)).sum());
        // The sentence, wrapped to the card.
        let said_lines: Vec<String> = said.as_deref().map(|s| self.wrap_words(s, inner - px(20.0))).unwrap_or_default();
        // Heights.
        let head_h = px(42.0);
        let eta_h = if eta.is_some() { sh + px(8.0) } else { 0 };
        let say_h = if said_lines.is_empty() { 0 } else { said_lines.len() as i32 * (sh + px(4.0)) + px(16.0) + px(10.0) };
        let row_h = px(26.0);
        let metric_rows = match &load {
            Some(_) => 2 + (gpu_mib > 0) as i32,
            None => 0,
        };
        let legend_h = if health == Health::Short { sh + px(4.0) } else { 0 };
        let metrics_h = if metric_rows > 0 { metric_rows * row_h + legend_h + px(16.0) } else { 0 };
        let procs: Vec<(i32, String, f32, f64)> = load.as_ref().map(|l| {
            let mut v = l.3.clone();
            v.sort_by(|a, b| b.3.partial_cmp(&a.3).unwrap_or(std::cmp::Ordering::Equal));
            v
        }).unwrap_or_default();
        let shown = procs.len().min(2);
        let more = procs.len() - shown;
        let procs_h = if procs.is_empty() { 0 } else { (1 + shown as i32 + (more > 0) as i32) * (sh + px(7.0)) + px(16.0) };
        let acts_h = px(48.0);
        let h = head_h + eta_h + say_h + metrics_h + procs_h + acts_h;
        let x = (anchor.x + anchor.w - w).clamp(px(8.0), (self.canvas.width - w - px(8.0)).max(px(8.0)));
        let below = anchor.y + anchor.h + px(4.0);
        let y = if below + h + px(8.0) > self.canvas.height { (anchor.y - h - px(4.0)).max(px(4.0)) } else { below };
        let r = Rect { x, y, w, h };
        let s = px(18.0);
        let area = Rect { x: r.x - s, y: r.y - s, w: r.w + 2 * s, h: r.h + 2 * s };
        self.float_save(area);
        self.canvas.panel(r, px(10.0), c.panel, c.edge);
        let mut hits = Vec::new();
        let ink = |color: u32| mix(c.dim, color, 210);
        let line = |app: &mut App, y: i32| app.canvas.fill(Rect { x: r.x + px(1.0), y, w: r.w - px(2.0), h: 1 }, c.edge);
        // The command: how it is, what it is, how long.
        let mut ty = r.y;
        let dot = px(8.0);
        self.canvas.round_fill(Rect { x: r.x + pad, y: ty + (head_h - dot) / 2, w: dot, h: dot }, dot / 2, ink(tone), 255);
        let clock = jobrow::clock(since.elapsed());
        let cw = self.fonts.ui.width(&clock);
        self.canvas.text(&mut self.fonts.ui, &clock, (r.x + r.w - pad - cw) as f32, ty + (head_h - uh) / 2, c.dim, r);
        let cx = r.x + pad + dot + px(10.0);
        self.canvas.text_fit(&mut self.fonts.mono, &cmd, cx, ty + (head_h - mh) / 2, (r.x + r.w - pad - cw - px(12.0) - cx).max(0), c.text, r);
        ty += head_h;
        if let Some(eta) = &eta {
            self.canvas.text(&mut self.fonts.small, eta, cx as f32, ty - px(6.0), c.dim, r);
            ty += eta_h;
        }
        // In words, when it is not well.
        if !said_lines.is_empty() {
            let b = Rect { x: r.x + px(10.0), y: ty, w: r.w - px(20.0), h: say_h - px(10.0) };
            self.canvas.round_fill(b, px(7.0), mix(c.panel, tone, 26), 255);
            let mut ly = b.y + px(8.0);
            for l in &said_lines {
                self.canvas.text(&mut self.fonts.small, l, (b.x + px(10.0)) as f32, ly, mix(c.text, tone, 120), b);
                ly += sh + px(4.0);
            }
            ty += say_h;
        }
        // Memory, CPU, GPU.
        let label_w = px(62.0);
        let value_w = px(78.0);
        let track = mix(c.panel, c.text, 30);
        if let Some((kb, pct, hist, _)) = &load {
            line(self, ty);
            ty += px(8.0);
            let bar_x = r.x + pad + label_w;
            let bar_w = inner - label_w - value_w - px(8.0);
            let value = |app: &mut App, text: &str, y: i32, color: u32| {
                let vw = app.fonts.small.width(text);
                app.canvas.text(&mut app.fonts.small, text, (r.x + r.w - pad - vw) as f32, y + (row_h - sh) / 2, color, r);
            };
            let fill_color = match health {
                Health::Fine => c.dim,
                _ => ink(tone),
            };
            // Memory: this job against the machine (and, short, the rest
            // and what is free).
            self.canvas.text(&mut self.fonts.small, "Memory", (r.x + pad) as f32, ty + (row_h - sh) / 2, c.dim, r);
            let bh = px(6.0);
            let by = ty + (row_h - bh) / 2;
            self.canvas.round_fill(Rect { x: bar_x, y: by, w: bar_w, h: bh }, bh / 2, track, 255);
            if let Some((total, avail)) = machine {
                let job_w = ((kb / total) as f32 * bar_w as f32).round().clamp(px(2.0) as f32, bar_w as f32) as i32;
                if health == Health::Short {
                    let others = ((total - avail - kb).max(0.0) / total * bar_w as f64).round() as i32;
                    self.canvas.round_fill(Rect { x: bar_x, y: by, w: (job_w + others).min(bar_w), h: bh }, bh / 2, mix(c.panel, c.text, 70), 255);
                }
                self.canvas.round_fill(Rect { x: bar_x, y: by, w: job_w, h: bh }, bh / 2, fill_color, 255);
            }
            let mem = info::memory(&format!("{kb} kB"));
            value(self, &mem, ty, if health == Health::Fine { c.text } else { ink(tone) });
            ty += row_h;
            if health == Health::Short {
                self.canvas.text(&mut self.fonts.small, "this job · everything else · free", bar_x as f32, ty - px(4.0), c.faint, r);
                ty += legend_h;
            }
            // CPU: the last minute, in bars, against every core.
            self.canvas.text(&mut self.fonts.small, "CPU", (r.x + pad) as f32, ty + (row_h - sh) / 2, c.dim, r);
            // Against its own peak (a core at least): one core busy reads as
            // busy; the words say how many of all.
            let full = hist.iter().copied().fold(100.0f32, f32::max);
            let (bw, gap) = (px(5.0), px(2.0));
            let sh_max = px(16.0);
            let base = ty + (row_h + sh_max) / 2;
            for (i, v) in hist.iter().enumerate() {
                let hgt = ((v / full).clamp(0.0, 1.0) * sh_max as f32).round().max(px(1.0) as f32) as i32;
                let last = i + 1 == hist.len();
                let bx = bar_x + (HIST_LEN - hist.len() + i) as i32 * (bw + gap);
                self.canvas.fill(Rect { x: bx, y: base - hgt, w: bw, h: hgt }, if last { mix(c.dim, c.text, 160) } else { mix(c.panel, c.dim, 170) });
            }
            let busy = ((pct / 100.0).round() as u32).min(cores);
            value(self, &format!("{busy} of {cores}"), ty, c.text);
            ty += row_h;
            // GPU: its memory there, and how busy the card is.
            if gpu_mib > 0 {
                let g = gpu.clone().unwrap_or_default();
                self.canvas.text(&mut self.fonts.small, "GPU", (r.x + pad) as f32, ty + (row_h - sh) / 2, c.dim, r);
                let by = ty + (row_h - bh) / 2;
                self.canvas.round_fill(Rect { x: bar_x, y: by, w: bar_w, h: bh }, bh / 2, track, 255);
                if g.total_mib > 0 {
                    let gw = ((gpu_mib as f32 / g.total_mib as f32) * bar_w as f32).round().clamp(px(2.0) as f32, bar_w as f32) as i32;
                    self.canvas.round_fill(Rect { x: bar_x, y: by, w: gw, h: bh }, bh / 2, c.dim, 255);
                }
                let gv = format!("{} · {}%", info::memory(&format!("{} kB", gpu_mib * 1024)), g.busy);
                value(self, &gv, ty, c.text);
                ty += row_h;
            }
            ty += px(8.0);
        }
        // Its own processes, biggest first.
        if !procs.is_empty() {
            line(self, ty);
            ty += px(8.0);
            let lh = sh + px(7.0);
            let gpu_col = gpu_mib > 0;
            let mem_x = r.x + r.w - pad;
            let cpu_x = mem_x - px(70.0);
            let gpu_x = cpu_x - px(62.0);
            let right = |app: &mut App, text: &str, edge: i32, y: i32, color: u32| {
                let tw = app.fonts.small.width(text);
                app.canvas.text(&mut app.fonts.small, text, (edge - tw) as f32, y, color, r);
            };
            let head = format!("Its processes · {}", procs.len());
            self.canvas.text(&mut self.fonts.small, &head, (r.x + pad) as f32, ty, c.faint, r);
            right(self, "Memory", mem_x, ty, c.faint);
            right(self, "CPU", cpu_x, ty, c.faint);
            if gpu_col {
                right(self, "GPU", gpu_x, ty, c.faint);
            }
            ty += lh;
            let name_room = if gpu_col { gpu_x - px(50.0) } else { cpu_x - px(44.0) } - (r.x + pad);
            for (i, (pid, name, pct, kb)) in procs.iter().take(shown).enumerate() {
                self.canvas.text_fit(&mut self.fonts.small, name, r.x + pad, ty, name_room, c.text, r);
                right(self, &format!("{pct:.0}%"), cpu_x, ty, c.text);
                // The one to blame, in the card's color.
                let blame = i == 0 && health != Health::Fine;
                right(self, &info::memory(&format!("{kb} kB")), mem_x, ty, if blame { ink(tone) } else { c.text });
                if gpu_col {
                    let g = gpu_of(*pid);
                    right(self, &if g > 0 { info::memory(&format!("{} kB", g * 1024)) } else { String::new() }, gpu_x, ty, c.text);
                }
                ty += lh;
            }
            if more > 0 {
                let rest: f64 = procs.iter().skip(shown).map(|p| p.3).sum();
                self.canvas.text(&mut self.fonts.small, &format!("+{more} more"), (r.x + pad) as f32, ty, c.dim, r);
                right(self, &info::memory(&format!("{rest} kB")), mem_x, ty, c.dim);
                ty += lh;
            }
            ty += px(8.0);
        }
        // What can be done.
        line(self, ty);
        let bh = px(28.0);
        let by = ty + (acts_h - bh) / 2;
        let mut bx = r.x + pad;
        let mut acts = vec![(CardDo::Pause, "Pause", false), (CardDo::Stop, "Stop", true)];
        if health == Health::Short {
            acts.push((CardDo::Kill, "Kill", true));
        }
        for (d, label, red) in acts {
            let tw = self.fonts.small.width(label);
            let b = Rect { x: bx, y: by, w: tw + px(20.0), h: bh };
            let on = lit == Some(d);
            let bg = match (red, on) {
                (true, true) => mix(c.panel, RED, 60),
                (true, false) => mix(c.panel, RED, 30),
                (false, true) => mix(c.panel, c.text, 52),
                (false, false) => mix(c.panel, c.text, 30),
            };
            self.canvas.round_fill(b, px(6.0), bg, 255);
            self.canvas.text(&mut self.fonts.small, label, (b.x + px(10.0)) as f32, b.y + (bh - sh) / 2, if red { mix(c.text, RED, 170) } else { c.text }, b);
            hits.push((b, d));
            bx += b.w + px(6.0);
        }
        // The bell, as the header's: told when it ends.
        let b = Rect { x: r.x + r.w - pad - bh + px(6.0), y: by, w: bh, h: bh };
        if lit == Some(CardDo::Notify) {
            self.canvas.round_fill(b, px(6.0), mix(c.panel, c.text, 40), 255);
        }
        let iw = px(16.0);
        self.canvas.icon_in(icons::BELL, Rect { x: b.x + (bh - iw) / 2, y: b.y + (bh - iw) / 2, w: iw, h: iw }, iw, if notify { c.text } else { c.dim });
        hits.push((b, CardDo::Notify));
        if let Some(card) = self.job_card.as_mut() {
            card.rect = r;
            card.hits = hits;
        }
        self.damage.push(area);
        self.appear_float("jobcard", area, 0, -6);
    }

    /// What the card's bell does, for its tooltip.
    pub(super) fn job_card_tip(&self) -> Option<(Rect, String)> {
        let card = self.job_card.as_ref()?;
        let (x, y) = self.pointer;
        let (r, _) = card.hits.iter().find(|(r, d)| *d == CardDo::Notify && r.contains(x, y))?;
        let on = self.panes.get(&card.pane).is_some_and(|p| p.shell.notify);
        Some((*r, if on { "Told when it ends  ·  click to stop" } else { "Notify when it ends" }.to_string()))
    }

    /// Words in lines no wider than `room`, in the small font.
    fn wrap_words(&mut self, text: &str, room: i32) -> Vec<String> {
        let mut lines = Vec::new();
        let mut cur = String::new();
        for word in text.split_whitespace() {
            let next = if cur.is_empty() { word.to_string() } else { format!("{cur} {word}") };
            if !cur.is_empty() && self.fonts.small.width(&next) > room {
                lines.push(std::mem::replace(&mut cur, word.to_string()));
            } else {
                cur = next;
            }
        }
        if !cur.is_empty() {
            lines.push(cur);
        }
        lines
    }
}
