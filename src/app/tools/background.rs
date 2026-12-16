//! Tools' Background (PC04) and Timers (PC05). A command run in the
//! pane's folder without touching the pane: its output kept, how it went,
//! a field to start one. A pane on another machine runs it there, over
//! ssh, as its pane does. Timers: a command given a time (in 10 minutes, at
//! 15:00, every 5 minutes); each time it comes, a background run. Kept by
//! this window (a file in the state folder), not by the session: shut the
//! window and they wait for the next one.

use super::*;
use std::io::{BufRead, BufReader};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// How much of a run's output is kept.
const KEEP_LINES: usize = 4000;

#[derive(Default)]
struct RunState {
    lines: Vec<String>,
    /// Its exit (None: killed by a signal), once it ended.
    exit: Option<Option<i32>>,
    ended: Option<Instant>,
}

pub struct Run {
    pub cmd: String,
    pub started: Instant,

    state: Arc<Mutex<RunState>>,
    pid: i32,
    /// Its end already told (news on the Tools button, a toast).
    pub told: bool,
}

impl Run {
    pub fn running(&self) -> bool {
        self.state.lock().map(|s| s.exit.is_none()).unwrap_or(false)
    }
    pub fn exit(&self) -> Option<Option<i32>> {
        self.state.lock().ok().and_then(|s| s.exit)
    }
    pub fn ok(&self) -> Option<bool> {
        self.exit().map(|e| e == Some(0))
    }
    pub fn lines(&self) -> Vec<String> {
        self.state.lock().map(|s| s.lines.clone()).unwrap_or_default()
    }
    pub fn took(&self) -> Duration {
        let end = self.state.lock().ok().and_then(|s| s.ended).unwrap_or_else(Instant::now);
        end.duration_since(self.started)
    }
    fn stop(&self) {
        if self.pid > 0 {
            unsafe {
                libc::kill(-self.pid, libc::SIGTERM);
            }
        }
    }
}

/// Starts `cmd` in `cwd` (over ssh on `host` when given), its output
/// and its end kept as it comes.
fn spawn(cmd: &str, cwd: &std::path::Path, host: Option<&str>) -> Run {
    use std::os::unix::process::CommandExt;
    let state = Arc::new(Mutex::new(RunState::default()));
    let mut c = match host {
        Some(h) => {
            let mut c = std::process::Command::new("ssh");
            let quoted = cwd.to_string_lossy().replace('\'', "'\\''");
            c.args(["-T", "-o", "BatchMode=yes", h, &format!("cd '{quoted}' && {cmd}")]);
            c
        }
        None => {
            let shell = std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/sh".into());
            let mut c = std::process::Command::new(shell);
            c.arg("-c").arg(cmd).current_dir(cwd);
            c
        }
    };
    c.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).process_group(0);
    let mut pid = 0;
    match c.spawn() {
        Ok(mut child) => {
            pid = child.id() as i32;
            let read = |pipe: Option<Box<dyn std::io::Read + Send>>, state: Arc<Mutex<RunState>>| {
                if let Some(pipe) = pipe {
                    std::thread::spawn(move || {
                        for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                            if let Ok(mut s) = state.lock() {
                                s.lines.push(line);
                                if s.lines.len() > KEEP_LINES {
                                    let extra = s.lines.len() - KEEP_LINES;
                                    s.lines.drain(..extra);
                                }
                            }
                        }
                    });
                }
            };
            read(child.stdout.take().map(|p| Box::new(p) as Box<dyn std::io::Read + Send>), state.clone());
            read(child.stderr.take().map(|p| Box::new(p) as Box<dyn std::io::Read + Send>), state.clone());
            let st = state.clone();
            std::thread::spawn(move || {
                let code = child.wait().ok().and_then(|s| s.code());
                // Its last lines, read after it ended, are in by now.
                std::thread::sleep(Duration::from_millis(60));
                if let Ok(mut s) = st.lock() {
                    s.exit = Some(code);
                    s.ended = Some(Instant::now());
                }
            });
        }
        Err(e) => {
            if let Ok(mut s) = state.lock() {
                s.lines.push(format!("Failed: {e}"));
                s.exit = Some(Some(127));
                s.ended = Some(Instant::now());
            }
        }
    }
    Run { cmd: cmd.to_string(), started: Instant::now(), state, pid, told: false }
}

#[derive(Default)]
pub struct BgTab {
    pub field: TextField,
    pub sel: Option<usize>,
}

/// When a timer comes: once after a while, once at a time of day, or
/// every so often.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum When {
    In(Duration),
    At(u32, u32),
    Every(Duration),
}

pub struct Timer {
    pub pane: PaneId,
    pub cmd: String,
    pub when: When,
    /// When it comes next, seconds since 1970.
    pub next: u64,
    /// How the last went, and when.
    pub last: Option<(bool, u64)>,
}

#[derive(Default)]
pub struct TimerTab {
    pub field: TextField,
    /// What the last try to set one said was wrong with it.
    pub error: Option<String>,
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// "10m", "90s", "2h", "1h30m" as a length of time.
fn length(s: &str) -> Option<Duration> {
    let mut total = 0u64;
    let mut num = String::new();
    for ch in s.chars() {
        if ch.is_ascii_digit() {
            num.push(ch);
        } else {
            let n: u64 = num.parse().ok()?;
            num.clear();
            total += n * match ch {
                's' => 1,
                'm' => 60,
                'h' => 3600,
                'd' => 86_400,
                _ => return None,
            };
        }
    }
    if !num.is_empty() {
        // A bare number: minutes.
        total += num.parse::<u64>().ok()? * 60;
    }
    (total > 0).then(|| Duration::from_secs(total))
}

/// What is typed to set a timer: its time, then its command. "10m make
/// test", "15:00 ./deploy.sh", "every 5m curl :8080/health".
pub(super) fn parse_timer(text: &str) -> Result<(When, String), String> {
    let text = text.trim();
    let (first, rest) = text.split_once(char::is_whitespace).ok_or("10m make test")?;
    let (when, cmd) = if first.eq_ignore_ascii_case("every") {
        let (n, cmd) = rest.trim().split_once(char::is_whitespace).ok_or("every 5m, then a command")?;
        (When::Every(length(n).ok_or("every 5m, then a command")?), cmd)
    } else if let Some((h, m)) = first.split_once(':') {
        let (h, m) = (h.parse::<u32>().map_err(|_| "15:00, then a command")?, m.parse::<u32>().map_err(|_| "15:00, then a command")?);
        if h > 23 || m > 59 {
            return Err("15:00, then a command".into());
        }
        (When::At(h, m), rest)
    } else {
        (When::In(length(first).ok_or("10m, 15:00 or every 5m, then a command")?), rest)
    };
    let cmd = cmd.trim();
    if cmd.is_empty() {
        return Err("…then a command".into());
    }
    Ok((when, cmd.to_string()))
}

/// When `when` comes next, after `from` (seconds since 1970).
fn next_of(when: When, from: u64) -> u64 {
    match when {
        When::In(d) | When::Every(d) => from + d.as_secs(),
        When::At(h, m) => {
            let secs = from as libc::time_t;
            let mut tm: libc::tm = unsafe { std::mem::zeroed() };
            unsafe { libc::localtime_r(&secs, &mut tm) };
            let today = from - (tm.tm_hour as u64 * 3600 + tm.tm_min as u64 * 60 + tm.tm_sec as u64);
            let at = today + h as u64 * 3600 + m as u64 * 60;
            if at > from {
                at
            } else {
                at + 86_400
            }
        }
    }
}

fn when_words(when: When) -> String {
    match when {
        When::In(d) => format!("in {}", commands::short_time(d)),
        When::At(h, m) => format!("at {h:02}:{m:02}"),
        When::Every(d) => format!("every {}", commands::short_time(d)),
    }
}

fn in_words(secs: u64) -> String {
    match secs {
        0..=59 => format!("{secs}s"),
        60..=3599 => format!("{}:{:02}", secs / 60, secs % 60),
        _ => format!("{}h {}m", secs / 3600, secs % 3600 / 60),
    }
}

/// The timers kept between windows: a line each, "pane\twhen\tnext\tcommand".
fn timers_path() -> std::path::PathBuf {
    crate::persist::state_dir().join("timers")
}

impl App {
    /// `cmd` run in the background for pane `id`, in its folder.
    pub(in crate::app) fn bg_start(&mut self, id: PaneId, cmd: &str) {
        let Some(p) = self.panes.get(&id) else { return };
        let cwd = p.pty.cwd().unwrap_or_else(crate::pty::home);
        let k = crate::mux::split_id(id).0;
        let host = if k == 0 { None } else { self.machines.get(k).and_then(|m| m.host.clone()) };
        let run = spawn(cmd, &cwd, host.as_deref());
        let runs = self.bg_runs.entry(id).or_default();
        runs.push(run);
        // A few kept: the oldest that ended go.
        while runs.len() > 30 {
            if let Some(i) = runs.iter().position(|r| !r.running()) {
                runs.remove(i);
            } else {
                break;
            }
        }
        let sel = runs.len() - 1;
        if let Some(v) = self.tools.get_mut(&id) {
            v.bg.sel = Some(sel);
        }
        self.tools_touch(id);
    }

    /// Once in a while (about_to_wait): runs that ended told, timers that
    /// came started. The time to look again, while anything runs.
    pub(in crate::app) fn bg_tick(&mut self) -> Option<Duration> {
        let mut ended: Vec<(PaneId, String, bool)> = Vec::new();
        let mut any_running = false;
        for (id, runs) in self.bg_runs.iter_mut() {
            for r in runs.iter_mut() {
                if r.running() {
                    any_running = true;
                } else if !r.told {
                    r.told = true;
                    ended.push((*id, r.cmd.clone(), r.ok() == Some(true)));
                }
            }
        }
        for (id, cmd, ok) in ended {
            let shown = self.tools.get(&id).is_some_and(|v| v.open && v.tab == Tab::Background) && self.tools_rects.contains_key(&id);
            if !shown {
                self.tools_news.insert(id);
                self.toast(if ok { "Done" } else { "Failed" }, &cmd, None, None);
                if let Some(p) = self.panes.get_mut(&id) {
                    p.full = true;
                }
            }
            self.tools_dirty = true;
            self.redraw();
        }
        // Timers that came.
        let now = now_secs();
        let due: Vec<usize> = self.timers.iter().enumerate().filter(|(_, t)| t.next <= now).map(|(i, _)| i).collect();
        let mut changed = !due.is_empty();
        for i in due.iter().rev() {
            let (pane, cmd, when) = (self.timers[*i].pane, self.timers[*i].cmd.clone(), self.timers[*i].when);
            if self.panes.contains_key(&pane) {
                self.bg_start(pane, &cmd);
            }
            match when {
                When::Every(_) => {
                    let t = &mut self.timers[*i];
                    t.next = next_of(when, now);
                }
                _ => {
                    self.timers.remove(*i);
                }
            }
        }
        // Timers for panes gone, gone.
        if !self.timers.is_empty() && !self.panes.is_empty() {
            let before = self.timers.len();
            self.timers.retain(|t| self.panes.contains_key(&t.pane));
            changed |= self.timers.len() != before;
        }
        if changed {
            self.save_timers();
            self.tools_dirty = true;
            self.redraw();
        }
        // Their countdowns move on in the panel: throttle redraws to the cadence
        // so opening the Background/Timers tab never spins at 100% CPU.
        let ticking = self.tools_rects.keys().any(|id| self.tools.get(id).is_some_and(|v| matches!(v.tab, Tab::Timers | Tab::Background)));
        if ticking && (any_running || !self.timers.is_empty()) {
            let cadence = Duration::from_millis(if any_running { 250 } else { 1000 });
            let now_i = Instant::now();
            match self.bg_draw_at {
                Some(last) if now_i.saturating_duration_since(last) < cadence => {
                    return Some(cadence.saturating_sub(now_i.saturating_duration_since(last)));
                }
                _ => {
                    self.bg_draw_at = Some(now_i);
                    self.tools_dirty = true;
                    self.redraw();
                    return Some(cadence);
                }
            }
        }
        self.bg_draw_at = None;
        any_running.then_some(Duration::from_millis(1000))
    }

    pub(super) fn draw_bg_tab(&mut self, id: PaneId, r: Rect, ink: Ink, hits: &mut Vec<(Rect, Hit)>) {
        let px = self.pxer();
        let pad = px(6.0);
        let fh = self.fonts.ui.height + px(8.0);
        let field = Rect { x: r.x + pad, y: r.y + pad, w: r.w - 2 * pad, h: fh };
        self.tools_field(id, field, "Command", ink, hits);
        let runs: Vec<(String, Option<bool>, String, bool)> = self
            .bg_runs
            .get(&id)
            .map(|rs| {
                rs.iter()
                    .map(|r| {
                        let right = if r.running() { jobrow::clock(r.took()) } else { format!("{} · {}", commands::short_time(r.took()), crate::app::histpop::started(r.started.elapsed())) };
                        (r.cmd.clone(), r.ok(), right, r.running())
                    })
                    .collect()
            })
            .unwrap_or_default();
        let sel = self.tools.get(&id).and_then(|v| v.bg.sel).filter(|s| *s < runs.len());
        let mut y = field.y + fh + px(8.0);
        let small = self.fonts.ui.height;
        if runs.is_empty() {
            self.canvas.text(&mut self.fonts.ui, "Nothing running", (field.x + px(2.0)) as f32, y + px(4.0), ink.faint, r);
            return;
        }
        // The runs, newest last; at most half the tab, the picked one's
        // output under them.
        let rh = row_h(self);
        let room = ((r.y + r.h - y) / 2 / rh).max(2) as usize;
        let from = runs.len().saturating_sub(room);
        let mono = self.fonts.mono.height;
        let iw = px(12.0);
        for (k, (cmd, ok, right, running)) in runs.iter().enumerate().skip(from) {
            let rr = Rect { x: r.x + px(6.0), y, w: r.w - px(12.0), h: rh };
            self.tools_row_ground(rr, sel == Some(k) || self.tools_lit(id, Hit::Row(k)), ink);
            let mark = Rect { x: rr.x + px(8.0), y: y + (rh - iw) / 2, w: iw, h: iw };
            match (running, ok) {
                (true, _) => self.canvas.icon_in(icons::PLAY, mark, iw, ink.bgrun),
                (_, Some(true)) => self.canvas.icon_in(icons::CHECK, mark, iw, mix(ink.dim, ink.ok, 210)),
                _ => self.canvas.icon_in(icons::CLOSE, mark, iw, mix(ink.dim, ink.bad, 220)),
            }
            let rw = self.fonts.ui.width(right);
            self.canvas.text(&mut self.fonts.ui, right, (rr.x + rr.w - px(8.0) - rw) as f32, y + (rh - small) / 2, ink.faint, rr);
            let tx = mark.x + iw + px(10.0);
            self.canvas.text_fit(&mut self.fonts.mono, cmd, tx, y + (rh - mono) / 2, rr.x + rr.w - px(16.0) - rw - tx, ink.text, rr);
            hits.push((rr, Hit::Row(k)));
            y += rh;
        }
        // The picked one: its output, its buttons.
        let Some(k) = sel.or(Some(runs.len() - 1)) else { return };
        let lines = self.bg_runs.get(&id).and_then(|rs| rs.get(k)).map(|r| r.lines()).unwrap_or_default();
        let running = runs[k].3;
        let bh = small + px(12.0);
        let out = Rect { x: r.x + pad, y: y + px(8.0), w: r.w - 2 * pad, h: (r.y + r.h - pad - bh - px(8.0)) - (y + px(8.0)) };
        if out.h > mono * 2 {
            self.canvas.round_fill(out, px(6.0), ink.field, 255);
            let lh = mono + px(3.0);
            let fit = ((out.h - px(12.0)) / lh).max(1) as usize;
            let shown: Vec<&String> = lines.iter().rev().take(fit).collect();
            let mut ly = out.y + px(6.0);
            for l in shown.iter().rev() {
                let color = if find::is_error(l) { mix(ink.dim, ink.bad, 180) } else { ink.dim };
                self.canvas.text_fit(&mut self.fonts.mono, l, out.x + px(8.0), ly, out.w - px(16.0), color, out);
                ly += lh;
            }
            if lines.is_empty() {
                self.canvas.text(&mut self.fonts.ui, if running { "No output yet" } else { "No output" }, (out.x + px(8.0)) as f32, out.y + px(8.0), ink.faint, out);
            }
        }
        // Open as a pane · Stop (running) or Again.
        let mut bx = r.x + pad;
        let by = r.y + r.h - pad - bh;
        for (a, label) in [(0u8, "Open in pane"), (if running { 1 } else { 2 }, if running { "Stop" } else { "Rerun" })] {
            let bw = self.fonts.ui.width(label) + px(20.0);
            let b = Rect { x: bx, y: by, w: bw, h: bh };
            let on = self.tools_lit(id, Hit::Act(k, a));
            let fill = if a == 1 { mix(ink.body, ink.bad, if on { 70 } else { 40 }) } else if on { ink.lit_row } else { ink.field };
            self.canvas.round_fill(b, px(6.0), fill, 255);
            self.canvas.text(&mut self.fonts.ui, label, (b.x + px(10.0)) as f32, b.y + (bh - small) / 2, ink.text, b);
            hits.push((b, Hit::Act(k, a)));
            bx += bw + px(6.0);
        }
    }

    pub(super) fn bg_tab_click(&mut self, id: PaneId, h: Hit) {
        match h {
            Hit::Row(k) => {
                if let Some(v) = self.tools.get_mut(&id) {
                    v.bg.sel = Some(k);
                }
            }
            Hit::Act(k, a) => {
                let Some(cmd) = self.bg_runs.get(&id).and_then(|rs| rs.get(k)).map(|r| r.cmd.clone()) else { return };
                match a {
                    0 => {
                        // A pane below of its own, the command typed in it.
                        self.set_focus(id);
                        let cwd = self.panes.get(&id).and_then(|p| p.pty.cwd()).unwrap_or_else(crate::pty::home);
                        self.split_with(Dir::Down, Start { cmd: String::new(), cwd, pane: None, host: None, key: None });
                        if let Some(p) = self.focused().and_then(|f| self.panes.get(&f)) {
                            p.pty.write(format!("{cmd}\r").as_bytes());
                        }
                    }
                    1 => {
                        if let Some(r) = self.bg_runs.get(&id).and_then(|rs| rs.get(k)) {
                            r.stop();
                        }
                    }
                    _ => self.bg_start(id, &cmd),
                }
            }
            _ => {}
        }
    }

    pub(super) fn bg_tab_key(&mut self, id: PaneId, code: KeyCode) -> bool {
        if !matches!(code, KeyCode::Enter | KeyCode::NumpadEnter) {
            return false;
        }
        let Some(v) = self.tools.get_mut(&id) else { return false };
        let cmd = v.bg.field.string().trim().to_string();
        if cmd.is_empty() {
            return true;
        }
        v.bg.field = TextField::default();
        self.bg_start(id, &cmd);
        true
    }

    pub(super) fn draw_timers_tab(&mut self, id: PaneId, r: Rect, ink: Ink, hits: &mut Vec<(Rect, Hit)>) {
        let px = self.pxer();
        let pad = px(6.0);
        let fh = self.fonts.ui.height + px(8.0);
        let field = Rect { x: r.x + pad, y: r.y + pad, w: r.w - 2 * pad, h: fh };
        self.tools_field(id, field, "10m make test · 15:00 ./deploy · every 5m curl …", ink, hits);
        let small = self.fonts.ui.height;
        let mut y = field.y + fh + px(6.0);
        if let Some(e) = self.tools.get(&id).and_then(|v| v.timers.error.clone()) {
            self.canvas.text_fit(&mut self.fonts.ui, &e, field.x + px(2.0), y, field.w, mix(ink.dim, ink.bad, 180), r);
            y += small + px(6.0);
        } else {
            y += px(2.0);
        }
        let now = now_secs();
        let mine: Vec<(usize, String, When, u64, Option<(bool, u64)>)> = self.timers.iter().enumerate().filter(|(_, t)| t.pane == id).map(|(i, t)| (i, t.cmd.clone(), t.when, t.next, t.last)).collect();
        if mine.is_empty() {
            self.canvas.text(&mut self.fonts.ui, "No timers", (field.x + px(2.0)) as f32, y + px(4.0), ink.faint, r);
            return;
        }
        let rh = row_h(self);
        let mono = self.fonts.mono.height;
        let iw = px(14.0);
        for (k, (_, cmd, when, next, _)) in mine.iter().enumerate() {
            if y + rh * 2 > r.y + r.h {
                break;
            }
            let rr = Rect { x: r.x + px(6.0), y, w: r.w - px(12.0), h: rh + small + px(4.0) };
            self.tools_row_ground(rr, self.tools_lit(id, Hit::Row(k)), ink);
            let mark = Rect { x: rr.x + px(8.0), y: y + (rh - iw) / 2, w: iw, h: iw };
            if matches!(when, When::Every(_)) {
                self.canvas.icon_in(icons::RESTART, mark, iw, ink.dim);
            } else {
                self.draw_clock(mark, ink.dim);
            }
            let words = when_words(*when);
            let rw = self.fonts.ui.width(&words);
            // Its × at the right, under the pointer.
            let xr = Rect { x: rr.x + rr.w - px(28.0), y: y + (rh - px(24.0)) / 2, w: px(24.0), h: px(24.0) };
            let room_right = if self.tools_lit(id, Hit::Row(k)) || self.tools_lit(id, Hit::Act(k, 0)) {
                self.canvas.icon_in(icons::CLOSE, xr, px(12.0), if self.tools_lit(id, Hit::Act(k, 0)) { ink.text } else { ink.dim });
                px(30.0)
            } else {
                0
            };
            self.canvas.text(&mut self.fonts.ui, &words, (rr.x + rr.w - px(8.0) - room_right - rw) as f32, y + (rh - small) / 2, ink.faint, rr);
            let tx = mark.x + iw + px(10.0);
            self.canvas.text_fit(&mut self.fonts.mono, cmd, tx, y + (rh - mono) / 2, rr.x + rr.w - px(16.0) - rw - room_right - tx, ink.text, rr);
            let sub = format!("next in {}", in_words(next.saturating_sub(now)));
            self.canvas.text(&mut self.fonts.ui, &sub, tx as f32, y + rh - px(4.0), ink.faint, rr);
            hits.push((rr, Hit::Row(k)));
            hits.push((xr, Hit::Act(k, 0)));
            y += rr.h + px(2.0);
        }
    }

    pub(super) fn timers_tab_click(&mut self, id: PaneId, h: Hit) {
        if let Hit::Act(k, 0) = h {
            let idx: Vec<usize> = self.timers.iter().enumerate().filter(|(_, t)| t.pane == id).map(|(i, _)| i).collect();
            if let Some(i) = idx.get(k) {
                self.timers.remove(*i);
                self.save_timers();
            }
        }
    }

    pub(super) fn timers_tab_key(&mut self, id: PaneId, code: KeyCode) -> bool {
        if !matches!(code, KeyCode::Enter | KeyCode::NumpadEnter) {
            return false;
        }
        let Some(v) = self.tools.get_mut(&id) else { return false };
        match parse_timer(&v.timers.field.string()) {
            Ok((when, cmd)) => {
                v.timers.field = TextField::default();
                v.timers.error = None;
                let next = next_of(when, now_secs());
                self.timers.push(Timer { pane: id, cmd, when, next, last: None });
                self.save_timers();
            }
            Err(e) => v.timers.error = Some(e),
        }
        true
    }

    pub(in crate::app) fn save_timers(&self) {
        let text: String = self
            .timers
            .iter()
            .map(|t| {
                let when = match t.when {
                    When::In(d) => format!("in{}", d.as_secs()),
                    When::At(h, m) => format!("at{h}:{m}"),
                    When::Every(d) => format!("every{}", d.as_secs()),
                };
                format!("{}\t{when}\t{}\t{}\n", crate::mux::base_id(t.pane), t.next, t.cmd.replace(['\t', '\n'], " "))
            })
            .collect();
        let _ = std::fs::create_dir_all(crate::persist::state_dir());
        let _ = std::fs::write(timers_path(), text);
    }

    /// The timers this window left, for its panes (by their terminals).
    pub(in crate::app) fn load_timers(&mut self) {
        let Ok(text) = std::fs::read_to_string(timers_path()) else { return };
        for line in text.lines() {
            let f: Vec<&str> = line.splitn(4, '\t').collect();
            let [pane, when, next, cmd] = f[..] else { continue };
            let (Ok(base), Ok(next)) = (pane.parse::<u64>(), next.parse::<u64>()) else { continue };
            let when = if let Some(s) = when.strip_prefix("every") {
                When::Every(Duration::from_secs(s.parse().unwrap_or(300)))
            } else if let Some(s) = when.strip_prefix("in") {
                When::In(Duration::from_secs(s.parse().unwrap_or(60)))
            } else if let Some((h, m)) = when.strip_prefix("at").and_then(|s| s.split_once(':')) {
                When::At(h.parse().unwrap_or(0), m.parse().unwrap_or(0))
            } else {
                continue;
            };
            let Some(id) = self.panes.keys().copied().find(|p| crate::mux::base_id(*p) == base) else { continue };
            if !self.timers.iter().any(|t| t.pane == id && t.cmd == cmd) {
                self.timers.push(Timer { pane: id, cmd: cmd.to_string(), when, next, last: None });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_timer_is_its_time_then_its_command() {
        assert_eq!(parse_timer("10m make test").unwrap(), (When::In(Duration::from_secs(600)), "make test".into()));
        assert_eq!(parse_timer("15:00 ./deploy.sh staging").unwrap(), (When::At(15, 0), "./deploy.sh staging".into()));
        assert_eq!(parse_timer("every 5m curl :8080/health").unwrap(), (When::Every(Duration::from_secs(300)), "curl :8080/health".into()));
        assert_eq!(parse_timer("1h30m ls").unwrap().0, When::In(Duration::from_secs(5400)));
        assert!(parse_timer("soon ls").is_err());
        assert!(parse_timer("25:00 ls").is_err());
        assert!(parse_timer("10m").is_err());
    }

    #[test]
    fn at_a_time_is_today_or_else_tomorrow() {
        let now = super::now_secs();
        let n = next_of(When::At(0, 0), now);
        assert!(n > now && n <= now + 86_400);
    }
}
