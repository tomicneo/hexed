//! Finding modules by their tables, where no headers say that there is one: in memory where
//! they were wiped, or in a file that lost its start.
//!
//! A table of offsets proves what it counts from. Taken from the right place its entries lead to
//! the beginnings of names and functions, taken from any other place they do not.
use super::land::{Kind, ascii, padded, printable, surprise};
use crate::{
    core::jobs::Token,
    re::{
        image::{Arch, Image, Module, Region, Section, Symbol, SymbolKind},
        sym::Source,
        types::Env,
    },
};
use rayon::prelude::*;
use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    ops::Range,
};

/// What `Image::format` says about a module put together from its tables.
pub const FORMAT: &str = "Module without headers";
/// Bytes looked at.
const LIMIT: u64 = 256 << 20;
/// Sections start on this many bytes in files.
const ALIGN: i64 = 0x200;
/// Sections start on this many bytes in memory.
const PAGE: i64 = 0x1000;
/// Entries of a table that vote.
const VOTERS: usize = 128;
const MIN_FUNCTIONS: usize = 12;
/// Bits of evidence that make a claim: one wrong in a million.
const CERTAIN: f64 = 20.0;

/// Steps that the search for tables of one kind may take, about a second's worth. Real files need a
/// hundredth of it.
const WORK: usize = 1 << 27;

/// How much of that is left.
struct Budget<'a> {
    left: Cell<usize>,
    token: &'a Token,
}

impl<'a> Budget<'a> {
    fn new(token: &'a Token) -> Self {
        Self { left: Cell::new(WORK), token }
    }
    /// Whether to take so many steps more. Once it says no, it does so for good.
    fn allows(&self, steps: usize) -> bool {
        self.left.set(self.left.get().saturating_sub(steps));
        self.left.get() > 0 && !self.token.cancelled()
    }
}

/// One bit per byte.
struct Bits(Vec<u64>);

impl Bits {
    fn of(len: usize, set: impl Fn(Range<usize>, &mut dyn FnMut(usize)) + Sync) -> Self {
        const PART: usize = 1 << 14;
        let mut words = vec![0u64; len.div_ceil(64)];
        words.par_chunks_mut(PART).enumerate().for_each(|(k, words)| {
            let start = k * PART * 64;
            set(start..(start + words.len() * 64).min(len), &mut |i| words[(i - start) / 64] |= 1 << (i % 64));
        });
        Self(words)
    }
    fn has(&self, at: i64) -> bool {
        usize::try_from(at).ok().and_then(|i| self.0.get(i / 64).map(|w| w >> (i % 64) & 1 == 1)).unwrap_or(false)
    }
}

/// Places of one stretch of bytes that offsets counted from `delta` lead to.
#[derive(Clone, Debug)]
struct Proof {
    /// Added to an offset it gives the place.
    delta: i64,
    /// The places it is proven for.
    from: usize,
    to: usize,
    /// So many entries agree, and what they lead to.
    count: usize,
    what: &'static str,
}

/// A directory found by its shape.
struct Directory {
    name: &'static str,
    at: usize,
    len: usize,
}

struct Bytes<'a> {
    b: &'a [u8],
    text: Bits,
    code: Bits,
}

impl Bytes<'_> {
    fn u16(&self, at: usize) -> Option<u64> {
        Some(u16::from_le_bytes(self.b.get(at..at + 2)?.try_into().ok()?) as u64)
    }
    fn u32(&self, at: usize) -> Option<u64> {
        Some(u32::from_le_bytes(self.b.get(at..at + 4)?.try_into().ok()?) as u64)
    }
    /// The place an offset leads to.
    fn place(&self, offset: u64, delta: i64) -> Option<usize> {
        usize::try_from(offset as i64 + delta).ok().filter(|&p| p < self.b.len())
    }
    fn name(&self, at: usize) -> Option<&[u8]> {
        let b = &self.b[at..(at + 512).min(self.b.len())];
        ascii(b).map(|n| &b[..n])
    }

    /// The one start from which most `offsets` hit. None if there is no such, or a second that
    /// does nearly as well.
    fn vote(&self, offsets: &[u64], budget: &Budget, hit: impl Fn(i64) -> bool + Sync) -> Option<(i64, usize)> {
        let step = offsets.len().div_ceil(VOTERS).max(1);
        let voters: Vec<i64> = offsets.iter().step_by(step).map(|&v| v as i64).collect();
        let (low, high) = (*voters.iter().min()?, *voters.iter().max()?);
        // Every fourth first, which rules out nearly all.
        let few: Vec<i64> = voters.iter().step_by(voters.len().div_ceil(16)).copied().collect();
        let first = -(high / ALIGN);
        let steps = ((self.b.len() as i64 - low) / ALIGN + 1 - first).max(0) as usize;
        if !budget.allows(steps * few.len()) {
            return None;
        }
        let mut best: Vec<(usize, i64)> = (0..steps)
            .into_par_iter()
            // Thousands of short votes would each wait for the slowest thread of a busy machine.
            .with_min_len(1 << 14)
            .map(|k| (first + k as i64) * ALIGN)
            .filter(|d| few.iter().filter(|&&v| hit(v + d)).count() * 3 >= few.len())
            .map(|d| (voters.iter().filter(|&&v| hit(v + d)).count(), d))
            .collect();
        best.sort_unstable_by_key(|&(n, d)| (std::cmp::Reverse(n), d));
        let &(n, delta) = best.first().filter(|b| b.0 * 2 >= voters.len())?;
        best.get(1).is_none_or(|b| b.0 * 3 < n * 2).then_some((delta, n * step))
    }

    /// Export directories: counts that fit each other, and names that are sorted. Nearly every linker
    /// puts the tables right behind the directory. Only if there is no such one, others are tried.
    fn exports(&self, proofs: &mut Vec<Proof>, found: &mut Vec<Directory>, token: &Token) {
        for near in [true, false] {
            if found.is_empty() {
                self.exports_at(near, proofs, found, &Budget::new(token));
            }
        }
    }

    fn exports_at(&self, near: bool, proofs: &mut Vec<Proof>, found: &mut Vec<Directory>, budget: &Budget) {
        for at in (0..self.b.len().saturating_sub(40)).step_by(4) {
            let f = |i: usize| self.u32(at + i * 4).unwrap_or(0);
            let (functions, names) = (f(5), f(6));
            if f(0) != 0 || names == 0 || names > functions || functions > 0xFFFF || f(4) > 0xFFFF {
                continue;
            }
            let (own, eat, list, ordinals) = (f(3), f(7), f(8), f(9));
            if [own, eat, list, ordinals].iter().any(|v| !(0x40..1 << 31).contains(v)) || eat == list || list == ordinals {
                continue;
            }
            // The check of a table reads up to 512 names.
            let fits = |d: i64| budget.allows(512) && self.sorted(own, list, ordinals, names, functions, d);
            let delta = if near {
                Some((at + 40) as i64 - eat as i64).filter(|&d| fits(d))
            } else {
                let from = -(own as i64 / ALIGN);
                let deltas = from..self.b.len() as i64 / ALIGN;
                if !budget.allows(deltas.clone().count()) {
                    return;
                }
                deltas.map(|k| k * ALIGN).find(|&d| self.text.has(own as i64 + d) && fits(d))
            };
            let Some(delta) = delta else { continue };
            let end = [eat + functions * 4, list + names * 4, ordinals + names * 2, own + 1].into_iter().max().and_then(|e| self.place(e - 1, delta));
            let last = (0..names as usize).filter_map(|i| self.u32((list as i64 + delta) as usize + i * 4).and_then(|v| self.place(v, delta))).max();
            let to = end.max(last).map_or(at + 40, |e| e + 1).max(at + 40);
            proofs.push(Proof { delta, from: at, to, count: names as usize, what: "names" });
            // What the linker counts into the directory: everything up to the last name.
            found.push(Directory { name: "Export directory", at, len: to - at });
            let Some(table) = self.place(eat, delta) else { continue };
            let inside = |v: u64| v >= (at as i64 - delta) as u64 && v < (to as i64 - delta) as u64;
            let list: Vec<u64> = (0..functions as usize).filter_map(|i| self.u32(table + i * 4)).filter(|&v| v != 0 && !inside(v)).collect();
            self.functions(&list, proofs, budget);
        }
    }

    fn sorted(&self, own: u64, list: u64, ordinals: u64, names: u64, functions: u64, delta: i64) -> bool {
        let (Some(own), Some(list), Some(ordinals)) = (self.place(own, delta), self.place(list, delta), self.place(ordinals, delta)) else { return false };
        // Every one of up to 512, spread over the table.
        let step = names.div_ceil(512) as usize;
        let mut last: &[u8] = &[];
        self.name(own).is_some()
            && (0..names as usize).step_by(step).all(|i| {
                let name = self.u32(list + i * 4).and_then(|v| self.place(v, delta)).filter(|&p| p == 0 || !printable(self.b[p - 1])).and_then(|p| self.short(p));
                let ok = name.is_some_and(|n| n > last) && self.u16(ordinals + i * 2).is_some_and(|o| o < functions);
                last = name.unwrap_or(&[]);
                ok
            })
    }

    /// A name of any length.
    fn short(&self, at: usize) -> Option<&[u8]> {
        let b = &self.b[at..(at + 4096).min(self.b.len())];
        let n = b.iter().position(|&c| c == 0)?;
        (n > 0 && b[..n].iter().all(|&c| printable(c))).then(|| &b[..n])
    }

    /// The places that sorted or unsorted `offsets` lead to, as long as they hit. Those in another
    /// section miss, but for one now and then.
    fn reach(&self, offsets: &[u64], delta: i64, hit: impl Fn(i64) -> bool) -> Range<usize> {
        let mut places: Vec<(usize, bool)> = offsets.iter().filter_map(|&v| self.place(v, delta)).map(|p| (p, hit(p as i64))).collect();
        places.sort_unstable();
        // Of eight side by side half have to hit.
        let sure = |w: &&[(usize, bool)]| w.iter().filter(|p| p.1).count() * 2 >= w.len();
        let n = places.len().clamp(1, 8);
        let first = places.windows(n).find(sure).and_then(|w| w.iter().find(|p| p.1));
        let last = places.windows(n).rev().find(sure).and_then(|w| w.iter().rfind(|p| p.1));
        first.map_or(0, |p| p.0)..last.map_or(0, |p| p.0 + 1)
    }

    fn functions(&self, list: &[u64], proofs: &mut Vec<Proof>, budget: &Budget) {
        if list.len() < MIN_FUNCTIONS {
            return;
        }
        if let Some((delta, count)) = self.vote(list, budget, |p| self.code.has(p)) {
            let r = self.reach(list, delta, |p| self.code.has(p));
            proofs.push(Proof { delta, from: r.start, to: r.end, count: count.min(list.len()), what: "functions" });
        }
    }

    /// The function table of x64: begin, end and unwind data, in order of address.
    fn unwind(&self, proofs: &mut Vec<Proof>, found: &mut Vec<Directory>, token: &Token) {
        let entry = |at: usize| Some((self.u32(at)?, self.u32(at + 4)?, self.u32(at + 8)?));
        let follows = |a: (u64, u64, u64), b: (u64, u64, u64)| a.0 >= 0x200 && a.0 < a.1 && a.1 - a.0 < 1 << 22 && b.0 >= a.1 && b.0 - a.1 < 1 << 20 && b.1 > b.0 && a.2 >= 0x200 && a.2 & 3 <= 1;
        let budget = &Budget::new(token);
        let mut at = 0;
        while at + 24 <= self.b.len() {
            let mut end = at;
            while let (Some(a), Some(b)) = (entry(end), entry(end + 12)) && follows(a, b) {
                end += 12;
            }
            let n = (end - at) / 12;
            if n < 2 * MIN_FUNCTIONS {
                at += 4;
                continue;
            }
            if !budget.allows(n) {
                return;
            }
            let end = end + 12;
            let entries: Vec<(u64, u64, u64)> = (at..end).step_by(12).filter_map(entry).collect();
            let before = proofs.len();
            self.functions(&entries.iter().map(|e| e.0).collect::<Vec<_>>(), proofs, budget);
            if proofs.len() > before {
                if let Some(p) = proofs.last_mut() {
                    // Up to the end of the last one in the same section.
                    let last = entries.iter().rev().find(|e| self.place(e.0, p.delta).is_some_and(|a| a < p.to));
                    p.to = p.to.max(last.and_then(|e| self.place(e.1, p.delta)).unwrap_or(0));
                }
                let mut infos: Vec<u64> = entries.iter().map(|e| e.2 & !3).collect();
                infos.sort_unstable();
                infos.dedup();
                let info = |p: i64| self.unwinds(p);
                if infos.len() >= 2 * MIN_FUNCTIONS && let Some((delta, count)) = self.vote(&infos, budget, info) {
                    let r = self.reach(&infos, delta, info);
                    proofs.push(Proof { delta, from: r.start, to: r.end + 3, count: count.min(infos.len()), what: "unwind records" });
                    found.push(Directory { name: "Exception directory", at, len: end - at });
                }
            }
            at = end;
        }
    }

    /// Whether an unwind record may be at `at`: version 1 to 3, known flags, and codes that end with
    /// none left over.
    fn unwinds(&self, at: i64) -> bool {
        usize::try_from(at).ok().and_then(|p| self.b.get(p..p + 4)).is_some_and(|h| matches!(h[0] & 7, 1..=3) && h[0] >> 3 <= 4 && h[2] < 128 && (h[2] > 0 || h[1] == 0 || h[0] >> 3 != 0))
    }

    /// The type information of MSVC on x64 holds its own offset.
    fn locators(&self, proofs: &mut Vec<Proof>) {
        let mut votes: HashMap<i64, Proof> = HashMap::new();
        for at in (0..self.b.len().saturating_sub(24)).step_by(4) {
            let f = |i: usize| self.u32(at + i * 4).unwrap_or(0);
            if f(0) != 1 || f(1) > 0xFFFF || f(2) > 0xFFFF || [f(3), f(4), f(5)].iter().any(|&v| !(0x200..1 << 31).contains(&v)) {
                continue;
            }
            let delta = at as i64 - f(5) as i64;
            if delta % ALIGN == 0 {
                let p = votes.entry(delta).or_insert(Proof { delta, from: at, to: at, count: 0, what: "class descriptions" });
                (p.to, p.count) = (at + 24, p.count + 1);
            }
        }
        proofs.extend(votes.into_values().filter(|p| p.count >= 4));
    }

    /// The resources that the directory at `root` leads to: type, offset and length. None if it is no
    /// such directory: the root leads to types, those to names, those to languages.
    fn leaves(&self, root: usize, budget: &Budget) -> Option<Vec<(u64, u64, u64)>> {
        // Entries of the directory at `at`: number and where it leads. The upper bit means a name or a directory.
        let list = |at: usize| -> Option<Vec<(u64, u64)>> {
            let at = root + at;
            let n = self.u16(at + 12)? as usize + self.u16(at + 14)? as usize;
            if self.u32(at)? != 0 || !(1..=4096).contains(&n) || !budget.allows(n) {
                return None;
            }
            (0..n).map(|i| Some((self.u32(at + 16 + i * 8)?, self.u32(at + 20 + i * 8)?))).collect()
        };
        let types = list(0)?;
        // Names come first, in the order of their letters.
        if !types.windows(2).all(|w| w[0].0 >> 31 == 1 || w[0].0 < w[1].0) {
            return None;
        }
        // No two entries share a directory.
        let mut seen = HashSet::new();
        let mut next = |v: u64| list((v >> 31 == 1 && seen.insert(v)).then_some((v & 0x7FFF_FFFF) as usize)?);
        let mut leaves = vec![];
        for (kind, to) in types {
            for (_, to) in next(to)? {
                for (_, to) in next(to)? {
                    let at = root + to as usize;
                    let (Some(rva), Some(len), Some(0)) = (self.u32(at), self.u32(at + 4), self.u32(at + 12)) else { return None };
                    leaves.push((kind, rva, len));
                }
            }
        }
        Some(leaves)
    }

    /// The resources, which have a section of their own. What some of them start with is known, and
    /// that proves the place.
    fn resources(&self, proofs: &mut Vec<Proof>, found: &mut Vec<Directory>, token: &Token) {
        let budget = &Budget::new(token);
        for root in (0..self.b.len()).step_by(ALIGN as usize) {
            let Some(leaves) = self.leaves(root, budget) else { continue };
            let begins = |kind: u64, at: usize| -> Option<bool> {
                let b = self.b.get(at..at + 38)?;
                Some(match kind {
                    3 => b.starts_with(&[40, 0, 0, 0]) || b.starts_with(b"\x89PNG"),
                    14 => b.starts_with(&[0, 0, 1, 0]),
                    16 => b[6..].iter().step_by(2).take(15).eq(b"VS_VERSION_INFO"),
                    24 => b.starts_with(b"<") || b.starts_with(b"\xEF\xBB\xBF"),
                    _ => return None,
                })
            };
            let Some(low) = leaves.iter().map(|l| l.1).min() else { continue };
            let page = PAGE as u64;
            if !budget.allows(256 * leaves.len()) {
                return;
            }
            let mut fits = (low.saturating_sub(1 << 20) / page..=low / page).filter_map(|k| {
                let delta = root as i64 - (k * page) as i64;
                let told: Vec<bool> = leaves.iter().filter_map(|&(kind, rva, _)| begins(kind, self.place(rva, delta)?)).collect();
                (!told.is_empty() && told.iter().all(|&t| t)).then_some(delta)
            });
            if let (Some(delta), None) = (fits.next(), fits.next()) {
                let to = leaves.iter().filter_map(|&(_, rva, len)| Some(self.place(rva, delta)? + len as usize)).max().unwrap_or(root);
                proofs.push(Proof { delta, from: root, to: to.min(self.b.len()), count: leaves.len(), what: "resources" });
                found.push(Directory { name: "Resource directory", at: root, len: to.min(self.b.len()) - root });
            }
        }
    }

    /// Import descriptors in `range`, table by table.
    fn descriptors(&self, range: Range<usize>, token: &Token) -> impl Iterator<Item = (usize, Vec<[u64; 5]>)> {
        let row = |at: usize| Some([self.u32(at)?, self.u32(at + 4)?, self.u32(at + 8)?, self.u32(at + 12)?, self.u32(at + 16)?]);
        let fits = |r: &[u64; 5]| r[3] >= 0x200 && r[4] >= 0x200 && r[3] < 1 << 31 && r[4] < 1 << 31 && r[0] < 1 << 31 && matches!(r[2], 0 | 0xFFFF_FFFF) && r[3] != r[4] && r[0] != r[3];
        // Rows behind the first of a table do not start one. A row has five places to start at.
        let mut done = [0; 5];
        range.step_by(4).filter_map(move |at| {
            let done = &mut done[at / 4 % 5];
            if at < *done || token.cancelled() {
                return None;
            }
            let rows: Vec<_> = (0..4096).map_while(|i| row(at + i * 20)).take_while(fits).collect();
            *done = at + rows.len() * 20;
            (!rows.is_empty() && row(*done) == Some([0; 5])).then_some((at, rows))
        })
    }

    /// Directories that are missing, where the start of the module is known: small ones, and those
    /// that lead to nothing that could prove a place.
    fn complete(&self, delta: i64, range: Range<usize>, found: &mut Vec<Directory>, token: &Token) {
        let has = |found: &[Directory], name: &str| found.iter().any(|d| d.name == name);
        let text = |offset: u64| self.place(offset, delta).is_some_and(|p| self.name(p).is_some());
        let inside = |offset: u64, len: u64| self.place(offset, delta).is_some_and(|p| p >= range.start && p as u64 + len <= range.end as u64);
        let steps = |size: usize, by: usize| (range.start..range.end.saturating_sub(size)).step_by(by);
        if !has(found, "Export directory") {
            let one = steps(40, 4).find_map(|at| {
                let f = |i: usize| self.u32(at + i * 4).unwrap_or(0);
                let (own, functions, names, eat, list, ordinals) = (f(3), f(5), f(6), f(7), f(8), f(9));
                let counts = f(0) == 0 && functions <= 0xFFFF && names <= functions && f(4) <= 0xFFFF;
                let tables = || inside(eat, functions * 4) && (names == 0 || inside(list, names * 4) && inside(ordinals, names * 2) && self.sorted(own, list, ordinals, names, functions, delta));
                // Without names the table has to be in its usual place.
                let near = || names > 0 || eat as i64 + delta == at as i64 + 40;
                let end = || [eat + functions * 4, list + names * 4, ordinals + names * 2, own + self.name(self.place(own, delta)?)?.len() as u64 + 1].into_iter().max();
                let last = |i: u64| self.u32((list as i64 + delta) as usize + i as usize * 4).and_then(|v| Some(v + self.short(self.place(v, delta)?)?.len() as u64 + 1));
                (counts && text(own) && tables() && near()).then(|| Some((at, end()?.max((0..names).filter_map(last).max().unwrap_or(0)))))?
            });
            found.extend(one.and_then(|(at, end)| Some(Directory { name: "Export directory", at, len: (self.place(end - 1, delta)? + 1).checked_sub(at)? })));
        }
        if !has(found, "Import directory") {
            let one = self.descriptors(range.clone(), token).find_map(|(at, rows)| {
                let good = |r: &[u64; 5]| text(r[3]) && inside(r[4], 4) && (r[0] == 0 || inside(r[0], 4));
                // The first name or number of each library.
                let wanted = |r: &[u64; 5]| r[0] != 0 && self.place(r[0], delta).and_then(|p| self.u32(p)).is_some_and(|v| v >> 31 == 1 || v < 0x1_0000 || text(v + 2));
                (rows.iter().all(good) && rows.iter().any(wanted)).then_some((at, rows.len()))
            });
            found.extend(one.map(|(at, n)| Directory { name: "Import directory", at, len: (n + 1) * 20 }));
        }
        if !has(found, "Resource directory") {
            let budget = Budget::new(token);
            // The data lies behind the directories.
            let good = |root: usize, l: &[(u64, u64, u64)]| !l.is_empty() && l.iter().all(|&(_, rva, len)| inside(rva, len) && rva as i64 + delta > root as i64);
            let one = steps(16, PAGE as usize).find_map(|root| {
                let l = self.leaves(root, &budget).filter(|l| good(root, l))?;
                let end = l.iter().filter_map(|&(_, rva, len)| Some(self.place(rva, delta)? + len as usize)).max()?;
                Some(Directory { name: "Resource directory", at: root, len: end - root })
            });
            found.extend(one);
        }
        // Functions in order, each with a record. The longest table is it.
        let entry = |at: usize| Some((self.u32(at)?, self.u32(at + 4)?, self.u32(at + 8)?));
        let good = |e: (u64, u64, u64)| e.0 < e.1 && inside(e.0, e.1 - e.0) && e.2 & 2 == 0 && (e.2 & 1 == 1 || self.unwinds(e.2 as i64 + delta));
        let mut best = (0, 0);
        let mut at = range.start;
        while at + 12 <= range.end {
            let mut last = 0;
            let n = (0..).map_while(|i| entry(at + i * 12)).take_while(|&e| good(e) && e.0 >= last && { last = e.1; true }).count();
            if n > best.0 {
                best = (n, at);
            }
            at += if n < 4 { 4 } else { n * 12 };
        }
        if best.0 >= 4 {
            found.retain(|d| d.name != "Exception directory");
            found.push(Directory { name: "Exception directory", at: best.1, len: best.0 * 12 });
        }
    }

    /// Import descriptors, by the libraries they name. Gives the width of an address.
    fn imports(&self, proofs: &mut Vec<Proof>, found: &mut Vec<Directory>, token: &Token) -> Option<bool> {
        let budget = &Budget::new(token);
        let mut libraries: Vec<usize> = memchr::memmem::find_iter(self.b, b".")
            .filter(|&i| self.b.get(i + 1..i + 5).is_some_and(|e| [&b"dll\0"[..], b"DLL\0", b"exe\0", b"sys\0", b"drv\0"].contains(&e)))
            .filter_map(|i| (i.saturating_sub(64)..i).rev().take_while(|&k| printable(self.b[k])).last())
            .collect();
        libraries.dedup();
        let mut wide = None;
        for (at, rows) in self.descriptors(0..self.b.len(), token) {
            let n = rows.len();
            let named = |d: i64| rows.iter().all(|r| self.place(r[3], d).is_some_and(|p| libraries.binary_search(&p).is_ok()));
            let thunks = |d: i64, size: usize| -> usize {
                if !budget.allows(4096) {
                    return 0;
                }
                rows.iter()
                    .take(16)
                    .map(|r| {
                        let Some(p) = self.place(if r[0] != 0 { r[0] } else { r[4] }, d) else { return 0 };
                        let value = |i: usize| self.b.get(p + i * size..p + (i + 1) * size).map(|b| b.iter().rev().fold(0u64, |v, &x| v << 8 | x as u64));
                        // A name or a number. Two narrow entries read as one are neither.
                        let ordinal = 1 << (size * 8 - 1);
                        let fits = |v: &u64| *v != 0 && (*v < 1 << 31 || v & !0xFFFF == ordinal);
                        (0..256).map_while(value).take_while(fits).filter(|&v| v < 1 << 31 && self.text.has(v as i64 + d + 2)).count()
                    })
                    .sum()
            };
            if !budget.allows(libraries.len()) {
                break;
            }
            let hit = libraries.iter().map(|&l| l as i64 - rows[0][3] as i64).filter(|d| d % ALIGN == 0 && named(*d)).find_map(|d| {
                let (eight, four) = (thunks(d, 8), thunks(d, 4));
                (eight.max(four) >= 3).then_some((d, eight.max(four), eight >= four))
            });
            if let Some((delta, count, eight)) = hit {
                let to = rows.iter().flat_map(|r| [r[3], r[0]]).filter_map(|v| self.place(v, delta)).max().unwrap_or(at);
                // Until the loader comes, the address table holds the same as the other.
                let w = if eight { 8 } else { 4 };
                let same = |r: &&[u64; 5]| r[0] != 0 && self.place(r[0], delta).zip(self.place(r[4], delta)).is_some_and(|(a, b)| self.b.get(a..a + w).is_some_and(|x| self.b.get(b..b + w) == Some(x)));
                let slots = rows.iter().filter(same).filter_map(|r| self.place(r[4], delta));
                let from = rows.iter().filter_map(|r| self.place(r[3], delta)).chain(slots).min().unwrap_or(at);
                proofs.push(Proof { delta, from: from.min(at), to: to.max(at + n * 20 + 20), count, what: "imported names" });
                found.push(Directory { name: "Import directory", at, len: (n + 1) * 20 });
                wide = Some(eight);
            }
        }
        wide
    }

    /// What the relocations of a module list: the offsets of its pointers.
    fn relocated(&self, wide: bool) -> Vec<u64> {
        let kind = if wide { 10 } else { 3 };
        // A page and the length of its list, whose entries are of one kind but for the filler.
        let block = |at: usize| {
            let (page, len) = (self.u32(at)?, self.u32(at + 4)? as usize);
            let fits = page > 0 && page % PAGE as u64 == 0 && (12..=0x2008).contains(&len) && len.is_multiple_of(4);
            let list = self.b.get(at + 8..at + len).filter(|_| fits)?;
            let entries: Vec<u64> = list.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]]) as u64).filter(|&e| e >> 12 != 0).collect();
            (!entries.is_empty() && entries.iter().all(|e| e >> 12 == kind)).then(|| (page, len, entries.iter().map(|e| page + (e & 0xFFF)).collect::<Vec<_>>()))
        };
        // Those inside of a chain that was followed are a part of it.
        let mut done = 0;
        (0..self.b.len()).step_by(ALIGN as usize).fold(vec![], |best, start| {
            if start < done {
                return best;
            }
            let (mut at, mut page, mut all) = (start, 0, vec![]);
            while let Some((p, len, list)) = block(at).filter(|b| b.0 > page) {
                all.extend(list);
                (at, page) = (at + len, p);
            }
            done = at;
            if all.len() > best.len() { all } else { best }
        })
    }

    /// The address that the most pointers count from, if they agree with what is proven.
    fn address(&self, map: &dyn Fn(u64) -> Option<usize>, size: u64, wide: bool) -> Option<(u64, usize)> {
        let w = if wide { 8 } else { 4 };
        let value = |c: &[u8]| c.iter().rev().fold(0u64, |v, &x| v << 8 | x as u64);
        let top = if wide { 1 << 47 } else { 0xFFFF_0000 };
        // The loader has a list of them. Without it anything that looks like one has to do.
        let list = self.relocated(wide);
        let listed = !list.is_empty();
        let mut all: Vec<u64> = list.into_iter().filter_map(|rva| map(rva).and_then(|p| self.b.get(p..p + w)).map(value)).filter(|&v| (0x1_0000..top).contains(&v)).collect();
        if !listed {
            all = self.b.chunks_exact(w).map(value).filter(|&v| (0x40_0000..top).contains(&v) && v % 0x100_0000 != 0).collect();
        }
        all.sort_unstable();
        all.dedup();
        // The window as wide as the module that holds the most different values.
        let mut from = 0;
        let mut best = (0, 0);
        for to in 0..all.len() {
            while all[to] - all[from] >= size {
                from += 1;
            }
            best = best.max((to + 1 - from, from));
        }
        let window = &all[best.1..best.1 + best.0];
        let step = window.len().div_ceil(1024).max(1);
        let voters: Vec<u64> = window.iter().step_by(step).copied().collect();
        let (first, last) = (*voters.first()?, *voters.last()?);
        let score = |base: u64| voters.iter().filter(|&&v| v.checked_sub(base).and_then(map).is_some_and(|p| self.text.has(p as i64) || self.code.has(p as i64))).count();
        let start = last.saturating_sub(size) & !0xFFFF;
        let tried = ((first - start.min(first)) >> 16) + 1;
        let mut bases: Vec<(usize, u64)> = (start..=first).step_by(0x1_0000).map(|b| (score(b), b)).collect();
        bases.sort_unstable_by_key(|&(n, b)| (std::cmp::Reverse(n), b));
        let chance = Kind::Text.chance() + Kind::Function.chance();
        let landed = |base: u64| voters.iter().filter(|&&v| v.checked_sub(base).and_then(map).is_some()).count();
        // The lowest address in a complete list of them is often soon behind the headers, or the
        // base itself. That is a second opinion, with which less is enough.
        let lowest = if all[0] & 0xFFFF == 0 { all[0] } else { all[0].saturating_sub(PAGE as u64) & !0xFFFF };
        let agrees = listed && bases.first().is_some_and(|b| b.1 == lowest);
        // Without it at least half of a complete list has to lead into what is placed.
        if listed && !agrees && bases.first().is_some_and(|b| landed(b.1) * 2 < voters.len()) {
            return None;
        }
        let needed = if agrees { CERTAIN / 2.0 } else { CERTAIN + (tried as f64).log2() };
        // What only looks like an address leads somewhere often enough, but seldom to a beginning.
        let real = |b: &(usize, u64)| listed || surprise(b.0, landed(b.1), 2.0 * chance) >= needed;
        let &(n, base) = bases.first().filter(|b| surprise(b.0, voters.len(), chance) >= needed && real(b))?;
        bases.get(1).is_none_or(|b| b.0 * 3 < n * 2).then_some((base, n * step))
    }

    /// Whether this is for 64 bits, going by its relocations and the commonest beginnings of
    /// instructions. None if there is too little of both.
    fn wide(&self) -> Option<bool> {
        let n = |p: &[u8]| memchr::memmem::find_iter(self.b, p).take(4096).count();
        let clear = |yes: usize, no: usize, least: usize| (yes.max(no) >= least && yes.max(no) >= 4 * yes.min(no)).then_some(yes > no);
        clear(self.relocated(true).len(), self.relocated(false).len(), 1).or_else(|| clear(n(b"\x48\x8B") + n(b"\x48\x89"), n(b"\x8B\x45") + n(b"\x8B\xEC") + n(b"\x89\x45"), 32))
    }
}

/// A module that its tables prove.
pub struct Found {
    /// Where it starts: an address, or without one the place that its offsets count from.
    pub module: Module,
    pub arch: Arch,
    /// What lies at the same distance in the bytes as in memory: place and offset from the start.
    parts: Vec<(Range<usize>, u64)>,
    /// Where most of the code is, as offsets from the start.
    code: Range<u64>,
    directories: Vec<Directory>,
}

impl Found {
    /// Where the byte at an offset from the start is.
    fn place(&self, offset: u64) -> Option<usize> {
        place(&self.parts, offset)
    }
}

fn place(parts: &[(Range<usize>, u64)], offset: u64) -> Option<usize> {
    parts.iter().find(|(r, to)| (*to..to + r.len() as u64).contains(&offset)).map(|(r, to)| r.start + (offset - to) as usize)
}

/// The module whose tables are in `b`, which is at address `va` if it is memory. The one that
/// holds the place `near`, if there are several.
fn module(b: &[u8], va: Option<u64>, near: usize, token: &Token) -> Option<Found> {
    let text = Bits::of(b.len(), |r, set| {
        let mut i = r.start;
        while i < r.end {
            let begins = printable(b[i]) && (i == 0 || !printable(b[i - 1]));
            let n = b[i..].iter().take(4096).take_while(|&&c| printable(c)).count();
            if begins && n >= 3 && b.get(i + n) == Some(&0) {
                set(i);
            }
            i += n.max(1);
        }
    });
    let code = Bits::of(b.len(), |r, set| (r.start.max(16)..r.end.min(b.len().saturating_sub(2))).step_by(16).filter(|&i| padded(&b[i - 2..i + 2], i as u64)).for_each(set));
    let bytes = Bytes { b, text, code };
    let (mut proofs, mut directories) = (vec![], vec![]);
    bytes.exports(&mut proofs, &mut directories, token);
    let width = bytes.imports(&mut proofs, &mut directories, token);
    // Programs for x86 have no such table.
    if width != Some(false) {
        bytes.unwind(&mut proofs, &mut directories, token);
    }
    bytes.locators(&mut proofs);
    bytes.resources(&mut proofs, &mut directories, token);
    if token.cancelled() || proofs.is_empty() {
        return None;
    }
    // In memory everything counts from one place.
    if va.is_some() {
        proofs.retain(|p| p.delta >= 0 && p.delta % PAGE == 0);
        let starts = || proofs.iter().map(|p| p.delta);
        let start = starts().filter(|&d| d <= near as i64).max()?;
        let next = starts().filter(|&d| d > start).min().map_or(b.len(), |d| d as usize);
        proofs.retain(|p| p.delta == start);
        directories.retain(|d| (start as usize..next).contains(&d.at));
        bytes.complete(start, start as usize..next, &mut directories, token);
        return build(&bytes, va, proofs, directories, vec![(start as usize..next, 0)], width);
    }
    // In a file the sections move closer together. Each keeps its own distance.
    // A row of padded functions may be chance, a list of names is not.
    proofs.sort_by_key(|p| (matches!(p.what, "functions" | "unwind records"), std::cmp::Reverse(p.count)));
    let mut kept: Vec<Proof> = vec![];
    for p in proofs {
        if let Some(k) = kept.iter_mut().find(|k| k.delta == p.delta) {
            (k.from, k.to) = (k.from.min(p.from), k.to.max(p.to));
            continue;
        }
        // Later sections are at least as far from where they belong.
        if kept.iter().all(|k| if k.from < p.from { k.to <= p.from && k.delta >= p.delta } else { p.to <= k.from && p.delta >= k.delta }) {
            kept.push(p);
        }
    }
    kept.sort_by_key(|p| p.from);
    // Between two stretches there is a seam somewhere: behind filler, where the next section
    // starts on a page in memory. Only what lies on the proven side of all such places is mapped.
    let filled = |at: &usize| matches!(b[at - 1], 0 | 0xCC);
    let seams = |from: usize, to: usize| (from.next_multiple_of(ALIGN as usize)..=to).step_by(ALIGN as usize);
    let mut parts: Vec<(Range<usize>, u64)> = vec![];
    let mut last = usize::try_from(kept[0].delta).unwrap_or(0).max(ALIGN as usize);
    for (i, p) in kept.iter().enumerate() {
        let start = if p.what == "resources" {
            p.from
        } else if p.delta == 0 {
            // Then it was so for all before it.
            last
        } else { seams(last, p.from).filter(|e| (*e as i64 - p.delta) % PAGE == 0 && filled(e)).last().unwrap_or(p.from)
        };
        let known = directories.iter().map(|d| d.at).chain(kept.get(i + 1).map(|n| n.from)).filter(|&d| d >= p.to).min().unwrap_or(b.len());
        let end = seams(p.to, known).find(filled).unwrap_or(p.to);
        parts.push((start..end, (start as i64 - p.delta) as u64));
        last = end;
    }
    build(&bytes, None, kept, directories, parts, width)
}

fn build(bytes: &Bytes, va: Option<u64>, proofs: Vec<Proof>, directories: Vec<Directory>, parts: Vec<(Range<usize>, u64)>, width: Option<bool>) -> Option<Found> {
    let best = proofs.iter().max_by_key(|p| p.count)?;
    let why = format!("proven by {} {}", best.count, best.what);
    let code = proofs.iter().filter(|p| p.what == "functions").map(|p| ((p.from as i64 - p.delta) as u64, (p.to as i64 - p.delta) as u64)).reduce(|a, b| (a.0.min(b.0), a.1.max(b.1))).unwrap_or((0, 0));
    // What each kind of module has and the other has not, and at last the look of its code.
    let wide = width.or_else(|| proofs.iter().any(|p| matches!(p.what, "unwind records" | "class descriptions")).then_some(true)).or_else(|| bytes.wide());
    let size = parts.iter().map(|(r, to)| to + r.len() as u64).max()?;
    let place = |offset| place(&parts, offset);
    let base = match (va, wide) {
        (Some(va), _) => va + parts.first()?.0.start as u64,
        (None, Some(wide)) => bytes.address(&place, size, wide).map_or(0, |a| a.0),
        (None, None) => 0,
    };
    let arch = wide.map_or(Arch::Other, |w| if w { Arch::X64 } else { Arch::X86 });
    let name = directories.iter().find(|d| d.name == "Export directory").and_then(|d| bytes.name(place(bytes.u32(d.at + 12)?)?)).map_or(String::new(), |n| String::from_utf8_lossy(n).into_owned());
    Some(Found { module: Module { name, range: base..base.saturating_add(size), why }, arch, parts, code: code.0 & !0xFFF..code.1.next_multiple_of(0x1000), directories })
}

/// The module around address `near` of a program's memory, though its headers are gone. Reads all
/// memory around it, so this is work for the background. Give both to `Image::with_module`, and
/// everything else knows them.
pub fn find(env: &Env, near: u64, token: &Token) -> Option<(Module, Vec<Region>)> {
    let image = env.image.filter(|i| i.is_memory())?;
    let headers = |s: &Section| super::module::headers(env, s.offset).is_some();
    // One allocation has no gaps, and no other module inside.
    let mut run: Vec<&Section> = vec![];
    for s in image.before(near) {
        let gap = run.last().is_some_and(|l| s.va + s.vsize != l.va) || (run.is_empty() && near - s.va >= s.vsize);
        if gap || headers(s) || near - s.va > LIMIT {
            break;
        }
        run.push(s);
    }
    run.reverse();
    let start = run.first()?.va;
    while let Some(s) = run.last().and_then(|l| image.section_of(l.va + l.vsize)) {
        if headers(s) || s.va - start > LIMIT || token.cancelled() {
            break;
        }
        run.push(s);
    }
    let mut b = vec![0; run.last().map_or(0, |l| l.va + l.vsize - start).min(2 * LIMIT) as usize];
    for s in run {
        let bytes = env.snap.slice(s.offset..(s.offset + s.size.min(s.vsize)).min(env.snap.len()));
        let at = (s.va - start) as usize;
        let n = bytes.len().min(b.len().saturating_sub(at));
        b[at..at + n].copy_from_slice(&bytes[..n]);
    }
    let found = module(&b, Some(start), (near - start) as usize, token)?;
    let regions = found.directories.iter().filter_map(|d| Some(Region { name: d.name.into(), range: image.va_to_offset(start + d.at as u64).map(|o| o..o + d.len as u64)? })).collect();
    Some((found.module, regions))
}

/// The module in a file that has no headers, as an image that everything else can work with.
/// None if nothing proves that there is one.
pub fn image(data: &[u8], token: &Token) -> Option<Image> {
    let data = data.get(..LIMIT as usize).unwrap_or(data);
    let found = module(data, None, 0, token)?;
    // A whole program inside of another file is not what the file is.
    let first = found.parts.first()?.0.start;
    if memchr::memmem::find_iter(&data[..first], b"MZ").any(|i| super::module::nt_headers(&data[i..]).is_some()) {
        return None;
    }
    let base = found.module.range.start;
    let mut sections: Vec<Section> = vec![];
    let mut done = 0;
    let unknown = |from: usize, to: usize, sections: &mut Vec<Section>| {
        if from < to {
            sections.push(Section { name: "unknown".into(), offset: from as u64, size: (to - from) as u64, read: true, ..Default::default() });
        }
    };
    for (r, offset) in &found.parts {
        unknown(done, r.start, &mut sections);
        done = r.end;
        // Without the headers nobody can tell what is code but by the functions in it.
        let cut = |v: u64| (v.max(*offset) - offset).min(r.len() as u64) as usize;
        let (a, b) = (cut(found.code.start), cut(found.code.end));
        for (range, exec) in [(0..a, false), (a..b, true), (b..r.len(), false)] {
            if !range.is_empty() {
                let size = range.len() as u64;
                sections.push(Section { name: if exec { "code" } else { "data" }.into(), offset: (r.start + range.start) as u64, size, va: base + offset + range.start as u64, vsize: size, read: true, write: !exec, exec });
            }
        }
    }
    unknown(done, data.len(), &mut sections);
    let regions = found.directories.iter().map(|d| Region { name: d.name.into(), range: d.at as u64..(d.at + d.len) as u64 }).collect();
    let facts = vec![("Headers", "missing".to_string()), ("Base", if base == 0 { "unknown, addresses count from the start of the module".to_string() } else { format!("{base:X}, {}", found.module.why) })];
    let arch = found.arch;
    let symbols = symbols(data, &found);
    let modules = vec![found.module];
    Some(Image { format: FORMAT, regions, facts, modules, ..Image::live(arch, base, None, sections, symbols) })
}

/// What the tables of a module name.
fn symbols(b: &[u8], found: &Found) -> Vec<Symbol> {
    let u32_at = |at: usize| b.get(at..at + 4).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap_or_default())) as u64;
    let text = |at: usize| Some(String::from_utf8_lossy(b.get(at..at + b[at..].iter().take(4096).position(|&c| c == 0)?)?).into_owned());
    let base = found.module.range.start;
    let mut out = vec![];
    // Each name takes some room in the file. Tables that share names or lie on top of each other
    // run out of it.
    let mut room = b.len();
    let mut add = |s: Symbol, out: &mut Vec<Symbol>| {
        let fits = room.checked_sub(s.name.len() + 4);
        room = fits.unwrap_or(0);
        out.extend(fits.map(|_| s));
        fits.is_some()
    };
    let mut seen = HashSet::new();
    for d in &found.directories {
        let f = |i: usize| u32_at(d.at + i * 4);
        match d.name {
            "Export directory" => {
                let (Some(functions), Some(names), Some(ordinals)) = (found.place(f(7)), found.place(f(8)), found.place(f(9))) else { continue };
                for i in 0..f(6) as usize {
                    let slot = u32_at(ordinals + i * 2) as usize & 0xFFFF;
                    let rva = u32_at(functions + slot * 4);
                    let Some(name) = found.place(u32_at(names + i * 4)).and_then(text) else { continue };
                    // One that leads into the directory is text that names another library.
                    let at = found.place(rva);
                    let other = at.filter(|a| (d.at..d.at + d.len).contains(a)).and_then(text);
                    let va = if other.is_some() || rva == 0 { 0 } else { base + rva };
                    if !add(Symbol { name, kind: SymbolKind::Export, va, detail: other.unwrap_or_default(), ..Default::default() }, &mut out) {
                        break;
                    }
                }
            }
            "Import directory" => {
                for row in (d.at..d.at + d.len - 20).step_by(20) {
                    let w = found.arch.ptr_size() as u64;
                    let (lookup, slots) = (if u32_at(row) != 0 { u32_at(row) } else { u32_at(row + 16) }, u32_at(row + 16));
                    let Some(dll) = found.place(u32_at(row + 12)).and_then(text).filter(|_| seen.insert(lookup)) else { continue };
                    for i in 0..4096 {
                        let Some(at) = found.place(lookup + i * w) else { break };
                        let (v, high) = (u32_at(at), if w == 8 { u32_at(at + 4) } else { 0 });
                        if v | high == 0 {
                            break;
                        }
                        let name = if v >> 31 == 1 || high != 0 { Some(format!("ORDINAL {}", v & 0xFFFF)) } else { found.place(v + 2).and_then(text) };
                        let symbol = name.map(|name| Symbol { name, kind: SymbolKind::Import, va: base + slots + i * w, detail: dll.clone(), ..Default::default() });
                        if symbol.is_some_and(|s| !add(s, &mut out)) {
                            break;
                        }
                    }
                }
            }
            "Exception directory" => {
                let starts = (d.at..d.at + d.len).step_by(12).map(|e| base + u32_at(e));
                out.extend(starts.map(|va| Symbol { name: format!("sub_{va:X}"), va, source: Source::Derived, ..Default::default() }));
            }
            _ => {}
        }
    }
    out
}
