//! A function as boxes that lead into each other: which instructions run in one go, where each such block
//! goes on, and where the boxes and the lines between them are drawn.
//!
//! The places are worked out in layers, as in every drawing of this kind: what leads on stands above what
//! it leads to, and a loop goes back up at the side. Lines bend only between two layers, each on a track of
//! its own, so they cross but never cover each other, and never run through a box.
use super::{
    disasm::{self, Flow, Insn, Mode, Tok},
    image::Image,
    smart,
};
use crate::core::buffer::Snapshot;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    ops::Range,
    sync::Arc,
};

/// More boxes than this say nothing to anybody.
pub const MOST: usize = 2500;
/// The most points that lines are led through, over all layers.
const LONGEST: usize = 60_000;

/// Which way out of a block a line is.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub enum Way {
    /// The condition holds.
    Taken,
    /// It does not.
    Falls,
    /// There is no other.
    Always,
    /// One of the cases of a switch.
    Case,
}

#[derive(Clone, Debug, Default)]
pub struct Block {
    /// Never empty, and without a gap.
    pub insns: Vec<Insn>,
    pub out: Vec<(usize, Way)>,
}

impl Block {
    pub fn range(&self) -> Range<u64> {
        self.insns[0].offset..self.insns.last().map_or(0, |i| i.offset + i.len)
    }
}

/// A function. The blocks are in the order of the file.
#[derive(Clone, Debug, Default)]
pub struct Graph {
    pub blocks: Vec<Block>,
    /// The block it begins with.
    pub first: usize,
    pub range: Range<u64>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Failed {
    /// There is no code there, or nobody knows where its function begins.
    NoFunction,
    /// It has this many blocks.
    TooLarge(usize),
}

/// Blocks that lead into each other, whatever is in them. A picture needs to know no more.
pub trait Ways {
    fn count(&self) -> usize;
    /// The block it begins with.
    fn first(&self) -> usize;
    fn out(&self, block: usize) -> &[(usize, Way)];

    /// Whether there is little enough of it for `plan` to make a picture.
    fn fits(&self) -> bool {
        if self.count() == 0 || self.count() > MOST {
            return false;
        }
        let (back, layer) = layers(self);
        let edges = (0..self.count()).flat_map(|from| self.out(from).iter().zip(&back[from]).map(move |(&(to, _), &back)| (from, to, back)));
        self.count() + edges.map(|(from, to, back)| through(&layer, from, to, back).len()).sum::<usize>() <= LONGEST
    }
}

impl Ways for Graph {
    fn count(&self) -> usize {
        self.blocks.len()
    }

    fn first(&self) -> usize {
        self.first
    }

    fn out(&self, block: usize) -> &[(usize, Way)] {
        &self.blocks[block].out
    }
}

impl Graph {
    /// The block and the instruction in it that a file offset belongs to.
    pub fn find(&self, at: u64) -> Option<(usize, usize)> {
        // Blocks can overlap where code jumps into the middle of an instruction. One that has an
        // instruction beginning there comes first.
        let holds = |b: &Block| b.range().contains(&at);
        let exact = |b: &Block| b.insns.binary_search_by_key(&at, |i| i.offset).is_ok();
        let b = self.blocks.iter().position(|b| holds(b) && exact(b)).or_else(|| self.blocks.iter().position(holds))?;
        Some((b, self.blocks[b].insns.partition_point(|i| i.offset + i.len <= at)))
    }

    /// Follow every way through the function around `at`.
    pub fn read(snap: &Snapshot, image: Option<&Arc<Image>>, mode: Mode, at: u64) -> Result<Graph, Failed> {
        let body = smart::body(snap, image.map(|i| &**i), mode.arch, at).ok_or(Failed::NoFunction)?;
        let offset = |va: u64| image.map_or(Some(va), |i| i.va_to_offset(va));
        let own = |at: u64| body.range.contains(&at) && at < body.data || body.parts.iter().any(|p| p.contains(&at));
        let switches: HashMap<u64, &[u64]> = body.switches.iter().map(|(at, to)| (*at, &to[..])).collect();
        let mut code = Code { all: BTreeMap::new(), heads: BTreeSet::new(), out: HashMap::new() };
        code.follow(snap, image, mode, vec![body.range.start], &own, &offset, &switches);
        // What no jump leads to, such as the code that handles an exception, belongs to it all the same.
        for part in std::iter::once(&body.range).chain(&body.parts) {
            let mut pos = part.start;
            let end = part.end.min(if *part == body.range { body.data } else { u64::MAX });
            while pos < end {
                if let Some((o, i)) = code.all.range(..=pos).next_back().filter(|(o, i)| **o + i.len > pos) {
                    pos = o + i.len;
                    continue;
                }
                let until = code.all.range(pos..).next().map_or(end, |(o, _)| (*o).min(end));
                match loose(snap, image, mode, pos..until) {
                    Some(at) if code.all.len() < MOST * 64 => {
                        code.follow(snap, image, mode, vec![at], &own, &offset, &switches);
                        pos = at;
                    }
                    _ => pos = until,
                }
            }
        }
        code.blocks(body.range)
    }
}

/// Where code goes on in a gap between other code, behind the padding. `None` if it does not read as code.
fn loose(snap: &Snapshot, image: Option<&Arc<Image>>, mode: Mode, gap: Range<u64>) -> Option<u64> {
    let mut at = gap.start;
    while at < gap.end {
        let insns = disasm::disassemble(snap, image, mode, at, 16);
        let first = insns.iter().find(|i| !filler(i));
        let Some(i) = first else {
            at = insns.last().filter(|i| i.len > 0)?.end();
            continue;
        };
        let at = i.offset;
        // It has to come to an end of its own before the gap does.
        let mut pos = at;
        while pos < gap.end {
            for i in disasm::disassemble(snap, image, mode, pos, 32) {
                match i.flow {
                    Flow::Invalid => return None,
                    Flow::Jump | Flow::Ret => return (at < gap.end).then_some(at),
                    _ => pos = i.end(),
                }
            }
        }
        return (at < gap.end && pos == gap.end).then_some(at);
    }
    None
}

impl Insn {
    fn end(&self) -> u64 {
        self.offset + self.len.max(1)
    }
}

fn mnemonic(i: &Insn) -> &str {
    i.tokens.first().filter(|t| t.0 == Tok::Mnemonic).map_or("", |t| &t.1)
}

fn filler(i: &Insn) -> bool {
    matches!(mnemonic(i), "int3" | "nop")
}

/// Instructions that nothing comes back from, although they do not say so.
fn stops(i: &Insn) -> bool {
    mnemonic(i) == "ud2" || mnemonic(i) == "int" && i.tokens.iter().any(|t| t.0 == Tok::Number && matches!(&*t.1, "0x29" | "41"))
}

struct Code {
    all: BTreeMap<u64, Insn>,
    /// Where blocks begin.
    heads: BTreeSet<u64>,
    /// Where the last instruction of a block leads.
    out: HashMap<u64, Vec<(u64, Way)>>,
}

impl Code {
    #[expect(clippy::too_many_arguments)]
    fn follow(&mut self, snap: &Snapshot, image: Option<&Arc<Image>>, mode: Mode, mut todo: Vec<u64>, own: &dyn Fn(u64) -> bool, offset: &dyn Fn(u64) -> Option<u64>, switches: &HashMap<u64, &[u64]>) {
        while let Some(start) = todo.pop() {
            if !self.heads.insert(start) || self.all.contains_key(&start) {
                continue;
            }
            let mut pos = start;
            'run: loop {
                let insns = disasm::disassemble(snap, image, mode, pos, 24);
                if insns.is_empty() {
                    break;
                }
                for (n, i) in insns.iter().enumerate() {
                    if self.all.contains_key(&i.offset) || i.flow == Flow::Invalid || !own(i.offset) {
                        break 'run;
                    }
                    let (at, next) = (i.offset, i.end());
                    pos = next;
                    self.all.insert(at, i.clone());
                    // One breakpoint may be left in on purpose. Behind several of them there is nothing.
                    let end = stops(i) || filler(i) && mnemonic(i) == "int3" && insns.get(n + 1).is_none_or(|i| mnemonic(i) == "int3");
                    let to = i.target.and_then(offset).filter(|t| own(*t));
                    let out: Vec<(u64, Way)> = match i.flow {
                        _ if end => vec![],
                        Flow::Next | Flow::Call => continue,
                        Flow::Cond => to.map(|t| (t, Way::Taken)).into_iter().chain(own(next).then_some((next, Way::Falls))).collect(),
                        Flow::Jump => match switches.get(&at) {
                            Some(all) => all.iter().filter(|t| own(**t)).map(|t| (*t, Way::Case)).collect(),
                            // The number in `jmp [table]` is where it reads, not where it goes.
                            None if i.tokens.iter().any(|t| t.0 == Tok::Text && t.1.contains('[')) => vec![],
                            None => to.map(|t| (t, Way::Always)).into_iter().collect(),
                        },
                        Flow::Ret | Flow::Invalid => vec![],
                    };
                    todo.extend(out.iter().map(|o| o.0));
                    self.out.insert(at, out);
                    break 'run;
                }
            }
        }
    }

    fn blocks(mut self, range: Range<u64>) -> Result<Graph, Failed> {
        self.heads.retain(|h| self.all.contains_key(h));
        if self.heads.is_empty() {
            return Err(Failed::NoFunction);
        }
        if self.heads.len() > MOST {
            return Err(Failed::TooLarge(self.heads.len()));
        }
        let of: HashMap<u64, usize> = self.heads.iter().enumerate().map(|(n, h)| (*h, n)).collect();
        let mut blocks = vec![];
        for &head in &self.heads {
            let mut b = Block::default();
            let mut at = head;
            while let Some(i) = self.all.get(&at) {
                b.insns.push(i.clone());
                let next = i.end();
                if let Some(out) = self.out.get(&at) {
                    // Both ways can lead to the same place.
                    for (to, way) in out {
                        if let Some(&n) = of.get(to).filter(|n| b.out.iter().all(|o| o.0 != **n)) {
                            b.out.push((n, *way));
                        }
                    }
                    break;
                }
                if let Some(&n) = of.get(&next) {
                    b.out.push((n, Way::Always));
                    break;
                }
                at = next;
            }
            blocks.push(b);
        }
        Ok(Graph { first: of.get(&range.start).copied().unwrap_or(0), blocks, range })
    }
}

// ---------------------------------------------------------------- Places

pub type At = [f32; 2];

/// Between two boxes side by side, between a line and a box, and between two lines.
const APART: [f32; 3] = [32.0, 18.0, 9.0];
/// Between two tracks, and before the first and behind the last one, where the arrowheads are.
const TRACK: f32 = 9.0;
const MARGIN: f32 = 16.0;
/// Between the ends of two lines at one box.
const PORT: f32 = 18.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Edge {
    pub from: usize,
    pub to: usize,
    pub way: Way,
    /// It leads back up, which makes a loop.
    pub back: bool,
    /// From the lower edge of one box to the upper edge of the other, along and down only.
    pub path: Vec<At>,
}

/// Where everything is drawn. It begins at 0, 0.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    /// The upper left corners of the boxes.
    pub at: Vec<At>,
    pub size: At,
    pub edges: Vec<Edge>,
}

/// A box, or the place in one layer through which a longer line runs.
struct Node {
    layer: usize,
    wide: f32,
    /// Its middle.
    x: f32,
    block: bool,
}

/// From a node to one in the layer below, and where at each of them the line is, seen from the middle.
#[derive(Clone, Copy)]
struct Link {
    ends: [usize; 2],
    off: [f32; 2],
}

/// A line between two boxes on its way through the layers.
struct Line {
    from: usize,
    to: usize,
    way: Way,
    back: bool,
    /// Its links from top to bottom.
    links: Vec<usize>,
    /// For one that leads back: its nodes from top to bottom, and where it is at both boxes.
    beside: Vec<usize>,
    off: [f32; 2],
}

/// Which lines lead back up, and the layer of every block.
fn layers<W: Ways + ?Sized>(g: &W) -> (Vec<Vec<bool>>, Vec<usize>) {
    let n = g.count();
    let mut back: Vec<Vec<bool>> = (0..n).map(|b| vec![false; g.out(b).len()]).collect();
    let mut state = vec![0u8; n];
    let mut done = Vec::with_capacity(n);
    let into: BTreeSet<usize> = (0..n).flat_map(|b| g.out(b).iter().map(|o| o.0)).collect();
    // The beginning, then what nothing leads to, then what is left: loops that nothing leads into.
    for root in std::iter::once(g.first()).chain((0..n).filter(|b| !into.contains(b))).chain(0..n) {
        if state[root] != 0 {
            continue;
        }
        let mut path = vec![(root, 0)];
        state[root] = 1;
        while let Some((b, k)) = path.last_mut() {
            let (b, i) = (*b, *k);
            *k += 1;
            match g.out(b).get(i) {
                Some(&(to, _)) if state[to] == 0 => {
                    state[to] = 1;
                    path.push((to, 0));
                }
                Some(&(to, _)) => back[b][i] = state[to] == 1,
                None => {
                    state[b] = 2;
                    done.push(b);
                    path.pop();
                }
            }
        }
    }
    let mut layer = vec![0; n];
    for &b in done.iter().rev() {
        for (&(to, _), _) in g.out(b).iter().zip(&back[b]).filter(|(_, back)| !**back) {
            layer[to] = layer[to].max(layer[b] + 1);
        }
    }
    (back, layer)
}

/// The layers in which a line makes room for itself between the boxes.
fn through(layer: &[usize], from: usize, to: usize, back: bool) -> Range<usize> {
    if back { layer[to]..layer[from] + 1 } else { layer[from] + 1..layer[to] }
}

/// Give every box its place. `sizes` are theirs. `None` if there is too much for a picture.
pub fn plan<W: Ways + ?Sized>(g: &W, sizes: &[At]) -> Option<Plan> {
    if !g.fits() {
        return None;
    }
    let (back, layer) = layers(g);
    let mut nodes: Vec<Node> = layer.iter().zip(sizes).map(|(&layer, s)| Node { layer, wide: s[0], x: 0.0, block: true }).collect();
    let mut links: Vec<Link> = vec![];
    let mut lines: Vec<Line> = vec![];
    for from in 0..g.count() {
        for (k, &(to, way)) in g.out(from).iter().enumerate() {
            let back = back[from][k];
            let mut line = Line { from, to, way, back, links: vec![], beside: vec![], off: [0.0; 2] };
            let mut last = (!back).then_some(from);
            for l in through(&layer, from, to, back) {
                nodes.push(Node { layer: l, wide: 0.0, x: 0.0, block: false });
                let new = nodes.len() - 1;
                if back {
                    line.beside.push(new);
                }
                if let Some(a) = last {
                    line.links.push(links.len());
                    links.push(Link { ends: [a, new], off: [0.0; 2] });
                }
                last = Some(new);
            }
            if !back {
                line.links.push(links.len());
                links.push(Link { ends: [last?, to], off: [0.0; 2] });
            }
            lines.push(line);
        }
    }
    let mut net = Net::new(nodes, links, &lines, g.first());
    net.order();
    net.ports(&mut lines);
    net.place();
    Some(net.draw(lines, sizes))
}

struct Net {
    nodes: Vec<Node>,
    links: Vec<Link>,
    /// The links of each node, to above and to below.
    by: [Vec<Vec<usize>>; 2],
    /// The nodes of each layer from left to right, and where in it each is.
    rows: Vec<Vec<usize>>,
    pos: Vec<usize>,
}

impl Net {
    fn new(nodes: Vec<Node>, links: Vec<Link>, lines: &[Line], first: usize) -> Net {
        let mut by = [vec![vec![]; nodes.len()], vec![vec![]; nodes.len()]];
        for (n, l) in links.iter().enumerate() {
            by[1][l.ends[0]].push(n);
            by[0][l.ends[1]].push(n);
        }
        // A line that leads back begins its life right beside the box it leads to.
        let mut beside: HashMap<usize, Vec<usize>> = HashMap::new();
        for l in lines.iter().filter(|l| l.back) {
            beside.entry(l.to).or_default().push(l.beside[0]);
        }
        let mut rows = vec![vec![]; nodes.iter().map(|n| n.layer + 1).max().unwrap_or(0)];
        let mut seen = vec![false; nodes.len()];
        for root in std::iter::once(first).chain(0..nodes.len()) {
            let mut todo = vec![root];
            while let Some(n) = todo.pop() {
                if std::mem::replace(&mut seen[n], true) {
                    continue;
                }
                rows[nodes[n].layer].push(n);
                todo.extend(beside.get(&n).into_iter().flatten());
                todo.extend(by[1][n].iter().rev().map(|l| links[*l].ends[1]));
            }
        }
        let mut net = Net { pos: vec![0; nodes.len()], nodes, links, by, rows };
        net.count();
        net
    }

    fn count(&mut self) {
        for row in &self.rows {
            for (k, n) in row.iter().enumerate() {
                self.pos[*n] = k;
            }
        }
    }

    /// Where the nodes that `n` is linked to stand, in the row above (0) or below (1), from left to right.
    fn beyond(&self, n: usize, side: usize) -> Vec<usize> {
        let mut v: Vec<usize> = self.by[side][n].iter().map(|l| self.pos[self.links[*l].ends[side]]).collect();
        v.sort_unstable();
        v
    }

    /// How often lines cross between a row and the one below.
    fn crossings(&self, row: usize) -> usize {
        let Some(below) = self.rows.get(row + 1) else { return 0 };
        let mut tree = vec![0usize; below.len() + 1];
        let (mut sum, mut n) = (0, 0);
        for &a in &self.rows[row] {
            let to = self.beyond(a, 1);
            for &t in &to {
                let (mut k, mut left) = (t + 1, 0);
                while k > 0 {
                    left += tree[k];
                    k &= k - 1;
                }
                sum += n - left;
            }
            for &t in &to {
                let mut k = t + 1;
                while k < tree.len() {
                    tree[k] += 1;
                    k += k & k.wrapping_neg();
                }
                n += 1;
            }
        }
        sum
    }

    /// Bring the nodes of each row into an order in which few lines cross.
    fn order(&mut self) {
        let all = |net: &Net| (0..net.rows.len()).map(|r| net.crossings(r)).sum::<usize>();
        let mut best = (all(self), self.rows.clone());
        let rounds = if self.nodes.len() > 8000 { 6 } else { 16 };
        for round in 0..rounds {
            if best.0 == 0 {
                break;
            }
            let side = round % 2;
            let count = self.rows.len();
            for k in 0..count {
                let r = if side == 0 { k } else { count - 1 - k };
                let row = std::mem::take(&mut self.rows[r]);
                // Those with nothing on that side keep their place among the others.
                let middle = |n: usize| {
                    let v = self.beyond(n, side);
                    (!v.is_empty()).then(|| (v[(v.len() - 1) / 2] + v[v.len() / 2]) as f32 / 2.0)
                };
                let wish: Vec<Option<f32>> = row.iter().map(|n| middle(*n)).collect();
                let mut moving: Vec<(f32, usize)> = wish.iter().zip(&row).filter_map(|(w, n)| Some(((*w)?, *n))).collect();
                moving.sort_by(|a, b| a.0.total_cmp(&b.0));
                let mut moving = moving.into_iter().map(|m| m.1);
                let new: Vec<usize> = wish.iter().zip(&row).map(|(w, n)| if w.is_some() { moving.next().unwrap_or(*n) } else { *n }).collect();
                for (k, n) in new.iter().enumerate() {
                    self.pos[*n] = k;
                }
                self.rows[r] = new;
            }
            if self.nodes.len() < 3000 {
                self.swap();
            }
            let now = all(self);
            if now < best.0 {
                best = (now, self.rows.clone());
            }
        }
        self.rows = best.1;
        self.count();
    }

    /// Let neighbours change places where that saves a crossing.
    fn swap(&mut self) {
        let over = |a: &[usize], b: &[usize]| a.iter().map(|x| b.partition_point(|y| y < x)).sum::<usize>();
        for r in 0..self.rows.len() {
            for k in 1..self.rows[r].len() {
                let (a, b) = (self.rows[r][k - 1], self.rows[r][k]);
                let sides = [0, 1].map(|s| (self.beyond(a, s), self.beyond(b, s)));
                let now: usize = sides.iter().map(|(a, b)| over(a, b)).sum();
                let then: usize = sides.iter().map(|(a, b)| over(b, a)).sum();
                if then < now {
                    self.rows[r].swap(k - 1, k);
                    (self.pos[a], self.pos[b]) = (k, k - 1);
                }
            }
        }
    }

    /// Where at its box each line begins and ends: beside each other, in the order of where they lead.
    fn ports(&mut self, lines: &mut [Line]) {
        // For each block, above and below: where to, and which line.
        let mut ends = vec![[vec![], vec![]]; self.nodes.len()];
        for (n, l) in lines.iter().enumerate() {
            match l.back {
                true => {
                    // It turns round beside the box, on the side where it goes on.
                    for (block, node, side) in [(l.from, l.beside[l.beside.len() - 1], 1), (l.to, l.beside[0], 0)] {
                        let right = self.pos[node] > self.pos[block];
                        let far = self.pos[node].abs_diff(self.pos[block]) as f32 / 1e6;
                        ends[block][side].push((if right { f32::MAX.sqrt() * (1.0 - far) } else { -f32::MAX.sqrt() * (1.0 - far) }, n));
                    }
                }
                false => {
                    let (a, b) = (self.links[l.links[0]].ends[1], self.links[l.links[l.links.len() - 1]].ends[0]);
                    ends[l.from][1].push((self.pos[a] as f32, n));
                    ends[l.to][0].push((self.pos[b] as f32, n));
                }
            }
        }
        for (block, sides) in ends.iter_mut().enumerate() {
            for (side, all) in sides.iter_mut().enumerate() {
                all.sort_by(|a, b| a.0.total_cmp(&b.0));
                let step = PORT.min((self.nodes[block].wide - 24.0).max(8.0) / all.len().max(1) as f32);
                for (k, (_, n)) in all.iter().enumerate() {
                    let off = ((k as f32 - (all.len() - 1) as f32 / 2.0) * step).round();
                    let l = &mut lines[*n];
                    match (l.back, side) {
                        (true, _) => l.off[side] = off,
                        (false, 0) => self.links[l.links[l.links.len() - 1]].off[1] = off,
                        (false, _) => self.links[l.links[0]].off[0] = off,
                    }
                }
            }
        }
    }

    fn apart(&self, a: usize, b: usize) -> f32 {
        let (a, b) = (&self.nodes[a], &self.nodes[b]);
        (a.wide + b.wide) / 2.0 + APART[2 - a.block as usize - b.block as usize]
    }

    /// Move every node to the middle of what it is linked to, as far as its neighbours let it.
    fn place(&mut self) {
        for r in 0..self.rows.len() {
            let mut x = 0.0;
            for k in 0..self.rows[r].len() {
                let n = self.rows[r][k];
                x += if k > 0 { self.apart(self.rows[r][k - 1], n) } else { 0.0 };
                self.nodes[n].x = x;
            }
        }
        let rounds = if self.nodes.len() > 20_000 { 10 } else { 24 };
        for round in 0..rounds {
            // First from both sides in turn, and in the end from above, which makes long lines straight.
            let side = if round + 2 >= rounds { 0 } else { round % 2 };
            let count = self.rows.len();
            for k in 0..count {
                self.settle(if side == 0 { k } else { count - 1 - k }, side, round + 2 >= rounds);
            }
        }
        let left = self.nodes.iter().map(|n| n.x - n.wide / 2.0).fold(f32::MAX, f32::min);
        self.nodes.iter_mut().for_each(|n| n.x = (n.x - left).round());
    }

    /// The nearest places to where the nodes of a row want to be that keep their order and distance.
    fn settle(&mut self, r: usize, side: usize, last: bool) {
        // Runs of nodes that touch each other: their first node, how strongly they want where to.
        let mut runs: Vec<(usize, f64, f64)> = vec![];
        let row = &self.rows[r];
        let mut shift = Vec::with_capacity(row.len());
        let mut sum = 0.0f64;
        for (k, &n) in row.iter().enumerate() {
            sum += if k > 0 { self.apart(row[k - 1], n) as f64 } else { 0.0 };
            shift.push(sum);
            let mut to: Vec<f32> = self.by[side][n].iter().map(|l| &self.links[*l]).map(|l| self.nodes[l.ends[side]].x + l.off[side] - l.off[1 - side]).collect();
            to.sort_by(f32::total_cmp);
            let node = &self.nodes[n];
            let straight = !node.block && self.by[side][n].iter().any(|l| !self.nodes[self.links[*l].ends[side]].block);
            let (want, weight) = match to.len() {
                0 => (node.x, 0.05),
                len => ((to[(len - 1) / 2] + to[len / 2]) / 2.0, if straight { if last { 200.0 } else { 8.0 } } else { 1.0 }),
            };
            runs.push((k, (want as f64 - sum) * weight, weight));
            while let [.., a, b] = runs[..] {
                if a.1 / a.2 <= b.1 / b.2 {
                    break;
                }
                runs.pop();
                *runs.last_mut().unwrap() = (a.0, a.1 + b.1, a.2 + b.2);
            }
        }
        for (n, &(start, want, weight)) in runs.iter().enumerate() {
            let end = runs.get(n + 1).map_or(row.len(), |r| r.0);
            for k in start..end {
                self.nodes[self.rows[r][k]].x = (want / weight + shift[k]) as f32;
            }
        }
    }

    fn draw(self, lines: Vec<Line>, sizes: &[At]) -> Plan {
        let count = self.rows.len();
        let high: Vec<f32> = self.rows.iter().map(|r| r.iter().filter(|n| self.nodes[**n].block).map(|n| sizes[*n][1]).fold(0.0, f32::max)).collect();
        // What runs in the space above each row, and in the one below the last.
        let mut wires: Vec<Vec<Wire>> = vec![vec![]; count + 1];
        let mut paths: Vec<Vec<f32>> = vec![];
        for (n, l) in lines.iter().enumerate() {
            let mut xs = vec![];
            let mut wire = |gap: usize, x: [f32; 2], above: [bool; 2]| wires[gap].push(Wire { line: n, x, above, track: 0 });
            if l.back {
                let (top, low) = (l.beside[0], l.beside[l.beside.len() - 1]);
                let (a, b) = (self.nodes[l.from].x + l.off[1], self.nodes[l.to].x + l.off[0]);
                let mut x = self.nodes[low].x;
                xs.extend([a, x]);
                wire(self.nodes[low].layer + 1, [a, x], [true, true]);
                for &m in l.beside.iter().rev().skip(1) {
                    let to = near(x, self.nodes[m].x);
                    wire(self.nodes[m].layer + 1, [x, to], [false, true]);
                    x = to;
                    xs.push(x);
                }
                wire(self.nodes[top].layer, [x, b], [false, false]);
                xs.push(b);
            } else {
                let mut x = self.nodes[l.from].x + self.links[l.links[0]].off[0];
                xs.push(x);
                for &k in &l.links {
                    let link = &self.links[k];
                    let to = &self.nodes[link.ends[1]];
                    let to = if to.block { to.x + link.off[1] } else { near(x, to.x) };
                    wire(self.nodes[link.ends[1]].layer, [x, to], [true, false]);
                    x = to;
                    xs.push(x);
                }
            }
            paths.push(xs);
        }
        let mut tracks = vec![0; count + 1];
        for (gap, all) in wires.iter_mut().enumerate() {
            tracks[gap] = assign(all);
        }
        let room = |gap: usize| match tracks[gap] {
            0 if gap == 0 || gap == count => 0.0,
            n => 2.0 * MARGIN + n.max(1) as f32 * TRACK,
        };
        let mut tops = vec![0.0; count + 1];
        let mut y = 0.0;
        for r in 0..=count {
            y += room(r);
            tops[r] = y;
            y += high.get(r).copied().unwrap_or(0.0);
        }
        let track = |gap: usize, n: usize| tops[gap] - room(gap) + MARGIN + n as f32 * TRACK + (TRACK / 2.0).round();
        let mut heights: Vec<Vec<f32>> = vec![vec![]; lines.len()];
        // A line that leads down goes through the gaps in order, and one that leads back the other way round.
        for (gap, all) in wires.iter().enumerate() {
            for w in all {
                heights[w.line].push(track(gap, w.track));
            }
        }
        let mut wide = self.nodes.iter().map(|n| n.x + n.wide / 2.0).fold(0.0, f32::max);
        let edges = lines
            .iter()
            .enumerate()
            .map(|(n, l)| {
                let (a, b) = (l.from, l.to);
                let mut ys = std::mem::take(&mut heights[n]);
                if l.back {
                    ys.reverse();
                }
                let xs = &paths[n];
                let mut path = vec![[xs[0], tops[self.nodes[a].layer] + sizes[a][1]]];
                for (k, y) in ys.into_iter().enumerate() {
                    if xs[k] != xs[k + 1] {
                        path.extend([[xs[k], y], [xs[k + 1], y]]);
                    }
                }
                path.push([xs[xs.len() - 1], tops[self.nodes[b].layer]]);
                wide = xs.iter().fold(wide, |w, x| w.max(*x));
                Edge { from: a, to: b, way: l.way, back: l.back, path }
            })
            .collect();
        let at = (0..sizes.len()).map(|n| [(self.nodes[n].x - sizes[n][0] / 2.0).ceil().max(0.0), tops[self.nodes[n].layer]]).collect();
        Plan { at, size: [wide, y], edges }
    }
}

/// A bend of a pixel or two is no bend.
fn near(from: f32, to: f32) -> f32 {
    if (from - to).abs() <= 4.0 { from } else { to }
}

/// The part of a line in the space between two rows.
#[derive(Clone)]
struct Wire {
    line: usize,
    x: [f32; 2],
    /// Whether each end comes from the row above.
    above: [bool; 2],
    track: usize,
}

/// Give each its own height. Returns how many are needed.
fn assign(all: &mut [Wire]) -> usize {
    let bent: Vec<usize> = (0..all.len()).filter(|n| all[*n].x[0] != all[*n].x[1]).collect();
    // From left to right the last one goes highest, and the other way round the first, so that lines that
    // go the same way do not cross.
    let mut order = bent.clone();
    order.sort_by(|a, b| {
        let key = |n: usize| {
            let [from, to] = all[n].x;
            if to > from { (0, -from) } else { (1, from) }
        };
        let (a, b) = (key(*a), key(*b));
        a.0.cmp(&b.0).then(a.1.total_cmp(&b.1))
    });
    let ends = |w: &Wire, above: bool| (0..2).filter(|k| w.above[*k] == above).map(|k| w.x[k]).collect::<Vec<_>>();
    // One that comes down where another goes on down has to turn off above it.
    let before = |a: usize, b: usize| ends(&all[a], true).iter().any(|x| ends(&all[b], false).iter().any(|y| (x - y).abs() < 4.0));
    let small = bent.len() < 400;
    let mut left: Vec<usize> = order.iter().map(|n| if small { order.iter().filter(|m| *m != n && before(**m, *n)).count() } else { 0 }).collect();
    let mut open: Vec<bool> = vec![true; order.len()];
    let mut least = vec![0; order.len()];
    let mut used: Vec<Vec<[f32; 2]>> = vec![];
    let mut tracks = vec![0; all.len()];
    for _ in 0..order.len() {
        // If they wait for each other in a circle, one of them has to give in.
        let k = (0..order.len()).find(|k| open[*k] && left[*k] == 0).or_else(|| open.iter().position(|o| *o)).unwrap_or(0);
        open[k] = false;
        let n = order[k];
        let [a, b] = all[n].x;
        let span = [a.min(b) - 5.0, a.max(b) + 5.0];
        let t = (least[k]..).find(|t| used.get(*t).is_none_or(|u| u.iter().all(|s| span[1] < s[0] || s[1] < span[0]))).unwrap_or(0);
        used.resize(used.len().max(t + 1), vec![]);
        used[t].push(span);
        tracks[n] = t;
        if small {
            for m in (0..order.len()).filter(|m| open[*m] && before(n, order[*m])) {
                left[m] -= 1;
                least[m] = least[m].max(t + 1);
            }
        }
    }
    all.iter_mut().zip(tracks).for_each(|(w, t)| w.track = t);
    used.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::re::image::{self, Arch};

    fn code(b: &[u8]) -> Graph {
        let mode = Mode { arch: Arch::X64, thumb: false };
        Graph::read(&Snapshot::from_vec(b.to_vec()), None, mode, 0).unwrap()
    }

    fn shape(g: &Graph) -> Vec<(u64, Vec<(usize, Way)>)> {
        g.blocks.iter().map(|b| (b.range().start, b.out.clone())).collect()
    }

    /// What has to hold for every drawing.
    #[track_caller]
    fn sound(g: &Graph, sizes: &[At], p: &Plan) {
        let boxes: Vec<[f32; 4]> = p.at.iter().zip(sizes).map(|(a, s)| [a[0], a[1], a[0] + s[0], a[1] + s[1]]).collect();
        let over = |a: &[f32; 4], b: &[f32; 4]| a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3];
        for (n, a) in boxes.iter().enumerate() {
            assert!(a[0] >= 0.0 && a[1] >= 0.0 && a[2] <= p.size[0] + 1.0 && a[3] <= p.size[1] + 1.0, "box {n} is outside: {a:?} of {:?}", p.size);
            assert!(boxes[n + 1..].iter().all(|b| !over(a, b)), "box {n} lies over another");
        }
        assert_eq!(p.edges.len(), g.blocks.iter().map(|b| b.out.len()).sum::<usize>());
        for e in &p.edges {
            let (a, b) = (boxes[e.from], boxes[e.to]);
            let (first, last) = (e.path[0], e.path[e.path.len() - 1]);
            assert!(first[1] == a[3] && first[0] > a[0] && first[0] < a[2], "{e:?} does not begin at {a:?}");
            assert!(last[1] == b[1] && last[0] > b[0] && last[0] < b[2], "{e:?} does not end at {b:?}");
            assert!(e.path[e.path.len() - 2][1] < last[1], "{e:?} does not arrive from above");
            for w in e.path.windows(2) {
                assert!(w[0][0] == w[1][0] || w[0][1] == w[1][1], "{e:?} is not straight");
                let line = [w[0][0].min(w[1][0]), w[0][1].min(w[1][1]) + 0.5, w[0][0].max(w[1][0]) + 0.1, w[0][1].max(w[1][1]) - 0.5];
                assert!(boxes.iter().all(|b| !over(&line, b)), "{e:?} runs through a box");
            }
        }
    }

    #[test]
    fn a_choice_and_a_loop() {
        // 0: test ecx, ecx / 2: je 7 / 4: inc eax / 6: nop / 7: dec ecx / 9: jne 0 / b: ret
        let g = code(&[0x85, 0xC9, 0x74, 0x03, 0xFF, 0xC0, 0x90, 0xFF, 0xC9, 0x75, 0xF5, 0xC3]);
        assert_eq!(shape(&g), [(0, vec![(2, Way::Taken), (1, Way::Falls)]), (4, vec![(2, Way::Always)]), (7, vec![(0, Way::Taken), (3, Way::Falls)]), (11, vec![])]);
        assert_eq!(g.find(5), Some((1, 0)));
        assert_eq!(g.find(6), Some((1, 1)));
        assert_eq!(g.find(12), None);
        let sizes = [[200.0, 40.0], [120.0, 40.0], [160.0, 40.0], [80.0, 20.0]];
        let p = plan(&g, &sizes).unwrap();
        sound(&g, &sizes, &p);
        let back: Vec<_> = p.edges.iter().filter(|e| e.back).map(|e| (e.from, e.to)).collect();
        assert_eq!(back, [(2, 0)], "only the loop leads up");
        assert!(p.at[0][1] < p.at[1][1] && p.at[1][1] < p.at[2][1] && p.at[2][1] < p.at[3][1], "it reads from top to bottom: {:?}", p.at);
    }

    #[test]
    fn a_loop_of_one_block() {
        // dec ecx / jne 0 / ret
        let g = code(&[0xFF, 0xC9, 0x75, 0xFC, 0xC3]);
        assert_eq!(shape(&g), [(0, vec![(0, Way::Taken), (1, Way::Falls)]), (4, vec![])]);
        let sizes = [[100.0, 40.0], [60.0, 20.0]];
        sound(&g, &sizes, &plan(&g, &sizes).unwrap());
    }

    #[test]
    fn nothing_and_nonsense() {
        let mode = Mode { arch: Arch::X64, thumb: false };
        assert_eq!(Graph::read(&Snapshot::from_vec(vec![]), None, mode, 0).unwrap_err(), Failed::NoFunction);
        assert_eq!(plan(&Graph::default(), &[]), None);
    }

    /// Any graph at all can be drawn, also one that no compiler would make.
    #[test]
    fn drawings_are_sound() {
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        for round in 0..300 {
            let n = 1 + next(if round < 250 { 14 } else { 90 });
            let mut g = Graph { blocks: vec![Block::default(); n], first: 0, range: 0..0 };
            for b in 0..n {
                let ways = if next(12) == 0 { 9 } else { 3 };
                for _ in 0..next(ways) {
                    // Mostly on, sometimes back.
                    let to = if next(4) == 0 { next(n) } else { (b + 1 + next(4)).min(n - 1) };
                    if g.blocks[b].out.iter().all(|o| o.0 != to) {
                        g.blocks[b].out.push((to, Way::Always));
                    }
                }
            }
            let sizes: Vec<At> = (0..n).map(|_| [(60 + next(400)) as f32, (20 + 20 * next(12)) as f32]).collect();
            let p = plan(&g, &sizes).unwrap();
            sound(&g, &sizes, &p);
            assert_eq!(p, plan(&g, &sizes).unwrap(), "the same function always looks the same");
        }
    }

    /// Functions of a real program: this one.
    #[test]
    fn real_functions() {
        let exe = std::fs::read(std::env::current_exe().unwrap()).unwrap();
        let snap = Snapshot::from_vec(exe);
        let image = image::parse(&snap.all()).map(Arc::new).unwrap();
        let mode = Mode { arch: image.arch, thumb: false };
        let text = image.sections.iter().find(|s| s.exec).unwrap().range();
        let (mut most, mut switches, mut slowest, mut drawn) = (0, 0, std::time::Duration::ZERO, 0);
        for k in 0..400u64 {
            let at = text.start + (text.end - text.start) / 400 * k;
            let Ok(g) = Graph::read(&snap, Some(&image), mode, at) else { continue };
            let sizes: Vec<At> = g.blocks.iter().map(|b| [300.0, 20.0 * b.insns.len() as f32 + 10.0]).collect();
            let start = std::time::Instant::now();
            let Some(p) = plan(&g, &sizes) else { continue };
            slowest = slowest.max(start.elapsed());
            if g.blocks.len() < 400 {
                sound(&g, &sizes, &p);
            }
            (most, drawn) = (most.max(g.blocks.len()), drawn + 1);
            switches += g.blocks.iter().filter(|b| b.out.iter().any(|o| o.1 == Way::Case)).count();
        }
        println!("{drawn} drawn, {most} blocks at most, {switches} switches, {slowest:?} for the slowest");
        assert!(drawn > 300 && most > 20 && switches > 0, "{drawn} drawn, {most} blocks at most, {switches} switches");
    }
}
