//! How a workspace is cut into panes: a tree of splits, each side by
//! side (`v`, as screen's `split -v`) or stacked (`h`, as screen's
//! `split`), nested as deep as you like.

use serde::{Deserialize, Serialize};

pub type PaneId = u64;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Dir {
    /// Side by side, a vertical line between.
    #[serde(rename = "v")]
    Across,
    /// One above another, a horizontal line between.
    #[serde(rename = "h")]
    Down,
}

#[derive(Clone, Debug)]
pub enum Node {
    Pane(PaneId),
    Split { dir: Dir, children: Vec<Node>, sizes: Vec<f32> },
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

/// A line between two panes, which can be dragged: the split it belongs
/// to (by its path from the root) and which of its gaps.
#[derive(Clone, Debug)]
pub struct Divider {
    pub rect: Rect,
    pub path: Vec<usize>,
    pub gap: usize,
    pub dir: Dir,
    /// The extent of the split, to turn a drag into a share.
    pub span: Rect,
}

/// Pixels between panes: the ground the cards sit on, as wide as the
/// window's scale makes it (App::lay_out sets it).
static GAP: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(1);

pub fn set_gap(px: i32) {
    GAP.store(px.max(1), std::sync::atomic::Ordering::Relaxed);
}

fn gap() -> i32 {
    GAP.load(std::sync::atomic::Ordering::Relaxed)
}

impl Node {
    pub fn panes(&self, out: &mut Vec<PaneId>) {
        match self {
            Node::Pane(id) => out.push(*id),
            Node::Split { children, .. } => children.iter().for_each(|c| c.panes(out)),
        }
    }

    /// Pane `at` replaced by `new`, in its place and size. True when found.
    pub fn replace(&mut self, at: PaneId, new: PaneId) -> bool {
        match self {
            Node::Pane(id) if *id == at => {
                *id = new;
                true
            }
            Node::Pane(_) => false,
            Node::Split { children, .. } => children.iter_mut().any(|c| c.replace(at, new)),
        }
    }

    pub fn contains(&self, id: PaneId) -> bool {
        match self {
            Node::Pane(p) => *p == id,
            Node::Split { children, .. } => children.iter().any(|c| c.contains(id)),
        }
    }

    /// Splits pane `at`, putting `new` after it in `dir`. Splitting the
    /// same way as the split it is in adds a sibling, halving its share.
    pub fn split(&mut self, at: PaneId, new: PaneId, dir: Dir) -> bool {
        self.split_beside(at, new, dir, false)
    }

    /// Splits pane `at`, putting `new` after it in `dir`, or before it.
    pub fn split_beside(&mut self, at: PaneId, new: PaneId, dir: Dir, before: bool) -> bool {
        match self {
            Node::Pane(id) if *id == at => {
                let pair = if before { vec![Node::Pane(new), Node::Pane(at)] } else { vec![Node::Pane(at), Node::Pane(new)] };
                *self = Node::Split { dir, children: pair, sizes: vec![0.5, 0.5] };
                true
            }
            Node::Pane(_) => false,
            Node::Split { dir: d, children, sizes } => {
                if *d == dir {
                    if let Some(i) = children.iter().position(|c| matches!(c, Node::Pane(p) if *p == at)) {
                        let half = sizes[i] / 2.0;
                        sizes[i] = half;
                        let k = if before { i } else { i + 1 };
                        sizes.insert(k, half);
                        children.insert(k, Node::Pane(new));
                        return true;
                    }
                }
                children.iter_mut().any(|c| c.split_beside(at, new, dir, before))
            }
        }
    }

    fn first_pane(&self) -> PaneId {
        match self {
            Node::Pane(id) => *id,
            Node::Split { children, .. } => children[0].first_pane(),
        }
    }

    pub fn last_pane(&self) -> PaneId {
        match self {
            Node::Pane(id) => *id,
            Node::Split { children, .. } => children[children.len() - 1].last_pane(),
        }
    }

    /// Where pane `id` sits, to put one back there: the pane beside it,
    /// the way they are split, and whether it comes before that pane.
    pub fn place_of(&self, id: PaneId) -> Option<(PaneId, Dir, bool)> {
        let Node::Split { dir, children, .. } = self else { return None };
        if let Some(i) = children.iter().position(|c| matches!(c, Node::Pane(p) if *p == id)) {
            return Some(if i > 0 { (children[i - 1].last_pane(), *dir, false) } else { (children[1].first_pane(), *dir, true) });
        }
        children.iter().find_map(|c| c.place_of(id))
    }

    /// Takes pane `id` out, its share going to its neighbours; a split
    /// left with one child becomes that child. False when `id` is the
    /// whole tree.
    pub fn remove(&mut self, id: PaneId) -> bool {
        self.remove_to(id, None)
    }

    /// As remove, its whole share going to `heir` when that is beside it
    /// (the pane it was split from: a split closed again puts the layout
    /// back as it was), else to its neighbours.
    pub fn remove_to(&mut self, id: PaneId, heir: Option<PaneId>) -> bool {
        let Node::Split { children, sizes, .. } = self else { return false };
        if let Some(i) = children.iter().position(|c| matches!(c, Node::Pane(p) if *p == id)) {
            let share = sizes.remove(i);
            children.remove(i);
            match heir.and_then(|h| children.iter().position(|c| matches!(c, Node::Pane(p) if *p == h))) {
                Some(h) => sizes[h] += share,
                None => {
                    let n = sizes.len() as f32;
                    sizes.iter_mut().for_each(|s| *s += share / n);
                }
            }
        } else if !children.iter_mut().any(|c| c.remove_to(id, heir)) {
            return false;
        }
        if children.len() == 1 {
            *self = children.pop().unwrap();
        } else {
            // A child that became a split the same way is folded in.
            self.flatten();
        }
        true
    }

    fn flatten(&mut self) {
        let Node::Split { dir, children, sizes } = self else { return };
        let mut i = 0;
        while i < children.len() {
            if let Node::Split { dir: d, .. } = &children[i] {
                if d == dir {
                    let Node::Split { children: inner, sizes: inner_sizes, .. } = children.remove(i) else { unreachable!() };
                    let share = sizes.remove(i);
                    let n = inner.len();
                    for (k, (c, s)) in inner.into_iter().zip(inner_sizes).enumerate() {
                        children.insert(i + k, c);
                        sizes.insert(i + k, s * share);
                    }
                    i += n;
                    continue;
                }
            }
            i += 1;
        }
    }

    /// Gives every pane in each split the same share.
    pub fn equalize(&mut self) {
        if let Node::Split { children, sizes, .. } = self {
            let n = children.len() as f32;
            sizes.iter_mut().for_each(|s| *s = 1.0 / n);
            children.iter_mut().for_each(Node::equalize);
        }
    }

    /// Grows (or, with `by` below zero, shrinks) pane `id` by a share of
    /// the nearest split running `dir`, taking it from its neighbour.
    pub fn grow(&mut self, id: PaneId, dir: Dir, by: f32) -> bool {
        let Node::Split { dir: d, children, sizes } = self else { return false };
        if let Some(i) = children.iter().position(|c| c.contains(id)) {
            if children[i].grow(id, dir, by) {
                return true;
            }
            if *d == dir && children.len() > 1 {
                let j = if i + 1 < children.len() { i + 1 } else { i - 1 };
                let by = by.clamp(-(sizes[i] - 0.05), sizes[j] - 0.05);
                sizes[i] += by;
                sizes[j] -= by;
                return true;
            }
        }
        false
    }

    /// Swaps two panes' places.
    pub fn swap(&mut self, a: PaneId, b: PaneId) {
        match self {
            Node::Pane(p) if *p == a => *p = b,
            Node::Pane(p) if *p == b => *p = a,
            Node::Pane(_) => {}
            Node::Split { children, .. } => children.iter_mut().for_each(|c| c.swap(a, b)),
        }
    }

    /// Swaps what lies either side of the line at `gap` of the split at
    /// `path` (a pane, or a split of its own, whole), the line where it was.
    pub fn swap_at(&mut self, path: &[usize], gap: usize) {
        match (self, path.split_first()) {
            (Node::Split { children, .. }, Some((&i, rest))) => children[i].swap_at(rest, gap),
            (Node::Split { children, .. }, None) if gap + 1 < children.len() => children.swap(gap, gap + 1),
            _ => {}
        }
    }

    /// Moves the line at `gap` of the split at `path` so that the share
    /// before it is `fraction` of the two it lies between.
    pub fn drag(&mut self, path: &[usize], gap: usize, fraction: f32) {
        match (self, path.split_first()) {
            (Node::Split { children, .. }, Some((&i, rest))) => children[i].drag(rest, gap, fraction),
            (Node::Split { sizes, .. }, None) => {
                let pair = sizes[gap] + sizes[gap + 1];
                let before: f32 = sizes[..gap].iter().sum();
                let a = (fraction - before).clamp(0.05 * pair, 0.95 * pair);
                sizes[gap] = a;
                sizes[gap + 1] = pair - a;
            }
            _ => {}
        }
    }
}

/// The pane next to `from` in a direction, among laid-out `panes`: the
/// one beyond its edge that overlaps it most, nearest first.
pub fn neighbour(panes: &[(PaneId, Rect)], from: PaneId, dx: i32, dy: i32) -> Option<PaneId> {
    let r = panes.iter().find(|(id, _)| *id == from)?.1;
    panes
        .iter()
        .filter(|(id, _)| *id != from)
        .filter_map(|(id, o)| {
            let (dist, overlap) = if dx != 0 {
                let dist = if dx > 0 { o.x - (r.x + r.w) } else { r.x - (o.x + o.w) };
                (dist, (r.y + r.h).min(o.y + o.h) - r.y.max(o.y))
            } else {
                let dist = if dy > 0 { o.y - (r.y + r.h) } else { r.y - (o.y + o.h) };
                (dist, (r.x + r.w).min(o.x + o.w) - r.x.max(o.x))
            };
            (dist >= 0 && overlap > 0).then_some((dist, -overlap, *id))
        })
        .min()
        .map(|(_, _, id)| id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(n: &Node) -> Vec<PaneId> {
        let mut v = Vec::new();
        n.panes(&mut v);
        v
    }

    #[test]
    fn a_split_closed_again_gives_its_room_back_to_the_pane_it_came_from() {
        // A|B|C in thirds; A split, the new pane D closed again: A|B|C in
        // thirds, not A shrunk.
        let mut n = Node::Split { dir: Dir::Across, children: vec![Node::Pane(1), Node::Pane(2), Node::Pane(3)], sizes: vec![1.0 / 3.0; 3] };
        n.split(1, 4, Dir::Across);
        n.remove_to(4, Some(1));
        let Node::Split { sizes, .. } = &n else { panic!() };
        assert_eq!(ids(&n), vec![1, 2, 3]);
        assert!(sizes.iter().all(|s| (s - 1.0 / 3.0).abs() < 1e-5), "{sizes:?}");
        // Without an heir, shared out as before.
        n.split(1, 4, Dir::Across);
        n.remove(4);
        let Node::Split { sizes, .. } = &n else { panic!() };
        assert!((sizes[0] - 2.0 / 9.0).abs() < 1e-5, "{sizes:?}");
    }

    #[test]
    fn split_and_remove() {
        let mut n = Node::Pane(1);
        assert!(n.split(1, 2, Dir::Across));
        assert!(n.split(2, 3, Dir::Across));
        assert_eq!(ids(&n), vec![1, 2, 3]);
        assert!(n.split(1, 4, Dir::Down));
        assert_eq!(ids(&n), vec![1, 4, 2, 3]);
        assert!(n.remove(4));
        assert_eq!(ids(&n), vec![1, 2, 3]);
        let Node::Split { sizes, .. } = &n else { panic!() };
        assert!((sizes.iter().sum::<f32>() - 1.0).abs() < 1e-4);
        assert!(n.remove(2) && n.remove(3));
        assert!(matches!(n, Node::Pane(1)));
    }

    #[test]
    fn closed_pane_goes_back_where_it_was() {
        let mut n = Node::Pane(1);
        n.split(1, 2, Dir::Across);
        n.split(2, 3, Dir::Down);
        n.split(1, 4, Dir::Across);
        let before = ids(&n);
        for id in [1, 2, 3, 4] {
            let mut m = n.clone();
            let place = m.place_of(id).unwrap();
            m.remove(id);
            assert!(m.split_beside(place.0, id, place.1, place.2));
            assert_eq!(ids(&m), before, "pane {id}");
        }
    }

    #[test]
    fn layout_fills_area() {
        let mut n = Node::Pane(1);
        n.split(1, 2, Dir::Across);
        n.split(1, 3, Dir::Down);
        let (mut panes, mut divs) = (Vec::new(), Vec::new());
        n.layout_with(Rect { x: 0, y: 0, w: 101, h: 51 }, &[], 0, &mut panes, &mut Vec::new(), &mut divs);
        assert_eq!(panes.len(), 3);
        assert_eq!(divs.len(), 2);
        let area: i32 = panes.iter().map(|(_, r)| r.w * r.h).sum::<i32>() + divs.iter().map(|d| d.rect.w * d.rect.h).sum::<i32>();
        // The horizontal line spans only the left column.
        assert!(area <= 101 * 51);
        assert_eq!(neighbour(&panes, 1, 1, 0), Some(2));
        assert_eq!(neighbour(&panes, 1, 0, 1), Some(3));
        assert_eq!(neighbour(&panes, 3, 0, -1), Some(1));
    }
}

impl Node {
    /// As layout, with some panes minimized: each a row of `row_h` where it
    /// is, in `rows`, the rest sharing the room. In a split down, a row
    /// takes its own place; in one across, it goes over the top of the
    /// pane beside it, so the columns keep their widths. No divider is
    /// drawn beside a row.
    pub fn layout_with(&self, area: Rect, minimized: &[PaneId], row_h: i32, panes: &mut Vec<(PaneId, Rect)>, rows: &mut Vec<(PaneId, Rect)>, dividers: &mut Vec<Divider>) {
        self.layout_min(area, &mut Vec::new(), minimized, row_h, panes, rows, dividers);
    }

    #[allow(clippy::too_many_arguments)]
    fn layout_min(&self, area: Rect, path: &mut Vec<usize>, min: &[PaneId], row_h: i32, panes: &mut Vec<(PaneId, Rect)>, rows: &mut Vec<(PaneId, Rect)>, dividers: &mut Vec<Divider>) {
        let is_min = |n: &Node| matches!(n, Node::Pane(id) if min.contains(id));
        match self {
            Node::Pane(id) if min.contains(id) => rows.push((*id, Rect { h: row_h.min(area.h), ..area })),
            Node::Pane(id) => panes.push((*id, area)),
            Node::Split { dir, children, sizes } => {
                let live: Vec<usize> = (0..children.len()).filter(|&i| !is_min(&children[i])).collect();
                // All of them minimized: their rows, one under another.
                if live.is_empty() {
                    for (k, c) in children.iter().enumerate() {
                        if let Node::Pane(id) = c {
                            rows.push((*id, Rect { x: area.x, y: area.y + k as i32 * row_h, w: area.w, h: row_h }));
                        }
                    }
                    return;
                }
                let share: f32 = live.iter().map(|&i| sizes[i]).sum::<f32>().max(f32::EPSILON);
                match dir {
                    Dir::Down => {
                        let rows_h = (children.len() - live.len()) as i32 * row_h;
                        let room = (area.h - rows_h - gap() * (live.len() as i32 - 1)).max(0);
                        let (mut y, mut used, mut given, mut seen) = (area.y, 0.0f32, 0, 0);
                        for (i, child) in children.iter().enumerate() {
                            if is_min(child) {
                                if let Node::Pane(id) = child {
                                    rows.push((*id, Rect { x: area.x, y, w: area.w, h: row_h }));
                                }
                                y += row_h;
                                continue;
                            }
                            seen += 1;
                            used += sizes[i] / share;
                            let end = if seen == live.len() { room } else { (used * room as f32).round() as i32 };
                            let r = Rect { x: area.x, y, w: area.w, h: (end - given).max(0) };
                            given = end;
                            path.push(i);
                            child.layout_min(r, path, min, row_h, panes, rows, dividers);
                            path.pop();
                            y = r.y + r.h;
                            // A line to the next pane, when it is not a row.
                            if i + 1 < children.len() && !is_min(&children[i + 1]) {
                                let line = Rect { x: area.x, y, w: area.w, h: gap() };
                                dividers.push(Divider { rect: line, path: path.clone(), gap: i, dir: *dir, span: area });
                                y += gap();
                            }
                        }
                    }
                    Dir::Across => {
                        let room = (area.w - gap() * (live.len() as i32 - 1)).max(0);
                        // Each row goes over the pane after it, or the one
                        // before when it is last.
                        let mut over: Vec<Vec<PaneId>> = vec![Vec::new(); children.len()];
                        for (i, child) in children.iter().enumerate() {
                            if let Node::Pane(id) = child {
                                if min.contains(id) {
                                    let to = live.iter().copied().find(|&l| l > i).or_else(|| live.iter().copied().rev().find(|&l| l < i)).unwrap_or(live[0]);
                                    over[to].push(*id);
                                }
                            }
                        }
                        let (mut x, mut used, mut given) = (area.x, 0.0f32, 0);
                        for (k, &i) in live.iter().enumerate() {
                            used += sizes[i] / share;
                            let end = if k + 1 == live.len() { room } else { (used * room as f32).round() as i32 };
                            let mut r = Rect { x, y: area.y, w: (end - given).max(0), h: area.h };
                            given = end;
                            for id in &over[i] {
                                rows.push((*id, Rect { h: row_h, ..r }));
                                r.y += row_h;
                                r.h = (r.h - row_h).max(0);
                            }
                            path.push(i);
                            children[i].layout_min(r, path, min, row_h, panes, rows, dividers);
                            path.pop();
                            x = r.x + r.w;
                            if k + 1 < live.len() {
                                // The share a drag moves is between the two
                                // panes either side, rows aside.
                                let line = Rect { x, y: area.y, w: gap(), h: area.h };
                                if live[k + 1] == i + 1 {
                                    dividers.push(Divider { rect: line, path: path.clone(), gap: i, dir: *dir, span: area });
                                }
                                x += gap();
                            }
                        }
                    }
                }
            }
        }
    }
}
