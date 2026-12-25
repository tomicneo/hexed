//! Runs of numbers that all lead to the same kind of thing. One number proves nothing, but
//! that many neighbours would do so by chance is unlikely, and how unlikely can be told.
use super::{
    From, Input,
    exports::{Exports, Imports},
    land::{self, Kind, begins, continues, density, in_a_row, surprise},
    module, place_of, uint,
};
use crate::re::types::{Anchor, Origin, Place, Prim, Type, read};
use std::{collections::HashSet, ops::Range};

/// Entries on either side that decide whether there is a table.
const NEAR: u64 = 24;
/// Bits of evidence that make a table: one wrong in a million, for each way to read it.
const CERTAIN: f64 = 20.0;
/// The same for numbers that count from the start of a file or from themselves, where anything small
/// leads somewhere.
const CERTAIN_ANYWHERE: f64 = 26.0;
/// Entries of a table walked in each direction, at most.
const MANY: u64 = 1 << 16;
/// Empty entries in a row inside of a table.
const HOLES: u64 = 4;

/// Numbers side by side that lead to things of one kind, or the structures of a list.
#[derive(Clone, Debug)]
pub struct Table {
    /// From the first entry to the last, in the file. For a list the entry it was asked for.
    pub range: Range<u64>,
    /// Bytes per entry. For a list those of one structure.
    pub size: u64,
    pub count: u64,
    /// What the entries count from.
    pub from: From,
    pub base: u64,
    /// What they are, such as `RVA(char[])`. None if no type can say it.
    pub entry: Option<Type>,
    /// The walk ended before the table did.
    pub open: bool,
    /// It began behind the start of the table, so nobody knows the numbers of the entries.
    pub before: bool,
    /// A number before it that says how many there are.
    pub length: Option<Range<u64>>,
    /// 1 if the format says so.
    pub sure: f32,
    pub why: String,
    /// `offsets to strings`.
    pub what: String,
    /// What belongs beside each entry.
    pub beside: Option<Beside>,
}

/// Tables that together make one, and which of them this is.
#[derive(Clone, Debug)]
pub enum Beside {
    Exports(Exports, super::exports::Part),
    Imports(Imports),
    /// Where each structure of a list starts.
    List(Vec<u64>),
}

/// One entry with all that belongs to it.
#[derive(Clone, PartialEq, Debug)]
pub struct Row {
    pub at: Range<u64>,
    /// In the order of `Table::heads`.
    pub cells: Vec<Cell>,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Cell {
    pub text: String,
    /// Where a click leads.
    pub target: Option<u64>,
}

impl Table {
    /// The type of the whole, to mark it with.
    pub fn ty(&self) -> Option<Type> {
        if let Some(Beside::List(_)) = self.beside {
            return None;
        }
        Some(Type::Array(Box::new(self.entry.clone()?), u32::try_from(self.count).ok()?))
    }

    /// `1698 offsets to strings`.
    pub fn say(&self) -> String {
        format!("{}{} {}", self.count, if self.open || self.before { "+" } else { "" }, self.what)
    }

    /// Where the entry at `at` leads: in the terms of `base`, and in the file.
    pub fn leads(&self, input: &Input, at: u64) -> Option<(u64, Option<u64>)> {
        if let Some(Type::Named(_)) = &self.entry {
            return self.lead(input, at).map(|l| (l.0, l.1));
        }
        let raw = uint(input, at, self.size)?;
        Some(if raw == 0 { (0, None) } else { place_of(input, &self.from, self.base, at, self.size, raw) })
    }

    /// The same with what lies there, in a few words.
    pub(super) fn lead(&self, input: &Input, at: u64) -> Option<(u64, Option<u64>, String)> {
        // An import, which may be a name, a number or an address.
        if let Some(ty @ Type::Named(_)) = &self.entry {
            let place = Place { path: String::new(), ty: ty.clone(), range: at..at + self.size, bits: None, owners: vec![], array: None };
            return Some(read::lead(&input.env, &place).map_or((0, None, read::value_in(&input.env, &place)), |l| (l.to, l.target, l.say)));
        }
        let (to, target) = self.leads(input, at)?;
        let lies = match &self.entry {
            _ if target.is_none() && to == 0 => return Some((0, None, String::new())),
            // They need not all be of one type.
            Some(Type::Offset(_, _, t) | Type::Pointer(t)) if **t == Type::Prim(Prim::Void) => target.map_or(Type::Prim(Prim::Void), |t| land::lies(input, t)),
            Some(Type::Offset(_, _, t) | Type::Pointer(t)) => (**t).clone(),
            _ => Type::text(target.and_then(|t| land::text(input, t)).unwrap_or(1)),
        };
        Some((to, target, read::landing(&input.env, &lies, (self.from != From::Place).then_some(to), target)))
    }

    pub fn heads(&self) -> &'static [&'static str] {
        match &self.beside {
            Some(Beside::Exports(..)) => &["Name", "Ordinal", "Function"],
            Some(Beside::Imports(..)) => &["Name", "Slot", "Address"],
            Some(Beside::List(..)) => &["At", "Entry"],
            None => &["Value", "Leads to"],
        }
    }

    /// Entry `i`. Reads that one only, so a view can ask for just what it shows.
    pub fn row(&self, input: &Input, i: u64) -> Option<Row> {
        let input = &input.at(self.range.start);
        if i >= self.count {
            return None;
        }
        let start = match &self.beside {
            Some(Beside::List(places)) => *places.get(i as usize)?,
            _ => self.range.start + i * self.size,
        };
        let cells = match &self.beside {
            Some(Beside::Exports(e, part)) => e.row(input, *part, i),
            Some(Beside::Imports(t)) => t.row(input, i),
            Some(Beside::List(_)) => {
                let shown = input.env.image.and_then(|i| i.offset_to_va(start)).unwrap_or(start);
                let entry = self.entry.as_ref().map(|t| read::value(&input.env, t, start)).unwrap_or_default();
                vec![Cell { text: format!("{shown:X}"), target: Some(start) }, Cell { text: entry, target: Some(start) }]
            }
            None => {
                let raw = uint(input, start, self.size)?;
                let (_, target, say) = self.lead(input, start)?;
                vec![Cell { text: format!("{raw:X}"), target: None }, Cell { text: say, target }]
            }
        };
        Some(Row { at: start..start + self.size, cells })
    }
}

/// The table around `pos`, whole.
pub fn table(input: &Input, pos: u64) -> Option<Table> {
    let input = &input.at(pos);
    known(input, pos).or_else(|| by_values(input, pos, MANY))
}

/// The one that the format or a type names. What the user says comes first.
fn known(input: &Input, pos: u64) -> Option<Table> {
    let said = input.marks.innermost(pos).is_some_and(|m| m.origin == Origin::User);
    if said { None } else { joined(input, pos) }.or_else(|| list(input, pos)).or_else(|| typed(input, pos))
}

/// The structures of the list that the entry at `pos` is in, without its head as far as that is known.
fn list(input: &Input, pos: u64) -> Option<Table> {
    let (_, p) = super::field(input, pos)?;
    let types = input.env.types;
    let Type::List(owner, field) = types.strip(&p.ty) else { return None };
    let ptr = types.ptr() as u64;
    let at = if p.path.ends_with("Blink") { p.range.start - ptr } else { p.range.start };
    let (mut nodes, link) = read::neighbours(&input.env, owner, field, at)?;
    let head = |at: u64| super::is_head(input, owner, at) == Some(true);
    let mut why = "Each leads to the next one and back";
    if !head(at) {
        nodes.insert(0, at);
        match nodes.iter().position(|&n| head(n)) {
            Some(i) => {
                nodes.rotate_left(i);
                nodes.remove(0);
            }
            None => why = "Each leads to the next one and back. One of them is the head of the list and no such structure",
        }
    }
    let entry = Type::Named(owner.clone());
    let places: Vec<u64> = nodes.iter().filter_map(|n| n.checked_sub(link)).collect();
    let (count, size) = (places.len() as u64, types.size_of(&entry));
    (count > 0 && size > 0).then(|| Table { range: at..at + 2 * ptr, size, count, from: From::Anchor(Anchor::Address), base: 0, entry: Some(entry), open: count as usize >= read::MAX_ENTRIES, before: false, length: None, sure: 1.0, why: why.into(), what: format!("× {owner}"), beside: Some(Beside::List(places)) })
}

/// One of the tables of names and functions that belong together.
fn joined(input: &Input, pos: u64) -> Option<Table> {
    let exports = Exports::around(input, pos);
    if let Some((e, part)) = exports.and_then(|e| e.part(pos).map(|p| (e, p))) {
        let (range, size, entry, what) = match part {
            super::exports::Part::Functions => (e.functions.clone(), 4, Type::rva(Type::Function), "functions"),
            super::exports::Part::Names => (e.names.clone(), 4, Type::rva(Type::text(1)), "names"),
            super::exports::Part::Ordinals => (e.ordinals.clone(), 2, Type::Prim(Prim::Int(2, false)), "ordinals"),
        };
        let count = (range.end - range.start) / size;
        let from = if size == 2 { From::Index(e.functions.clone()) } else { From::Anchor(Anchor::Module) };
        let base = module::base(&input.env, range.start).unwrap_or(0);
        let length = Some(if part == super::exports::Part::Functions { e.all.start + 20..e.all.start + 24 } else { e.all.start + 24..e.all.start + 28 });
        return Some(Table { range, size, count, from, base, entry: Some(entry), open: false, before: false, length, sure: 1.0, why: "Named by the export directory".into(), what: what.into(), beside: Some(Beside::Exports(e, part)) });
    }
    let t = Imports::around(input, pos)?;
    let range = t.here(pos)?;
    let count = (range.end - range.start) / t.size;
    let entry = if range == t.lookup || !t.bound { Type::Named(if t.size == 8 { "IMAGE_THUNK_DATA64" } else { "IMAGE_THUNK_DATA32" }.into()) } else { Type::Pointer(Box::new(Type::Function)) };
    let from = From::Anchor(if range == t.lookup || !t.bound { Anchor::Module } else { Anchor::Address });
    let base = if from == From::Anchor(Anchor::Module) { module::base(&input.env, range.start).unwrap_or(0) } else { 0 };
    Some(Table { range, size: t.size, count, from, base, entry: Some(entry), open: false, before: false, length: None, sure: 1.0, why: format!("Named by the import directory for {}", t.library), what: format!("functions of {}", t.library), beside: Some(Beside::Imports(t)) })
}

/// An array that is known already.
fn typed(input: &Input, pos: u64) -> Option<Table> {
    let types = input.env.types;
    let around = input.marks.at(pos);
    // Nothing around what the user says counts against it.
    let said = around.iter().rposition(|m| m.origin == Origin::User).unwrap_or(0);
    let array = |m: &&crate::re::types::Mark| if let Type::Array(el, _) = types.strip(&m.ty) { Some((&**el).clone()) } else { None };
    let (m, el) = around[said..].iter().rev().find_map(|m| Some((*m, array(m)?)))?;
    let (anchor, to) = match types.strip(&el) {
        Type::Offset(a, _, to) => (*a, &**to),
        Type::Pointer(to) => (Anchor::Address, &**to),
        Type::Named(n) if read::thunk(n) => (Anchor::Module, &Type::Function),
        _ => return None,
    };
    let size = types.size_of(&el);
    let count = (m.range.end - m.range.start).checked_div(size)?;
    let base = match anchor {
        Anchor::Module => module::base(&input.env, pos)?,
        Anchor::Table => m.range.start,
        Anchor::Root => module::root(&input.env, pos),
        _ => 0,
    };
    let what = match types.strip(to) {
        Type::Function => "functions".into(),
        Type::Prim(Prim::Char(_)) => "strings".into(),
        Type::Array(t, _) if matches!(types.strip(t), Type::Prim(Prim::Char(_))) => "strings".into(),
        t => read::name(t),
    };
    let how = if anchor == Anchor::Address { "pointers" } else { "offsets" };
    let from = if anchor == Anchor::Table { From::Place } else { From::Anchor(anchor) };
    Some(Table { range: m.range.clone(), size, count, from, base, entry: Some(el.clone()), open: false, before: false, length: None, sure: m.confidence, why: m.why.clone(), what: format!("{how} to {what}"), beside: None })
}

/// The entries of a table all read in one way.
struct Reading<'a, 'b> {
    input: &'a Input<'b>,
    size: u64,
    from: From,
    base: u64,
    /// The table does not go beyond these.
    bounds: Range<u64>,
}

#[derive(PartialEq, Clone, Copy)]
enum Hit {
    /// Leads to a beginning.
    Yes,
    /// Leads to where one may be.
    Maybe,
    Null,
    No,
}

impl Reading<'_, '_> {
    fn target(&self, at: u64) -> Option<(u64, Option<u64>)> {
        let raw = uint(self.input, at, self.size)?;
        if raw == 0 {
            return Some((0, None));
        }
        // The relocations list every address there is.
        if self.from == From::Anchor(Anchor::Address) && self.input.env.image.is_some_and(|i| i.offset_to_va(at).and_then(|va| i.relocates(va)) == Some(false)) {
            return None;
        }
        place_of(self.input, &self.from, self.base, at, self.size, raw).1.map(|t| (raw, Some(t)))
    }

    fn hit(&self, at: u64, kind: Kind) -> Hit {
        match self.target(at) {
            Some((0, _)) => Hit::Null,
            Some((_, Some(t))) if begins(self.input, t, kind) => Hit::Yes,
            Some((_, Some(t))) if continues(self.input, t, kind) => Hit::Maybe,
            _ => Hit::No,
        }
    }

    /// Aligned places from `at` on, down or up.
    fn steps(&self, at: u64, down: bool, limit: u64) -> impl Iterator<Item = u64> {
        let room = if down { (at - self.bounds.start) / self.size } else { ((self.bounds.end - at) / self.size).saturating_sub(1) };
        let size = self.size;
        (1..=room.min(limit)).map(move |k| if down { at - k * size } else { at + k * size })
    }

    /// How far entries of `kind` go in one direction: the last sure one and, for functions, any
    /// behind it that lead into code. Many small ones have no name.
    fn reach(&self, at: u64, kind: Kind, down: bool, limit: u64) -> (u64, bool) {
        let (mut last, mut holes, mut n) = (at, 0, 0);
        for i in self.steps(at, down, limit) {
            match self.hit(i, kind) {
                Hit::Yes => (last, holes) = (i, 0),
                Hit::Maybe if kind == Kind::Function => (last, holes) = (i, 0),
                Hit::Maybe if holes < HOLES => holes += 1,
                // What one library provides ends with an empty entry.
                Hit::Null if holes < HOLES && kind != Kind::Import => holes += 1,
                _ => return (last, false),
            }
            n += 1;
        }
        (last, n == limit)
    }

    /// The table through `at`, if there is one.
    fn grow(&self, at: u64, limit: u64) -> Option<Grown> {
        let (_, first) = self.target(at)?;
        // Nearly all places end here: a table has entries that lead to a beginning next to each other.
        let near: Vec<u64> = self.steps(at, true, 3).chain([at]).chain(self.steps(at, false, 3)).collect();
        if first.is_none() && uint(self.input, at, self.size) != Some(0) {
            return None;
        }
        let kinds = Kind::ALL.into_iter().filter(|&k| k != Kind::Import || self.from == From::Anchor(Anchor::Module));
        let (hits, kind) = kinds.map(|k| (near.iter().filter(|&&i| self.hit(i, k) == Hit::Yes).count(), k)).min_by_key(|&(n, _)| std::cmp::Reverse(n))?;
        if hits < 2 || self.hit(at, kind) == Hit::No {
            return None;
        }
        // Judged by the entries around, each value once.
        let (low, _) = self.reach(at, kind, true, NEAR);
        let (high, _) = self.reach(at, kind, false, NEAR);
        let mut seen = HashSet::new();
        let (mut maybe, mut targets) = (0, vec![]);
        for i in (low..=high).step_by(self.size as usize) {
            let Some((raw, target)) = self.target(i) else {
                seen.insert(uint(self.input, i, self.size)?);
                continue;
            };
            if raw != 0 && seen.insert(raw) {
                match self.hit(i, kind) {
                    Hit::Yes => targets.extend(target),
                    Hit::Maybe => maybe += 1,
                    _ => {}
                }
            }
        }
        let yes = targets.len();
        // An address is already rare among all numbers of its size.
        let rare = match (&self.from, self.size) {
            (From::Anchor(Anchor::Address), 8) => 0.01,
            (From::Anchor(Anchor::Address), _) => 0.2,
            _ => 1.0,
        };
        let enough = if kind == Kind::Function { yes * 4 >= seen.len() && yes + maybe == seen.len() } else { yes * 10 >= seen.len() * 7 };
        if yes < 3 || !enough || surprise(yes, seen.len(), kind.chance() * rare) + 6.0 * (yes as f64) < CERTAIN {
            return None;
        }
        let bits = surprise(yes, seen.len(), density(self.input, kind, &targets) * rare) + if kind == Kind::Text { in_a_row(self.input, &targets) } else { 0.0 };
        let needed = if matches!(self.from, From::Anchor(Anchor::Address | Anchor::Module)) { CERTAIN } else { CERTAIN_ANYWHERE };
        if bits < needed {
            return None;
        }
        let (low, before) = self.reach(at, kind, true, limit);
        let (high, open) = self.reach(at, kind, false, limit);
        Some(Grown { kind, range: low..high + self.size, before, open, bits, targets, of: seen.len() })
    }
}

/// What `Reading::grow` found.
struct Grown {
    kind: Kind,
    range: Range<u64>,
    /// The table goes on in front, and behind.
    before: bool,
    open: bool,
    /// Of evidence.
    bits: f64,
    /// Where the entries nearby lead that lead to a beginning, and how many were looked at.
    targets: Vec<u64>,
    of: usize,
}

/// The table through `pos` that nothing but its values speaks for. Walks up to `limit` entries
/// each way.
pub fn by_values(input: &Input, pos: u64, limit: u64) -> Option<Table> {
    from_known(input, pos, limit).or_else(|| own_base(input, pos).ok().filter(|t| t.range.contains(&pos)))
}

/// Where a table around `pos` that only its values speak for may be: in the same section, or the
/// file, and nowhere that the format or the user says what is there. None in code: addresses there
/// are for those who can read it.
fn bounds(input: &Input, pos: u64) -> Option<Range<u64>> {
    // Marks looked at on either side.
    const FAR: usize = 32;
    if !super::free(input, pos) {
        return None;
    }
    let len = input.env.snap.len();
    let section = input.env.image.and_then(|i| i.section_at(pos));
    let mut r = section.map_or(0..len, |s| s.offset..s.range().end.min(len));
    if let Some(m) = input.marks.innermost(pos) {
        r = r.start.max(m.range.start)..r.end.min(m.range.end);
    }
    let behind = input.marks.behind(pos);
    let before = &input.marks.all()[..input.marks.all().len() - behind.len()];
    let said = |m: &&crate::re::types::Mark| m.origin >= Origin::Known;
    r.start = r.start.max(before.iter().rev().take(FAR).filter(said).map(|m| m.range.end).filter(|&e| e <= pos).max().unwrap_or(0));
    r.end = r.end.min(behind.iter().take(FAR).find(said).map_or(len, |m| m.range.start));
    (r.contains(&pos) && !section.is_some_and(|s| s.exec)).then_some(r)
}

/// A table that counts from a place known beforehand, such as the start of the module.
pub(super) fn from_known(input: &Input, pos: u64, limit: u64) -> Option<Table> {
    let env = &input.env;
    let section = env.image.and_then(|i| i.section_at(pos));
    let bounds = bounds(input, pos)?;
    let origin = section.map_or(0, |s| s.offset);
    let slot = |size: u64| Some(pos - (pos - origin) % size).filter(|s| *s >= bounds.start && s + size <= bounds.end);
    let ptr = env.image.map_or(env.types.ptr() as u64, |i| i.arch.ptr_size() as u64);
    let mapped = section.is_some_and(|s| s.va != 0);
    let mut ways: Vec<(u64, From, u64)> = vec![];
    if mapped {
        ways.push((ptr, From::Anchor(Anchor::Address), 0));
        if let Some(b) = module::base(env, pos) {
            ways.push((4, From::Anchor(Anchor::Module), b));
            ways.push((8, From::Anchor(Anchor::Module), b));
        }
    }
    if let Some(h) = input.here {
        ways.extend([4, 8].map(|s| (s, From::Place, h)));
    }
    // What is loaded into memory has no use for places in the file.
    if !mapped {
        ways.extend([4, 8].map(|s| (s, From::Anchor(Anchor::File), env.image.map_or(0, |i| i.start))));
    }
    ways.push((4, From::Anchor(Anchor::Itself), 0));
    let mut found: Option<(f64, Table)> = None;
    for (size, from, base) in ways {
        let Some(at) = slot(size) else { continue };
        let r = Reading { input, size, from: from.clone(), base, bounds: bounds.clone() };
        let Some(g) = r.grow(at, limit) else { continue };
        if found.as_ref().is_none_or(|f| g.bits > f.0) {
            found = Some((g.bits, make(input, g, size, from, base)));
        }
    }
    found.map(|f| f.1)
}

fn make(input: &Input, g: Grown, size: u64, from: From, base: u64) -> Table {
    let Grown { kind, range, before, open, targets, of, .. } = g;
    let count = (range.end - range.start) / size;
    let to = kind.ty(input, &targets);
    let entry = match from {
        From::Anchor(Anchor::Address) => Some(Type::Pointer(Box::new(to))),
        From::Anchor(a) => super::offset_type(a, size, to),
        From::Place if base == range.start => super::offset_type(Anchor::Table, size, to),
        _ => None,
    };
    let how = if from == From::Anchor(Anchor::Address) { "pointers" } else { "offsets" };
    // The number right before it, or a little further in front, is often how many there are.
    let length = (count >= 4 && !open && !before).then(|| (1..=16u64).filter_map(|k| range.start.checked_sub(k * 4)).find(|&a| uint(input, a, 4) == Some(count)).map(|a| a..a + 4)).flatten();
    Table { what: format!("{how} to {}", kind.plural()), range, size, count, from, base, entry, open, before, length, sure: 0.95, why: format!("{} of {of} lead to {}", targets.len(), kind.begin()), beside: None }
}

/// The table that starts right at `start`, and the number around `near` that says how long it is.
pub(super) fn starting(input: &Input, start: u64, near: u64) -> Option<(Table, Option<(Range<u64>, u64)>)> {
    let at = |t: &Table| t.range.start == start && !matches!(t.beside, Some(Beside::List(_)));
    let mut t = known(input, start).or_else(|| from_known(input, start, super::AROUND)).filter(at)?;
    let numbers: Vec<(u64, u64)> = (1..=8u64).flat_map(|k| [near.checked_sub(k * 4), near.checked_add(k * 4)]).flatten().filter_map(|a| Some((a, uint(input, a, 4)?))).collect();
    // Of a long one only the start was seen. A number that says where it ends is easily tried.
    let ends = |n: u64| {
        let last = from_known(input, start + (n - 1) * t.size, super::AROUND);
        last.is_some_and(|l| l.range.end == start + n * t.size && (&l.what, &l.from) == (&t.what, &t.from))
    };
    let count = match t.open {
        true => numbers.into_iter().filter(|n| (t.count + 1..=MANY).contains(&n.1)).find(|n| ends(n.1)),
        false => numbers.into_iter().find(|n| n.1 == t.count),
    };
    if let Some((_, n)) = count {
        (t.count, t.open, t.range.end) = (n, false, start + n * t.size);
    }
    Some((t, count.map(|(at, n)| (at..at + 4, n))))
}

/// Whether `targets` are texts one right behind the other that begin where the table `range` ends.
/// Pairs of bytes that rise are everywhere, in fonts and in tables of characters, so that less
/// proves nothing about them.
fn strings(input: &Input, range: &Range<u64>, targets: &[u64]) -> bool {
    let near = targets.first().is_some_and(|t| t.checked_sub(range.end).is_some_and(|gap| gap < 16));
    near && in_a_row(input, targets) >= 3.0 * (targets.len() - 1) as f64 * 0.8
}

/// Tables of ascending offsets into texts that lie near by, counting from the start or the end of
/// the table or from the start of what holds it. Common in fonts, archives and resources. The table
/// may begin right behind `pos`. If there is none, gives the place up to which there is no use in
/// asking again.
pub(super) fn own_base(input: &Input, pos: u64) -> Result<Table, u64> {
    const REACH: u64 = 1024;
    let Some(bounds) = bounds(input, pos) else { return Err(pos) };
    let len = input.env.snap.len();
    let mapped = input.env.image.and_then(|i| i.offset_to_va(pos)).is_some();
    let start = input.env.image.map_or(0, |i| i.start);
    let mut end = pos;
    for n in [4u64, 2, 8] {
        let slot = pos - (pos - bounds.start) % n;
        let at = |i: u64| uint(input, i, n);
        // Offsets rise by a little each time.
        let rises = |a: u64, b: u64| matches!((at(a), at(b)), (Some(x), Some(y)) if x < y && y - x < 0x1_0000);
        let up = (0..REACH).take_while(|k| slot >= bounds.start + (k + 1) * n && rises(slot - (k + 1) * n, slot - k * n)).count() as u64;
        let down = (0..REACH).take_while(|k| slot + (k + 2) * n <= bounds.end && rises(slot + k * n, slot + (k + 1) * n)).count() as u64;
        let mut range = slot - up * n..slot + (down + 1) * n;
        let mut count = up + down + 1;
        // How many there are may stand right before the first.
        if at(range.start) == Some(count - 1) {
            range.start += n;
            count -= 1;
        }
        // Small numbers rise everywhere.
        if count < if n == 2 { 12 } else { 6 } || at(slot).is_none_or(|v| v >= len) {
            continue;
        }
        // Of texts side by side the first ones tell.
        let step = if n == 2 { 1 } else { (count / 24).max(1) };
        let picks: Vec<u64> = (0..count).step_by(step as usize).take(32).filter_map(|i| at(range.start + i * n)).collect();
        let bases = [start, bounds.start, range.start, range.end, range.end + n, range.start.saturating_sub(4), range.start.saturating_sub(8)];
        for base in bases.into_iter().filter(|&b| b != start || !mapped) {
            let targets: Vec<u64> = picks.iter().filter_map(|&v| base.checked_add(v)).filter(|&t| !range.contains(&t) && (land::text(input, t).is_some() || land::counted(input, t))).collect();
            let hits = targets.len();
            if n == 2 && !strings(input, &range, &targets) {
                continue;
            }
            let proven = || surprise(hits, picks.len(), density(input, Kind::Text, &targets)) + in_a_row(input, &targets) >= CERTAIN_ANYWHERE;
            if hits * 10 >= picks.len() * 8 && proven() {
                let from = if base == start { From::Anchor(Anchor::File) } else { From::Place };
                return Ok(make(input, Grown { kind: Kind::Text, range, before: up == REACH, open: down == REACH, bits: 0.0, targets, of: picks.len() }, n, from, base));
            }
        }
        end = end.max(range.end);
    }
    Err(end)
}
