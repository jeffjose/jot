//! Tools' Clipboard (PC07): the clipboard history (clips.rs) in a pane's
//! Tools, with all it had as a window of its own (Ctrl Shift H opens it
//! here now): what was copied in this pane, its workspace, or everywhere;
//! searched; grouped by date, session or kind (Tab); Saved sets and Pinned
//! first. Picked as a file manager's: a click picks one, Ctrl (or its box)
//! adds, Shift takes a range, a double click copies. The one picked shown
//! under the list: its text, a colour, or a picture or a video. Its bar:
//! Copy (Enter), Paste (Shift Enter), Pin, Save as set (Ctrl S), Delete
//! (Del; Ctrl Z back), and how several are joined.

use super::*;
use crate::app::clips::{self, Group, Item, Join};

#[derive(Default)]
pub struct ClipTab {
    pub scope: Scope,
    /// How many rows the list showed, last drawn (to keep one in view).
    pub fits: usize,
}

/// What kind of thing a clip is, as its row's mark.
fn mark_of(kind: &str) -> char {
    match kind {
        "Links" => icons::OPEN,
        "Paths" => icons::FOLDER,
        _ => icons::COPY,
    }
}

impl App {
    /// The history's scope set from pane `id`'s tab.
    fn clip_scope_set(&mut self, id: PaneId) {
        self.clip_use(id);
        // (jot's panel has all of it.)
        let scope = if id == PANEL { Scope::All } else { self.tools.get(&id).map(|v| v.clip.scope).unwrap_or_default() };
        let n = match scope {
            Scope::Pane => 0,
            Scope::Workspace => 1,
            Scope::All => 2,
        };
        let pane = crate::mux::base_id(id);
        let ws = self.workspaces.iter().find(|w| w.root.contains(id)).map_or(0, |w| w.id);
        self.clip_panel_ensure();
        if let Some(p) = self.clips_panel.as_mut() {
            if p.scope != (n, pane, ws) {
                p.scope = (n, pane, ws);
                self.clip_pick_first();
            }
        }
    }

    /// The row `row` kept in view (keys moving through the list).
    pub(in crate::app) fn clip_tab_scroll_to(&mut self, row: usize) {
        let Some(id) = self.tools_focus else { return };
        let Some(v) = self.tools.get_mut(&id) else { return };
        let i = Tab::Clipboard.index();
        let fits = v.clip.fits.max(1);
        if row < v.scroll[i] {
            v.scroll[i] = row;
        } else if row >= v.scroll[i] + fits {
            v.scroll[i] = row + 1 - fits;
        }
    }

    pub(super) fn draw_clip_tab(&mut self, id: PaneId, r: Rect, ink: Ink, hits: &mut Vec<(Rect, Hit)>) {
        let px = self.pxer();
        self.clip_scope_set(id);
        let pad = px(6.0);
        let (uh, sh, mh) = (self.fonts.ui.height, self.fonts.small.height, self.fonts.mono.height);
        // (jot's panel has all of it.)
        let scope = if id == PANEL { Scope::All } else { self.tools.get(&id).map(|v| v.clip.scope).unwrap_or_default() };
        let chosen = match scope {
            Scope::Pane => 0,
            Scope::Workspace => 1,
            Scope::All => 2,
        };
        // The search the panel's width; inside it at the right, which clips
        // (This pane, Workspace, All) and how they are grouped, each a menu.
        let Some(panel) = self.clips_panel.as_ref() else { return };
        let (group, join, field, naming, picked_n, cur) = (panel.group, panel.join, panel.field.clone(), panel.naming.clone(), panel.picked.len(), panel.cur);
        let fh = uh + px(8.0);
        let sf = Rect { x: r.x + pad, y: r.y + pad, w: r.w - 2 * pad, h: fh };
        let scope_l = ["This pane", "Workspace", "All"][chosen];
        let mut chips = vec![(Hit::Choice(0), scope_l.to_string()), (Hit::Group, group.name().to_string())];
        if id == PANEL {
            chips.remove(0);
        }
        let tb = fh - px(6.0);
        let widths: Vec<i32> = chips.iter().map(|(_, l)| self.fonts.ui.width(l) + px(26.0)).collect();
        let reserve = widths.iter().sum::<i32>() + px(2.0) * chips.len() as i32 + px(4.0);
        let typing = self.tools_focus == Some(id);
        self.canvas.round_fill(sf, px(6.0), ink.field, 255);
        self.canvas.ring(sf, px(6.0), 1, if typing { ink.faint } else { ink.edge });
        let tx = sf.x + px(10.0);
        let xs = px(20.0);
        let clear = Rect { x: sf.x + sf.w - reserve - px(5.0) - xs, y: sf.y + (sf.h - xs) / 2, w: xs, h: xs };
        let fclip = Rect { x: tx, y: sf.y, w: clear.x - tx - px(4.0), h: sf.h };
        if field.string().is_empty() {
            self.canvas.text(&mut self.fonts.ui, "Search", tx as f32, sf.y + (sf.h - uh) / 2, ink.faint, fclip);
        }
        if !field.string().is_empty() || typing {
            field.draw(&mut self.canvas, &mut self.fonts.ui, tx, sf.y + (sf.h - uh) / 2, ink.text, mix(ink.accent, ink.body, 140), typing, fclip);
        }
        hits.push((sf, Hit::Field));
        if !field.string().is_empty() {
            if self.tools_lit(id, Hit::Clear) {
                self.canvas.round_fill(clear, px(4.0), ink.lit_row, 255);
            }
            self.canvas.icon_in(icons::CLOSE, clear, px(12.0), ink.dim);
            hits.push((clear, Hit::Clear));
        }
        let mut cx = sf.x + sf.w - reserve + px(2.0);
        for ((hit, label), w) in chips.iter().zip(&widths) {
            let b = Rect { x: cx, y: sf.y + (fh - tb) / 2, w: *w, h: tb };
            let lit = self.tools_lit(id, *hit);
            if lit {
                self.canvas.round_fill(b, px(4.0), mix(ink.field, ink.text, 18), 255);
            }
            self.canvas.text(&mut self.fonts.ui, label, (b.x + px(8.0)) as f32, b.y + (tb - uh) / 2, if lit { ink.text } else { ink.dim }, b);
            self.canvas.icon_in(icons::CHEVRON_DOWN, Rect { x: b.x + b.w - px(18.0), y: b.y, w: px(12.0), h: tb }, px(10.0), ink.dim);
            hits.push((b, *hit));
            cx += w + px(2.0);
        }
        let items = self.clip_items();
        let shown = self.clip_shown(&items);
        let picked_texts = self.clip_picked();
        let top_y = sf.y + fh + px(6.0);
        // The bar at the foot, and the one picked shown over it.
        let bh = px(26.0);
        let bar = Rect { x: r.x + pad, y: r.y + r.h - pad - bh, w: r.w - 2 * pad, h: bh };
        let something = shown.is_some() || picked_n >= 2;
        let avail = bar.y - px(6.0) - top_y;
        let pv_h = if something { (avail * 42 / 100).clamp(px(90.0), px(240.0)).min(avail / 2) } else { 0 };
        let pv = Rect { x: r.x + pad, y: bar.y - px(6.0) - pv_h, w: r.w - 2 * pad, h: pv_h };
        let list = Rect { x: r.x, y: top_y, w: r.w, h: (if something { pv.y - px(6.0) } else { bar.y - px(6.0) }) - top_y };
        // The list: heads, Saved sets, clips.
        let (rh, hh) = (super::row_h(self), sh + px(8.0));
        let store_empty = self.clips.as_ref().is_none_or(|s| s.clips.is_empty() && s.sets.is_empty());
        if items.is_empty() {
            let msg = if store_empty || field.string().is_empty() { "Nothing copied" } else { "Nothing found" };
            self.canvas.text(&mut self.fonts.ui, msg, (r.x + pad + px(2.0)) as f32, list.y + px(4.0), ink.faint, r);
        }
        let i_tab = Tab::Clipboard.index();
        let top = self.tools.get(&id).map_or(0, |v| v.scroll[i_tab]).min(items.len().saturating_sub(1));
        let small_pic = (px(32.0).max(1) as u32, px(32.0).max(1) as u32);
        let mut y = list.y;
        let mut fits = 0;
        let now = clips::now_secs();
        for (k, it) in items.iter().enumerate().skip(top) {
            let h = if matches!(it, Item::Head(..)) { hh } else { rh };
            if y + h > list.y + list.h {
                break;
            }
            fits += 1;
            let rr = Rect { x: r.x + px(6.0), y, w: r.w - px(12.0), h };
            match it {
                Item::Head(name, n) => {
                    let end = self.canvas.text(&mut self.fonts.small, name, (rr.x + px(8.0)) as f32, y + h - sh - px(3.0), ink.dim, rr);
                    self.canvas.text(&mut self.fonts.small, &n.to_string(), (end + px(6.0)) as f32, y + h - sh - px(3.0), ink.faint, rr);
                }
                Item::Set(si) => {
                    let Some(set) = self.clips.as_ref().and_then(|s| s.sets.get(*si)).cloned() else { continue };
                    let on = cur == Some(k) && picked_n == 0;
                    self.tools_row_ground(rr, on || self.tools_lit(id, Hit::Row(k)), ink);
                    let iw = px(13.0);
                    self.canvas.icon_in(icons::LAYERS, Rect { x: rr.x + px(30.0), y: y + (h - iw) / 2, w: iw, h: iw }, iw, ink.dim);
                    let count = format!("{} items", set.items.len());
                    let cw = self.fonts.ui.width(&count);
                    self.canvas.text(&mut self.fonts.ui, &count, (rr.x + rr.w - px(8.0) - cw) as f32, y + (h - uh) / 2, ink.faint, rr);
                    let nx = rr.x + px(30.0) + iw + px(10.0);
                    self.canvas.text_fit(&mut self.fonts.ui, &set.name, nx, y + (h - uh) / 2, rr.x + rr.w - px(16.0) - cw - nx, ink.text, rr);
                    hits.push((rr, Hit::Row(k)));
                }
                Item::Clip(ci) => {
                    let Some(c) = self.clips.as_ref().and_then(|s| s.clips.get(*ci)).cloned() else { continue };
                    let picked = picked_texts.contains(&c.text);
                    let lit = self.tools_lit(id, Hit::Row(k)) || self.tools_lit(id, Hit::Act(k, 0));
                    if picked {
                        self.canvas.round_fill(rr, px(6.0), mix(ink.lit_row, ink.text, 14), 255);
                    } else {
                        self.tools_row_ground(rr, lit, ink);
                    }
                    // Its box: picked, or with the pointer on the row, or
                    // while several are.
                    let bx = Rect { x: rr.x + px(8.0), y: y + (h - px(14.0)) / 2, w: px(14.0), h: px(14.0) };
                    if picked && picked_n >= 2 {
                        self.canvas.round_fill(bx, px(3.5), ink.text, 255);
                        self.canvas.icon_in(icons::CHECK, bx, px(11.0), ink.body);
                    } else if lit || picked_n >= 2 {
                        self.canvas.ring(bx, px(3.5), 1, ink.faint);
                    }
                    hits.push((Rect { x: rr.x, y, w: px(28.0), h }, Hit::Act(k, 0)));
                    // Its mark: a picture's own, small; a colour's swatch; else what it is.
                    let iw = px(16.0);
                    let mark = Rect { x: rr.x + px(30.0), y: y + (h - iw) / 2, w: iw, h: iw };
                    let (kind, colour) = clips::kind_of(&c.text);
                    let mut drawn = false;
                    if let Some((p, _)) = self.clip_media(&c.text) {
                        self.card_ask(&p, small_pic);
                        if let Some(super::super::card::Thumb::Ready(t)) = self.card_thumbs.get(&(p.clone(), small_pic)).cloned() {
                            let side = iw;
                            let k2 = (side as f32 / t.w.max(1) as f32).min(side as f32 / t.h.max(1) as f32);
                            let d = Rect { x: mark.x, y: mark.y, w: ((t.w as f32 * k2) as i32).max(1), h: ((t.h as f32 * k2) as i32).max(1) };
                            self.canvas.picture(&t.px, t.w, (0, 0, t.w, t.h), d, rr);
                            drawn = true;
                        }
                    }
                    if !drawn {
                        match colour {
                            Some(col) => self.canvas.round_fill(Rect { x: mark.x + px(2.0), y: mark.y + px(2.0), w: iw - px(4.0), h: iw - px(4.0) }, px(3.0), col, 255),
                            None => self.canvas.icon_in(mark_of(kind), mark, px(13.0), ink.dim),
                        }
                    }
                    let mut right = rr.x + rr.w - px(8.0);
                    if c.pinned {
                        let pr = Rect { x: right - px(14.0), y: y + (h - px(14.0)) / 2, w: px(14.0), h: px(14.0) };
                        self.canvas.icon_in(icons::PIN, pr, px(12.0), ink.dim);
                        right = pr.x - px(6.0);
                    }
                    let when = clips::ago(c.at, now);
                    let ww = self.fonts.ui.width(&when);
                    self.canvas.text(&mut self.fonts.ui, &when, (right - ww) as f32, y + (h - uh) / 2, ink.faint, rr);
                    let first = c.text.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim().to_string();
                    let tx = mark.x + iw + px(10.0);
                    self.canvas.text_fit(&mut self.fonts.mono, &first, tx, y + (h - mh) / 2, right - px(10.0) - ww - tx, ink.text, rr);
                    hits.insert(0, (rr, Hit::Row(k)));
                }
            }
            y += h;
        }
        if let Some(v) = self.tools.get_mut(&id) {
            v.clip.fits = fits.max(1);
        }
        // The one picked (or the set, or several), shown.
        if something {
            self.draw_clip_preview(pv, ink, &shown, &picked_texts, join);
        }
        // The bar: Copy, Paste, Pin, Save as set, Delete; how several are
        // joined. Naming a set: its name typed here instead.
        if let Some(f) = naming {
            self.canvas.round_fill(bar, px(6.0), ink.field, 255);
            self.canvas.ring(bar, px(6.0), 1, ink.faint);
            let nx = bar.x + px(10.0);
            if f.string().is_empty() {
                self.canvas.text(&mut self.fonts.ui, "Name the set", nx as f32, bar.y + (bh - uh) / 2, ink.faint, bar);
            }
            f.draw(&mut self.canvas, &mut self.fonts.ui, nx, bar.y + (bh - uh) / 2, ink.text, mix(ink.accent, ink.body, 140), true, bar);
            return;
        }
        if !something {
            return;
        }
        let n = picked_texts.len();
        let copy = if n >= 2 { format!("Copy {n}") } else { "Copy".to_string() };
        let mut x = bar.x;
        for (a, label, primary) in [(0u8, copy.as_str(), true), (1u8, "Paste", false)] {
            let w = self.fonts.ui.width(label) + px(22.0);
            let b = Rect { x, y: bar.y, w, h: bh };
            let on = self.tools_lit(id, Hit::Bar(a));
            let fill = if primary { mix(ink.body, ink.text, if on { 52 } else { 38 }) } else { mix(ink.body, ink.text, if on { 26 } else { 14 }) };
            self.canvas.round_fill(b, px(6.0), fill, 255);
            let lw = self.fonts.ui.width(label);
            self.canvas.text(&mut self.fonts.ui, label, (b.x + (w - lw) / 2) as f32, b.y + (bh - uh) / 2, ink.text, b);
            hits.push((b, Hit::Bar(a)));
            x += w + px(6.0);
        }
        // Pin, Save as set, Delete: their icons (named on hover).
        let any = n >= 1;
        for (a, icon) in [(2u8, icons::PIN), (3u8, icons::LAYERS), (4u8, icons::TRASH)] {
            if !any {
                break;
            }
            let b = Rect { x, y: bar.y, w: bh, h: bh };
            if self.tools_lit(id, Hit::Bar(a)) {
                self.canvas.round_fill(b, px(6.0), ink.lit_row, 255);
            }
            self.canvas.icon_in(icon, b, px(14.0), ink.dim);
            hits.push((b, Hit::Bar(a)));
            x += bh + px(2.0);
        }
        // Join: for several, or a clip of many lines.
        let multi = n >= 2 || matches!(&shown, Some(Item::Clip(ci)) if self.clips.as_ref().is_some_and(|s| s.clips.get(*ci).is_some_and(|c| c.text.contains('\n'))));
        if multi {
            let label = if n < 2 && join == Join::Lines { "As is" } else { join.name() };
            let w = self.fonts.ui.width(label) + px(30.0);
            let b = Rect { x: bar.x + bar.w - w, y: bar.y, w, h: bh };
            if b.x > x + px(6.0) {
                if self.tools_lit(id, Hit::Bar(5)) {
                    self.canvas.round_fill(b, px(6.0), ink.lit_row, 255);
                }
                self.canvas.text(&mut self.fonts.ui, label, (b.x + px(9.0)) as f32, b.y + (bh - uh) / 2, ink.dim, b);
                self.canvas.icon_in(icons::CHEVRON_DOWN, Rect { x: b.x + b.w - px(20.0), y: b.y, w: px(14.0), h: bh }, px(11.0), ink.dim);
                hits.push((b, Hit::Bar(5)));
            }
        }
    }

    /// The preview: a title and what it is, then its text (the first lines,
    /// numbered when there are several), a colour's swatch, or a picture
    /// or a video's first frame.
    fn draw_clip_preview(&mut self, pv: Rect, ink: Ink, shown: &Option<Item>, picked: &[String], join: Join) {
        let px = self.pxer();
        let (uh, sh, mh) = (self.fonts.ui.height, self.fonts.small.height, self.fonts.mono.height);
        let Some(store) = self.clips.as_ref() else { return };
        let several = picked.len() >= 2;
        let clip = match shown {
            Some(Item::Clip(ci)) if !several => store.clips.get(*ci).cloned(),
            _ => None,
        };
        let now = clips::now_secs();
        let (title, sub, body): (String, String, Vec<String>) = if several {
            (format!("{} picked", picked.len()), String::new(), join.join(picked).lines().map(String::from).collect())
        } else if let Some(Item::Set(si)) = shown {
            let set = &store.sets[*si];
            (set.name.clone(), format!("{} items", set.items.len()), set.join.join(&set.items).lines().map(String::from).collect())
        } else if let Some(c) = &clip {
            let lines: Vec<String> = if c.text.contains('\n') && join != Join::Lines {
                let parts: Vec<String> = c.text.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect();
                join.join(&parts).lines().map(String::from).collect()
            } else {
                c.text.lines().map(String::from).collect()
            };
            let mut said = Vec::new();
            let n = c.text.lines().count();
            if n > 1 {
                said.push(format!("{n} lines"));
            }
            if !c.from.is_empty() {
                said.push(c.from.clone());
            }
            said.push(clips::ago(c.at, now));
            let kind = match clips::kind_of(&c.text).0 {
                "Links" => "Link",
                "Paths" => "Path",
                "Hashes" => "Hash",
                "Colours" => "Colour",
                "Sizes and times" => "Size or time",
                _ => "Text",
            };
            (kind.to_string(), said.join(" · "), lines)
        } else {
            return;
        };
        let colour = clip.as_ref().and_then(|c| clips::kind_of(&c.text).1);
        let media = clip.as_ref().and_then(|c| self.clip_media(&c.text));
        let mut title = title;
        let mut sub = sub;
        let big = (px(720.0).max(1) as u32, px(480.0).max(1) as u32);
        let mut pic = None;
        if let Some((p, m)) = &media {
            self.card_ask(p, big);
            self.card_info(p);
            let meta = self.card_infos.get(p).cloned().unwrap_or_default();
            title = if *m == super::super::card::Media::Video { "Video" } else { "Picture" }.to_string();
            let mut said = clips::short_meta(&meta);
            said.push(sub);
            sub = said.join(" · ");
            if let Some(super::super::card::Thumb::Ready(t)) = self.card_thumbs.get(&(p.clone(), big)).cloned() {
                pic = Some((t, *m, meta));
            }
        }
        let end = self.canvas.text(&mut self.fonts.ui, &title, pv.x as f32, pv.y, ink.text, pv);
        self.canvas.text_fit(&mut self.fonts.small, &sub, end + px(10.0), pv.y + (uh - sh) / 2, (pv.x + pv.w - end - px(10.0)).max(0), ink.faint, pv);
        let mut well = Rect { x: pv.x, y: pv.y + uh + px(8.0), w: pv.w, h: pv.h - uh - px(8.0) };
        self.canvas.round_fill(well, px(8.0), self.cur_theme.bg, 255);
        if let Some((t, m, meta)) = pic {
            let inner = Rect { x: well.x + px(8.0), y: well.y + px(8.0), w: well.w - px(16.0), h: well.h - px(16.0) };
            let k = (inner.w as f32 / t.w.max(1) as f32).min(inner.h as f32 / t.h.max(1) as f32);
            let (dw, dh) = ((t.w as f32 * k) as i32, (t.h as f32 * k) as i32);
            let d = Rect { x: inner.x + (inner.w - dw) / 2, y: inner.y + (inner.h - dh) / 2, w: dw.max(1), h: dh.max(1) };
            self.canvas.picture(&t.px, t.w, (0, 0, t.w, t.h), d, well);
            if m == super::super::card::Media::Video {
                let pr = px(18.0);
                let disc = Rect { x: d.x + d.w / 2 - pr, y: d.y + d.h / 2 - pr, w: 2 * pr, h: 2 * pr };
                self.canvas.round_fill(disc, pr, 0x000000, 115);
                self.canvas.icon_in(icons::PLAY, disc, px(14.0), 0xFFFFFF);
                if let Some(len) = super::super::card::length_in(&meta) {
                    let bw = self.fonts.small.width(len) + px(12.0);
                    let badge = Rect { x: d.x + d.w - bw - px(6.0), y: d.y + d.h - px(24.0), w: bw, h: px(18.0) };
                    self.canvas.round_fill(badge, px(4.0), 0x000000, 150);
                    self.canvas.text(&mut self.fonts.small, len, (badge.x + px(6.0)) as f32, badge.y + (badge.h - sh) / 2, 0xF2F2F3, well);
                }
            }
            return;
        }
        if let Some(col) = colour {
            let sw = Rect { x: well.x, y: well.y, w: well.w, h: px(48.0).min(well.h / 2) };
            self.canvas.round_fill(sw, px(8.0), col, 255);
            well = Rect { y: sw.y + sw.h + px(6.0), h: well.h - sw.h - px(6.0), ..well };
        }
        // Its lines, numbered when there are several, the rest said.
        let row_h = mh + px(3.0);
        let fits = ((well.h - px(12.0)) / row_h).max(0) as usize;
        let numbered = body.len() > 1;
        let numw = self.fonts.mono.width("000");
        let lx = if numbered { well.x + px(8.0) + numw + px(10.0) } else { well.x + px(10.0) };
        let mut ly = well.y + px(6.0);
        let room = if body.len() > fits { fits.saturating_sub(1) } else { fits };
        for (i, line) in body.iter().enumerate().take(room) {
            if numbered {
                let num = (i + 1).to_string();
                let nw = self.fonts.mono.width(&num);
                self.canvas.text(&mut self.fonts.mono, &num, (well.x + px(8.0) + numw - nw) as f32, ly, ink.faint, well);
            }
            self.canvas.text_fit(&mut self.fonts.mono, line, lx, ly, (well.x + well.w - px(8.0) - lx).max(0), ink.text, well);
            ly += row_h;
        }
        if body.len() > room && room > 0 {
            let more = format!("{} more lines", body.len() - room);
            self.canvas.text(&mut self.fonts.small, &more, lx as f32, ly + (mh - sh) / 2, ink.faint, well);
        }
    }

    pub(super) fn clip_tab_click(&mut self, id: PaneId, h: Hit) {
        self.clip_use(id);
        self.clips_used = id;
        let (ctrl, shift) = (self.mods.control_key(), self.mods.shift_key());
        match h {
            Hit::Choice(_) => {
                // Which clips: a menu, the one shown ticked.
                let now = self.tools.get(&id).map(|v| v.clip.scope).unwrap_or_default();
                let all = [Scope::Pane, Scope::Workspace, Scope::All];
                let items = ["This pane", "Workspace", "All"].iter().enumerate().map(|(i, l)| Some(crate::palette::Item { label: l.to_string(), hint: String::new(), action: crate::palette::Action::ClipScope(id, i as u8) })).collect();
                self.open_items_menu(items);
                let dim = self.cur_theme.chrome().dim;
                if let Some(m) = &mut self.menu {
                    m.icons = all.iter().map(|s| (*s == now).then_some((icons::CHECK, dim))).collect();
                }
            }
            Hit::Field => self.tools_focus = Some(id),
            Hit::Clear => {
                if let Some(p) = self.clips_panel.as_mut() {
                    p.field = crate::field::TextField::default();
                }
                if let Some(v) = self.tools.get_mut(&id) {
                    v.scroll[Tab::Clipboard.index()] = 0;
                }
                self.clip_pick_first();
                self.tools_focus = Some(id);
            }
            Hit::Row(k) => {
                // Twice on the same row: copied.
                let twice = self.clips_panel.as_ref().and_then(|p| p.last_click).is_some_and(|(at, row)| row == k && at.elapsed() < std::time::Duration::from_millis(450));
                if let Some(p) = self.clips_panel.as_mut() {
                    p.last_click = Some((Instant::now(), k));
                }
                if twice && !ctrl && !shift {
                    self.clip_copy(false);
                } else {
                    self.clip_click_row(k, ctrl, shift);
                }
                self.tools_focus = Some(id);
            }
            Hit::Act(k, 0) => self.clip_click_row(k, true, false),
            Hit::Bar(0) => self.clip_copy(false),
            Hit::Bar(1) => self.clip_copy(true),
            Hit::Bar(2) => self.clip_pin(),
            Hit::Bar(3) => {
                self.clip_start_naming();
                self.tools_focus = Some(id);
            }
            Hit::Bar(4) => self.clip_delete(),
            Hit::Bar(5) => {
                let now = self.clips_panel.as_ref().map(|p| p.join).unwrap_or_default();
                let items = Join::ALL.iter().enumerate().map(|(i, j)| Some(crate::palette::Item { label: j.name().to_string(), hint: String::new(), action: crate::palette::Action::ClipJoin(i as u8) })).collect();
                self.open_items_menu(items);
                let dim = self.cur_theme.chrome().dim;
                if let Some(m) = &mut self.menu {
                    m.icons = Join::ALL.iter().map(|j| (*j == now).then_some((icons::CHECK, dim))).collect();
                }
            }
            Hit::Group => {
                let now = self.clips_panel.as_ref().map(|p| p.group).unwrap_or(Group::Date);
                let items = Group::ALL.iter().enumerate().map(|(i, g)| Some(crate::palette::Item { label: g.name().to_string(), hint: String::new(), action: crate::palette::Action::ClipGroup(i as u8) })).collect();
                self.open_items_menu(items);
                let dim = self.cur_theme.chrome().dim;
                if let Some(m) = &mut self.menu {
                    m.icons = Group::ALL.iter().map(|g| (*g == now).then_some((icons::CHECK, dim))).collect();
                }
            }
            _ => {}
        }
    }

    /// From the bar's menus: how several are joined; how the list groups.
    pub(in crate::app) fn clip_join_set(&mut self, i: u8) {
        if let Some(p) = self.clips_panel.as_mut() {
            p.join = Join::ALL.get(i as usize).copied().unwrap_or_default();
        }
        self.tools_dirty = true;
        self.redraw();
    }

    pub(in crate::app) fn clip_group_set(&mut self, i: u8) {
        if let Some(p) = self.clips_panel.as_mut() {
            p.group = Group::ALL.get(i as usize).copied().unwrap_or(Group::Date);
        }
        for v in self.tools.values_mut() {
            v.scroll[Tab::Clipboard.index()] = 0;
        }
        self.tools_dirty = true;
        self.redraw();
    }
}

impl App {
    /// From the scope's menu: which clips pane `id`'s tab shows.
    pub(in crate::app) fn clip_scope_choose(&mut self, id: PaneId, i: u8) {
        if let Some(v) = self.tools.get_mut(&id) {
            v.clip.scope = [Scope::Pane, Scope::Workspace, Scope::All][(i as usize).min(2)];
            v.scroll[Tab::Clipboard.index()] = 0;
        }
        self.clip_scope_set(id);
        self.tools_dirty = true;
        self.redraw();
    }
}
