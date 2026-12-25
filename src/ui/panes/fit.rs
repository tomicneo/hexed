//! From an arrangement and a window to rectangles. Everything here is in whole pixels, so that
//! neighbours touch exactly and the sums are right.
use super::{
    View,
    tree::{Group, Node, Side, sane},
};
use eframe::egui::{Pos2, Rect, Vec2, pos2, vec2};

/// Width of the strip at an edge of the window that holds the icons of folded groups, in points.
pub const STRIP: f32 = 34.0;

/// What the arithmetic has to know about a group.
pub struct Rules<'a> {
    pub ppp: f32,
    pub shown: &'a dyn Fn(&Group) -> bool,
    /// Smallest useful size in points, title included.
    pub least: &'a dyn Fn(&Group) -> Vec2,
}

/// One split as it came out: its visible parts, with what they got and what they need.
#[derive(Clone, PartialEq, Debug)]
pub struct Shares {
    pub path: Vec<usize>,
    pub down: bool,
    pub parts: Vec<(usize, f32, f32)>,
    /// The part that takes the difference when there is more or less room, by position in `parts`.
    pub flex: Option<usize>,
    pub rect: Rect,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Fit {
    pub groups: Vec<(u64, Rect)>,
    pub splits: Vec<Shares>,
    /// Groups without room, or that hide, by the edge they went to. In the order they went.
    pub folded: Vec<(Side, u64)>,
    pub strips: Vec<(Side, Rect)>,
}

impl Fit {
    pub fn rect(&self, group: u64) -> Option<Rect> {
        self.groups.iter().find(|g| g.0 == group).map(|g| g.1)
    }

    /// Where the seams are: split, the position of the part before it, and a line without thickness.
    pub fn seams(&self) -> Vec<(usize, usize, Rect)> {
        let mut out = vec![];
        for (s, split) in self.splits.iter().enumerate() {
            let mut at = if split.down { split.rect.top() } else { split.rect.left() };
            for (i, part) in split.parts.iter().enumerate().take(split.parts.len() - 1) {
                at += part.1;
                let line = if split.down { Rect::from_x_y_ranges(split.rect.x_range(), at..=at) } else { Rect::from_x_y_ranges(at..=at, split.rect.y_range()) };
                out.push((s, i, line));
            }
        }
        out
    }

    /// The group next to `group` on a side: the one it shares most of its edge with.
    pub fn beside(&self, group: u64, side: Side) -> Option<u64> {
        let r = self.rect(group)?;
        let shared = |o: &Rect| {
            let touches = match side {
                Side::Left => o.right() == r.left(),
                Side::Right => o.left() == r.right(),
                Side::Top => o.bottom() == r.top(),
                Side::Bottom => o.top() == r.bottom(),
            };
            let i = o.intersect(r);
            if touches { if side.down() { i.width() } else { i.height() } } else { 0.0 }
        };
        self.groups.iter().map(|g| (g.0, shared(&g.1))).filter(|g| g.1 > 0.0).max_by(|a, b| a.1.total_cmp(&b.1)).map(|g| g.0)
    }
}

/// Lay out `node` in `room`, which is in whole pixels.
pub fn fit(node: &Node, room: Rect, rules: &Rules) -> Fit {
    if !node.groups().iter().any(|g| (rules.shown)(g)) {
        return Fit::default();
    }
    // A window whose groups all hide would be empty.
    let hides = node.groups().iter().any(|g| (rules.shown)(g) && (!g.hides || g.has_bytes()));
    let strip = (STRIP * rules.ppp).round();
    let mut strips: Vec<Side> = vec![];
    loop {
        let mut rest = room;
        let mut out = Fit::default();
        for side in &strips {
            let mut r = rest;
            match side {
                Side::Left => (r.max.x, rest.min.x) = (rest.left() + strip, rest.left() + strip),
                Side::Right => (r.min.x, rest.max.x) = (rest.right() - strip, rest.right() - strip),
                Side::Top => (r.max.y, rest.min.y) = (rest.top() + strip, rest.top() + strip),
                Side::Bottom => (r.min.y, rest.max.y) = (rest.bottom() - strip, rest.bottom() - strip),
            }
            out.strips.push((*side, r));
        }
        Placing { rules, hides, out: &mut out }.place(node, rest, vec![], None);
        // A strip takes room itself, which may fold more.
        let missing: Vec<Side> = Side::ALL.into_iter().filter(|s| !strips.contains(s) && out.folded.iter().any(|f| f.0 == *s)).collect();
        if missing.is_empty() {
            return out;
        }
        strips.extend(missing);
    }
}

struct Placing<'a> {
    rules: &'a Rules<'a>,
    hides: bool,
    out: &'a mut Fit,
}

impl Placing<'_> {
    fn hidden(&self, g: &Group) -> bool {
        self.hides && g.hides && !g.has_bytes()
    }

    fn visible(&self, n: &Node) -> bool {
        n.groups().iter().any(|g| (self.rules.shown)(g) && !self.hidden(g))
    }

    /// The least a node needs with nothing in it folded.
    fn least(&self, n: &Node) -> Vec2 {
        match n {
            Node::Group(g) => ((self.rules.least)(g) * self.rules.ppp).ceil(),
            Node::Split { down, parts } => parts
                .iter()
                .filter(|p| self.visible(&p.node))
                .map(|p| self.least(&p.node))
                .fold(Vec2::ZERO, |a, b| if *down { vec2(a.x.max(b.x), a.y + b.y) } else { vec2(a.x + b.x, a.y.max(b.y)) }),
        }
    }

    fn fold(&mut self, n: &Node, side: Side) {
        self.out.folded.extend(n.groups().iter().filter(|g| (self.rules.shown)(g)).map(|g| (side, g.id)));
    }

    /// `side` is where this node is, seen from the bytes, once that is known.
    fn place(&mut self, node: &Node, rect: Rect, path: Vec<usize>, side: Option<Side>) {
        let (down, parts) = match node {
            Node::Group(g) => return self.out.groups.push((g.id, rect)),
            Node::Split { down, parts } => (*down, parts),
        };
        let mut seen: Vec<usize> = (0..parts.len()).filter(|&i| self.visible(&parts[i].node)).collect();
        let bytes = parts.iter().position(|p| p.node.has_bytes());
        let Some(anchor) = bytes.or(seen.first().copied()) else { return };
        let side_of = |i: usize| side.or((Some(i) != bytes).then(|| Side::new(down, i > anchor)));
        for (i, p) in parts.iter().enumerate() {
            // Those inside a part that is visible are found further down.
            if !seen.contains(&i) && p.node.groups().iter().any(|g| (self.rules.shown)(g)) {
                self.fold(&p.node, side_of(i).unwrap_or(Side::Left));
            }
        }
        let along = |v: Vec2| if down { v.y } else { v.x };
        let least: Vec<f32> = parts.iter().map(|p| along(self.least(&p.node))).collect();
        let length = along(rect.size());
        // The furthest from the bytes gives way first, and of two the one after them.
        while seen.len() > 1 && seen.iter().map(|&i| least[i]).sum::<f32>() > length {
            let far = seen.iter().copied().filter(|&i| i != anchor).max_by_key(|&i| (i.abs_diff(anchor), i > anchor)).unwrap();
            seen.retain(|&i| i != far);
            self.fold(&parts[far].node, side_of(far).unwrap_or(Side::Left));
        }
        // Beside the inspector it is the code that can use the room, like the bytes elsewhere.
        let code = |&i: &usize| parts[i].node.groups().iter().any(|g| (self.rules.shown)(g) && g.here().any(|p| p.view == View::Disassembly));
        let flex = seen.iter().position(|&i| Some(i) == bytes).or_else(|| seen.iter().position(code));
        let want: Vec<(f32, f32)> = seen.iter().map(|&i| (parts[i].size * self.rules.ppp, least[i])).collect();
        let got = share(length, &want, flex);
        let mut at = if down { rect.top() } else { rect.left() };
        for (&i, &size) in seen.iter().zip(&got) {
            let r = if down { Rect::from_x_y_ranges(rect.x_range(), at..=at + size) } else { Rect::from_x_y_ranges(at..=at + size, rect.y_range()) };
            at += size;
            self.place(&parts[i].node, r, path.iter().copied().chain([i]).collect(), side_of(i));
        }
        if seen.len() > 1 {
            let parts = seen.iter().zip(got).zip(&want).map(|((&i, g), w)| (i, g, w.1)).collect();
            self.out.splits.push(Shares { path, down, parts, flex, rect });
        }
    }
}

/// Divide `length` pixels: everyone at least what they need, in whole pixels, nothing left over.
/// `flex` takes the difference; without it all grow and shrink together.
fn share(length: f32, want: &[(f32, f32)], flex: Option<usize>) -> Vec<f32> {
    if want.len() == 1 {
        return vec![length];
    }
    let mut got: Vec<f32> = want.iter().map(|w| w.0.max(w.1)).collect();
    let need: f32 = want.iter().map(|w| w.1).sum();
    if let Some(f) = flex {
        let others = got.iter().sum::<f32>() - got[f];
        let room = length - want[f].1;
        if others > room {
            // Down towards the least, all by the same share.
            let spare = others - (need - want[f].1);
            let k = if spare > 0.0 { (room - (need - want[f].1)) / spare } else { 0.0 };
            for (g, w) in got.iter_mut().zip(want) {
                *g = w.1 + (*g - w.1) * k;
            }
        }
        got[f] = 0.0;
    } else {
        // Those that would get too little get their least, and the others divide the rest.
        let mut fixed = vec![false; want.len()];
        loop {
            let free: f32 = length - want.iter().zip(&fixed).filter(|(_, f)| **f).map(|(w, _)| w.1).sum::<f32>();
            let sum: f32 = want.iter().zip(&fixed).filter(|(_, f)| !**f).map(|(w, _)| w.0).sum();
            let mut done = true;
            for i in 0..want.len() {
                got[i] = if fixed[i] { want[i].1 } else { want[i].0 / sum * free };
                if !fixed[i] && got[i] < want[i].1 {
                    fixed[i] = true;
                    done = false;
                }
            }
            if done || fixed.iter().all(|f| *f) {
                break;
            }
        }
    }
    // What should be whole may be a hair less after the divisions.
    got.iter_mut().for_each(|g| *g = (*g + 0.01).floor());
    let mut left = length - got.iter().sum::<f32>();
    match flex {
        Some(f) => got[f] = left,
        None => {
            for g in &mut got {
                let one = left.min(1.0);
                *g += one;
                left -= one;
            }
            *got.last_mut().unwrap() += left;
        }
    }
    got
}

/// Move the seam after part `at` of a split by `by` pixels, as far as both sides allow. Says whether they did.
pub fn drag(node: &mut Node, split: &Shares, at: usize, by: f32, ppp: f32) -> bool {
    let (a, b) = (split.parts[at], split.parts[at + 1]);
    let by = by.max(a.2 - a.1).min(b.1 - b.2);
    if by == 0.0 {
        return false;
    }
    resize(node, split, ppp, |i, size| {
        if i == at {
            size + by
        } else if i == at + 1 {
            size - by
        } else {
            size
        }
    });
    true
}

/// Give all parts of a split the same room.
pub fn even(node: &mut Node, split: &Shares, ppp: f32) {
    let n = split.parts.len() as f32;
    let all: f32 = split.parts.iter().map(|p| p.1).sum();
    resize(node, split, ppp, |_, _| all / n);
}

fn resize(node: &mut Node, split: &Shares, ppp: f32, size: impl Fn(usize, f32) -> f32) {
    let Some(parts) = node.split_mut(&split.path) else { return };
    for (i, (part, now, _)) in split.parts.iter().enumerate() {
        if let Some(p) = parts.get_mut(*part) {
            p.size = sane(size(i, *now) / ppp);
        }
    }
}

/// What a new part gets when a group of `now` points is split, and what the group keeps.
pub fn halves(now: f32, least: f32) -> (f32, f32) {
    let new = (now / 2.0).max(least.min(now * 0.7));
    (new, now - new)
}

pub(super) fn to_points(r: Rect, ppp: f32) -> Rect {
    let p = |p: Pos2| pos2(p.x / ppp, p.y / ppp);
    Rect::from_min_max(p(r.min), p(r.max))
}
pub(super) fn to_pixels(r: Rect, ppp: f32) -> Rect {
    let p = |p: Pos2| pos2((p.x * ppp).round(), (p.y * ppp).round());
    Rect::from_min_max(p(r.min), p(r.max))
}
