//! Tables of a module that lie side by side and only together say something: names, their
//! ordinals and the functions, or the names of imports and their slots.
use super::{Input, module, table::Cell, uint};
use crate::re::types::{Type, read};
use std::ops::Range;

/// The three tables behind an export directory.
#[derive(Clone, PartialEq, Debug)]
pub struct Exports {
    /// The directory, up to the last name.
    pub all: Range<u64>,
    /// The ordinal of the first function.
    pub first: u64,
    pub functions: Range<u64>,
    pub names: Range<u64>,
    pub ordinals: Range<u64>,
    base: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Part {
    Functions,
    Names,
    Ordinals,
}

/// The directory `name`, the `index`-th of the module around `pos`, and the base.
fn directory(input: &Input, pos: u64, name: &str, index: usize) -> Option<(Range<u64>, u64)> {
    let image = input.env.image?;
    let m = module::at(&input.env, pos)?;
    let base = m.range.start;
    let place = |rva: u64| image.va_to_offset(base.wrapping_add(rva));
    if let Some(d) = image.va_to_offset(base).and_then(|o| module::headers(&input.env, o)).and_then(|h| h.directories.get(index).copied()) {
        return (d.0 != 0).then(|| place(d.0)).flatten().map(|o| (o..o.saturating_add(d.1), base));
    }
    let r = image.regions.iter().find(|r| r.name == name)?;
    Some((r.range.clone(), base))
}

/// Where an entry of the table of functions leads.
pub(super) struct Function {
    pub va: u64,
    pub target: Option<u64>,
    /// It is the name of a function of another library.
    pub elsewhere: bool,
    pub say: String,
}

impl Exports {
    /// Those of the module around `pos`.
    pub fn around(input: &Input, pos: u64) -> Option<Self> {
        let image = input.env.image?;
        let (all, base) = directory(input, pos, "Export directory", 0)?;
        let at = all.start;
        let f = |i: u64| uint(input, at + i * 4, 4);
        let table = |rva: u64, len: u64| {
            let start = image.va_to_offset(base.wrapping_add(rva))?;
            let end = start.checked_add(len).filter(|&e| e <= input.env.snap.len() && len > 0)?;
            Some(start..end)
        };
        let (functions, names) = (f(5)?.min(0x1_0000), f(6)?.min(0x1_0000));
        Some(Self { all, first: f(4)?, functions: table(f(7)?, functions * 4)?, names: table(f(8)?, names * 4)?, ordinals: table(f(9)?, names * 2)?, base })
    }

    pub fn part(&self, pos: u64) -> Option<Part> {
        [(&self.functions, Part::Functions), (&self.names, Part::Names), (&self.ordinals, Part::Ordinals)].into_iter().find(|(r, _)| r.contains(&pos)).map(|p| p.1)
    }

    /// The place in the file of function number `slot`, counted from 0.
    pub fn function(&self, slot: u64) -> Option<Range<u64>> {
        let at = self.functions.start + slot * 4;
        (at < self.functions.end).then(|| at..at + 4)
    }

    /// What the entry of the table of functions at `at` leads to.
    pub(super) fn leads(&self, input: &Input, at: u64) -> Option<Function> {
        let va = self.base.wrapping_add(uint(input, at, 4).filter(|&rva| rva != 0)?);
        let target = input.env.image?.va_to_offset(va);
        // Inside of the directory it is the name of a function elsewhere.
        let elsewhere = target.is_some_and(|t| self.all.contains(&t));
        let ty = if elsewhere { Type::text(1) } else { Type::Function };
        Some(Function { va, target, elsewhere, say: read::landing(&input.env, &ty, Some(va), target) })
    }

    /// The name of function number `slot`.
    pub fn name(&self, input: &Input, slot: u64) -> Option<Cell> {
        let list = input.env.snap.slice(self.ordinals.clone());
        let i = list.chunks_exact(2).position(|c| u16::from_le_bytes([c[0], c[1]]) as u64 == slot)?;
        self.name_at(input, i as u64)
    }

    /// The name number `i`.
    pub fn name_of(&self, input: &Input, i: u64) -> Option<String> {
        self.name_at(input, i).map(|c| c.text)
    }

    fn name_at(&self, input: &Input, i: u64) -> Option<Cell> {
        let rva = uint(input, self.names.start + i * 4, 4)?;
        let target = input.env.image?.va_to_offset(self.base.wrapping_add(rva))?;
        Some(Cell { text: text(input, target), target: Some(target) })
    }

    pub(super) fn row(&self, input: &Input, part: Part, i: u64) -> Vec<Cell> {
        let slot = if part == Part::Functions { Some(i) } else { uint(input, self.ordinals.start + i * 2, 2) };
        let name = if part == Part::Functions { self.name(input, i) } else { self.name_at(input, i) };
        let Some(slot) = slot else { return vec![] };
        let function = self.function(slot).and_then(|r| self.leads(input, r.start)).map(|f| Cell { text: f.say, target: f.target });
        vec![name.unwrap_or_default(), Cell { text: (self.first + slot).to_string(), target: self.function(slot).map(|r| r.start) }, function.unwrap_or_default()]
    }
}

/// The two tables of what one library provides.
#[derive(Clone, PartialEq, Debug)]
pub struct Imports {
    pub library: String,
    /// What is wanted, by name or number. The loader leaves this alone.
    pub lookup: Range<u64>,
    /// Where the loader puts the addresses.
    pub slots: Range<u64>,
    /// It has done so.
    pub bound: bool,
    /// Bytes per entry.
    pub size: u64,
    base: u64,
}

impl Imports {
    /// The library whose tables hold `pos`.
    pub fn around(input: &Input, pos: u64) -> Option<Self> {
        let image = input.env.image?;
        let va = image.offset_to_va(pos)?;
        let (all, base) = directory(input, pos, "Import directory", 1)?;
        let at = all.start;
        let rva = va.checked_sub(base)?;
        let size = image.arch.ptr_size() as u64;
        let f = |row: u64, i: u64| uint(input, at + row * 20 + i * 4, 4).unwrap_or(0);
        // Of the tables that start before it the nearest.
        let rows = (0..4096).take_while(|&r| f(r, 3) != 0 && f(r, 4) != 0);
        let row = rows.flat_map(|r| [(f(r, 0), r), (f(r, 4), r)]).filter(|&(start, _)| start != 0 && start <= rva).max()?;
        let row = row.1;
        let place = |rva: u64| image.va_to_offset(base.wrapping_add(rva));
        let slots = place(f(row, 4))?;
        let lookup = place(f(row, 0)).filter(|_| f(row, 0) != 0).unwrap_or(slots);
        let len = (0..1u64 << 16).take_while(|i| uint(input, lookup + i * size, size).is_some_and(|v| v != 0)).count() as u64 * size;
        let bound = uint(input, lookup, size) != uint(input, slots, size);
        let library = place(f(row, 3)).map(|o| text(input, o)).unwrap_or_default();
        Some(Self { library, lookup: lookup..lookup + len, slots: slots..slots + len, bound, size, base }).filter(|t| t.here(pos).is_some())
    }

    pub fn here(&self, pos: u64) -> Option<Range<u64>> {
        [&self.lookup, &self.slots].into_iter().find(|r| r.contains(&pos)).cloned()
    }

    pub(super) fn row(&self, input: &Input, i: u64) -> Vec<Cell> {
        let Some(image) = input.env.image else { return vec![] };
        let wanted = uint(input, self.lookup.start + i * self.size, self.size).unwrap_or(0);
        let name = if wanted >> (self.size * 8 - 1) == 1 {
            Cell { text: format!("ordinal {}", wanted & 0xFFFF), target: None }
        } else {
            let target = image.va_to_offset(self.base.wrapping_add(wanted));
            Cell { text: target.map(|t| text(input, t + 2)).unwrap_or_default(), target }
        };
        let slot = self.slots.start + i * self.size;
        let shown = image.offset_to_va(slot).unwrap_or(slot);
        let value = uint(input, slot, self.size).filter(|_| self.bound);
        let address = value.map_or(Cell::default(), |v| Cell { text: format!("{v:X}"), target: image.va_to_offset(v) });
        vec![name, Cell { text: format!("{shown:X}"), target: Some(slot) }, address]
    }
}

fn text(input: &Input, at: u64) -> String {
    let b = input.env.snap.slice(at.min(input.env.snap.len())..at.saturating_add(512).min(input.env.snap.len()));
    String::from_utf8_lossy(&b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())]).into_owned()
}
