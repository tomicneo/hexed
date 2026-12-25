//! What was seen while a file ran, by place. Kept with the build of the file, not with its path.
//!
//! Only `Debugger::observe` folds. Whoever shows a fact asks `Evidence`, which compares the bytes
//! first. `Digest` is what all sightings agree on, for `know::assemble`.
use super::image;
use crate::dbg::{Batch, Entry, Keepable, Module, Region, Spot, What, Writer, keep};
use iced_x86::{Decoder, DecoderOptions, FlowControl, OpKind, Register};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs, io,
    ops::Range,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex, PoisonError},
    time::SystemTime,
};

/// Places kept for one module. Past that new ones are not added.
pub const MARKS: usize = 100_000;
pub const CODE: usize = 50_000;
const ROUNDS: usize = 32;
const TARGETS: usize = 8;
const USES: usize = 8;
const ERRORS: usize = 4;
/// Characters of a name that a program gave.
const NAME: usize = 1000;
/// Calls that have yet to return. One that was left by `longjmp` never does.
const OPEN: usize = 10_000;
/// Bytes all files in `Store::folder` may take.
const DISK: u64 = 200 << 20;

/// Fills the buffer from an address, and says how much was there.
pub type Read<'a> = &'a dyn Fn(u64, &mut [u8]) -> usize;

/// Which build of a file. Read from the headers, so memory and disk agree. No path in it.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct Build {
    pub stamp: u32,
    pub size: u32,
    pub sum: u32,
    /// GUID and age of the PDB.
    pub debug: Option<([u8; 16], u32)>,
}

#[derive(Clone, Debug, Default)]
pub struct Seen {
    pub build: Option<Build>,
    /// Other modules that targets and data point into, with their names.
    pub others: Vec<(Build, String)>,
    /// At most 32; past that the two oldest become one.
    pub rounds: Vec<Round>,
    /// By rva of a function start or a block.
    pub marks: BTreeMap<u32, Marked>,
    /// By rva of an instruction.
    pub code: BTreeMap<u32, Code>,
    /// Goes up with every change.
    pub version: u64,
}

/// One stretch of learning.
#[derive(Clone, Debug, Default)]
pub struct Round {
    pub name: String,
    /// Something in the program had been changed.
    pub changed: bool,
    /// Every place was watched, so what is missing did not run.
    pub complete: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Marked {
    pub print: Print,
    /// The start of a function rather than a block.
    pub start: bool,
    /// One bit per round.
    pub marked: u32,
    pub ran: u32,
    pub order: u32,
}

#[derive(Clone, Debug, Default)]
pub struct Code {
    pub print: Print,
    pub hits: u32,
    pub at_least: bool,
    pub taken: u32,
    pub not_taken: u32,
    /// At most 8, and whether there were more.
    pub to: Vec<To>,
    pub more: bool,
    /// What kind of thing it was each time.
    pub args: [Kinds; 6],
    pub value: Kinds,
    /// At most 8, and whether there were more.
    pub uses: Vec<Use>,
    pub more_uses: bool,
    /// At most 4 distinct last errors, of calls that are known to have failed.
    pub errors: Vec<u32>,
}

/// Recognises the bytes a fact was seen on, wherever they are loaded.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Print {
    /// crc32 of the bytes, with only the fields named by the relocation table reduced by the slide.
    pub exact: u32,
    /// The same over the function or block.
    pub around: u32,
}

#[derive(Clone, PartialEq, Debug)]
pub struct To {
    /// 0 is this file, else `others[n - 1]`.
    pub build: u16,
    pub rva: u32,
    pub name: Option<String>,
    pub hits: u32,
}

/// What a value was, as far as all sightings agree. Decided by the engine when it makes the entry.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Kinds(pub u16);

impl Kinds {
    /// Not seen, or nobody could tell. Leaves an agreement as it is.
    pub const UNKNOWN: Kinds = Kinds(0);
    pub const ZERO: u16 = 1;
    pub const SMALL: u16 = 1 << 1;
    pub const TEXT: u16 = 1 << 2;
    pub const WIDE: u16 = 1 << 3;
    pub const CODE: u16 = 1 << 4;
    pub const DATA: u16 = 1 << 5;
    pub const HEAP: u16 = 1 << 6;
    pub const STACK: u16 = 1 << 7;
    pub const HANDLE: u16 = 1 << 8;
    /// More than one sighting, so that what is left is an agreement.
    const AGAIN: u16 = 1 << 14;
    /// Tells "seen, and nothing in common" from "not seen".
    const SEEN: u16 = 1 << 15;

    /// One sighting, from the bits above.
    pub fn of(bits: u16) -> Self {
        Self(bits | Self::SEEN)
    }
    pub fn has(self, bit: u16) -> bool {
        self.0 & bit != 0
    }
    /// What this and another sighting have in common.
    pub fn and(self, other: Self) -> Self {
        match (self, other) {
            (Self::UNKNOWN, k) | (k, Self::UNKNOWN) => k,
            _ => Self(self.0 & other.0 | Self::AGAIN),
        }
    }
    /// What several sightings agree on. `None` for a single one, which is only worth a remark, and
    /// when they have nothing in common.
    pub fn agreed(self) -> Option<Self> {
        let bits = self.0 & !(Self::SEEN | Self::AGAIN);
        (self.has(Self::AGAIN) && bits != 0).then_some(Self(bits))
    }
}

/// The data side of an instruction. Never a heap address, which means nothing in the next run.
#[derive(Clone, PartialEq, Debug)]
pub struct Use {
    /// Register the address was made from, or `Use::NO_BASE`, and the displacement.
    pub base: u8,
    pub disp: i32,
    pub size: u8,
    pub write: bool,
    pub data: Data,
    pub hits: u32,
}

impl Use {
    pub const NO_BASE: u8 = u8::MAX;
}

#[derive(Clone, PartialEq, Debug)]
pub enum Data {
    /// `build` as in `To`.
    Module { build: u16, rva: u32 },
    /// From the stack pointer at the function's entry.
    Stack(i32),
    /// Type and offset in it.
    Field(String, u32),
    /// Size of a heap block and offset in it.
    Block(u32, u32),
    Elsewhere,
}

/// What folding needs besides the entries. Field and block are best effort.
pub struct Folder<'a> {
    pub modules: &'a [Module],
    pub regions: &'a [Region],
    /// The round under way: its number, as in `Ran::round`, and what to call it.
    pub round: (u32, &'a str),
    /// The entries are those of a recording, whose numbers mean nothing outside of it.
    pub recorded: bool,
    pub bytes: Read<'a>,
    /// Whether a function of this name says with its result that it failed, and sets the last error.
    pub failed: &'a dyn Fn(&str, u64) -> bool,
    pub field: &'a dyn Fn(&Entry) -> Option<(String, u32)>,
    pub block: &'a dyn Fn(u64) -> Option<(u64, u64)>,
}

/// What it takes to recognise the code of a file wherever it is loaded.
#[derive(Debug)]
struct Shape {
    bits: u32,
    /// Fields the loader adds the slide to, sorted.
    moved: Vec<(u32, u8)>,
    /// From the table for unwinding, sorted. Empty for 32-bit files, which have none.
    functions: Vec<Range<u32>>,
}

impl Shape {
    /// Code further from its start than this does not count as being around it.
    const AROUND: u32 = 64 << 10;

    /// `read` answers by rva. `None` when the headers are not there.
    fn of(read: Read) -> Option<Self> {
        let u32 = |rva: u64| {
            let mut b = [0; 4];
            (read(rva, &mut b) == 4).then(|| u32::from_le_bytes(b))
        };
        let pe = u32(0x3C)? as u64;
        let bits = if u32(pe + 24)? as u16 == 0x20B { 64 } else { 32 };
        let mut moved = image::relocations(read);
        moved.sort_unstable();
        let mut functions = vec![];
        if bits == 64 && u32(pe + 4)? as u16 == 0x8664 {
            let (at, len) = (u32(pe + 24 + 112 + 3 * 8)?, u32(pe + 24 + 112 + 3 * 8 + 4)?);
            let mut b = vec![0; len.min(64 << 20) as usize];
            let n = if at == 0 { 0 } else { read(at as u64, &mut b) };
            let number = |b: &[u8]| u32::from_le_bytes(b.try_into().unwrap());
            functions.extend(b[..n].chunks_exact(12).map(|e| number(&e[..4])..number(&e[4..8])).filter(|r| r.start < r.end));
            functions.sort_unstable_by_key(|r| r.start);
        }
        Some(Self { bits, moved, functions })
    }

    /// The bytes as they would be in a file that wants to be loaded at 0.
    fn bytes(&self, range: Range<u32>, base: u64, read: Read) -> Vec<u8> {
        let mut b = vec![0; range.len()];
        let n = read(range.start as u64, &mut b);
        b.truncate(n);
        let from = self.moved.partition_point(|m| m.0 < range.start);
        for &(at, size) in self.moved[from..].iter().take_while(|m| m.0 < range.end) {
            let at = (at - range.start) as usize;
            let Some(field) = b.get_mut(at..at + size as usize) else { continue };
            let mut v = [0; 8];
            v[..field.len()].copy_from_slice(field);
            field.copy_from_slice(&u64::from_le_bytes(v).wrapping_sub(base).to_le_bytes()[..size as usize]);
        }
        b
    }

    /// Of the instruction alone. `None` if there is none.
    fn exact(&self, rva: u32, base: u64, read: Read) -> Option<u32> {
        let mut b = self.bytes(rva..rva.checked_add(15)?, base, read);
        let i = Decoder::with_ip(self.bits, &b, rva as u64, DecoderOptions::NONE).decode();
        b.truncate(i.len());
        (!i.is_invalid()).then(|| crc32fast::hash(&b))
    }

    /// The function that has this in it, or else the code from here to where it goes elsewhere.
    fn function(&self, rva: u32, base: u64, read: Read) -> Range<u32> {
        let known = self.functions.partition_point(|r| r.start <= rva).checked_sub(1).map(|i| self.functions[i].clone());
        if let Some(r) = known.filter(|r| r.contains(&rva)) {
            return r.start..r.end.min(r.start.saturating_add(Self::AROUND));
        }
        let b = self.bytes(rva..rva.saturating_add(4096), base, read);
        let mut end = rva;
        for i in &mut Decoder::with_ip(self.bits, &b, rva as u64, DecoderOptions::NONE) {
            end = rva + (i.ip() as u32 - rva) + i.len() as u32;
            if i.is_invalid() || matches!(i.flow_control(), FlowControl::Return | FlowControl::UnconditionalBranch | FlowControl::IndirectBranch | FlowControl::Interrupt) {
                break;
            }
        }
        rva..end
    }

    fn around(&self, function: Range<u32>, base: u64, read: Read) -> u32 {
        crc32fast::hash(&self.bytes(function, base, read))
    }
}

/// Worked out once for each place while a batch is folded.
struct Prints<'a> {
    modules: &'a [Module],
    bytes: Read<'a>,
    exact: HashMap<Spot, Option<Print>>,
    around: HashMap<(u16, u32), u32>,
}

impl Prints<'_> {
    /// `None` when nothing can be read, such as after the program has ended.
    fn of(&mut self, shapes: &Shapes, at: Spot) -> Option<Print> {
        if let Some(p) = self.exact.get(&at) {
            return *p;
        }
        let mut work_out = || {
            let m = at.module(self.modules)?;
            let rva = u32::try_from(at.offset).ok()?;
            let read: Read = &|rva, out| (self.bytes)(m.base.wrapping_add(rva), out);
            let shape = shapes.get(m.build.as_ref()?, read)?;
            let exact = shape.exact(rva, m.base, read)?;
            let function = shape.function(rva, m.base, read);
            let around = *self.around.entry((at.module, function.start)).or_insert_with(|| shape.around(function, m.base, read));
            Some(Print { exact, around })
        };
        let p = work_out();
        self.exact.insert(at, p);
        p
    }
}

#[derive(Default)]
struct Shapes(Mutex<HashMap<Build, Arc<Shape>>>);

impl Shapes {
    fn get(&self, b: &Build, read: Read) -> Option<Arc<Shape>> {
        let mut known = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(s) = known.get(b) {
            return Some(s.clone());
        }
        let s = Arc::new(Shape::of(read)?);
        known.insert(b.clone(), s.clone());
        Some(s)
    }

    fn holds(&self, b: &Build, rva: u32, p: &Print, base: u64, read: Read) -> bool {
        self.get(b, read).and_then(|s| s.exact(rva, base, read)) == Some(p.exact)
    }
}

/// A call that has yet to return: where, what, and the name of that.
struct Open {
    at: Spot,
    to: Spot,
    name: Option<Arc<str>>,
}

/// All `Seen` of the session, owned by the UI thread: one per build, however many tabs show it.
#[derive(Default)]
pub struct Store {
    /// Where it is kept between sessions. Without one, as in tests, nothing is read or written.
    pub folder: Option<PathBuf>,
    /// Shared with whoever makes a digest, which takes longer than a frame may.
    by: HashMap<Build, Arc<Seen>>,
    shapes: Arc<Shapes>,
    /// By `seq`, which begins again with every start.
    open: BTreeMap<u64, Open>,
    /// Which of `Seen::rounds` a round of this start is.
    rounds: HashMap<(Build, u32), u32>,
    /// Rounds in which a mark found no room.
    cut: HashSet<(Build, u32)>,
    /// The user has changed something in this run, so its rounds are marked.
    changed: bool,
    /// Functions that were under way when the round began.
    under_way: HashSet<(Build, u32)>,
    /// Builds that were looked for on disk, and the version of each that is there.
    asked: HashSet<Build>,
    written: HashMap<Build, u64>,
    /// Builds of Windows itself. Nothing about them is written.
    system: HashSet<Build>,
}

impl Store {
    pub fn get(&self, b: &Build) -> Option<&Seen> {
        self.by.get(b).map(|s| &**s)
    }

    /// Makes the digest of what is known now of the builds in a document, given where each begins and
    /// then the bytes by address. For a thread in the background: every fact is compared with the bytes.
    pub fn digest(&self, builds: &[(Build, u64)]) -> Option<impl FnOnce(Read) -> Digest + Send + 'static> {
        let known: Vec<_> = builds.iter().filter_map(|(b, base)| Some((b.clone(), *base, self.by.get(b)?.clone()))).collect();
        let shapes = self.shapes.clone();
        (!known.is_empty()).then_some(move |read: Read<'_>| {
            let mut d = Digest::default();
            for (b, base, seen) in &known {
                let read = |rva: u64, out: &mut [u8]| read(base.wrapping_add(rva), out);
                let Some(shape) = shapes.get(b, &read) else { continue };
                let holds = |rva: u32, p: &Print| shape.exact(rva, *base, &read) == Some(p.exact);
                let home = |n: u16| known.iter().find(|k| seen.of(n) == Some(&k.0)).map(|k| k.1);
                seen.digest(*base, &holds, &home, &mut d);
                d.slots.extend(seen.slots(shape.bits, *base, &read, &holds));
            }
            d
        })
    }

    /// Finds out which functions of a file ran, given where it begins and its bytes by rva. `round` is
    /// the one under way, as in `Ran::round`; `changed` counts those rounds as well in which something
    /// in the program had been changed. Like `digest`, a large file is for a thread in the background.
    pub fn functions(&self, b: &Build, round: u32, changed: bool) -> Option<impl FnOnce(u64, Read) -> Functions + Send + 'static> {
        let seen = self.by.get(b)?;
        let counted = seen.those(|r| changed || !r.changed);
        // Of this start alone: what ran yesterday is still new to the button pressed today.
        let bit = |n: u32| self.rounds.get(&(b.clone(), n)).map_or(0, |i| 1 << i);
        let (now, before) = (bit(round) & counted, (0..round).fold(0, |all, n| all | bit(n)));
        let known = seen.marks.iter().filter(|(_, m)| m.start).map(|(&rva, m)| (rva, m, seen.idle(m, counted))).filter(|(_, m, idle)| *idle || m.ran & counted != 0);
        let new = |rva: u32, m: &Marked| before != 0 && m.ran & now != 0 && m.ran & before == 0 && !self.under_way.contains(&(b.clone(), rva));
        let marks: Vec<_> = known.map(|(rva, m, idle)| (rva, m.print, idle, new(rva, m))).collect();
        // What was stepped into or logged ran as well, but nobody wrote down in which round.
        let called = seen.code.iter().filter(|(rva, c)| changed && c.is_start(**rva) && !seen.marks.get(rva).is_some_and(|m| m.ran != 0));
        let called: Vec<_> = called.map(|(rva, c)| (*rva, c.print)).collect();
        let (b, shapes) = (b.clone(), self.shapes.clone());
        Some(move |base: u64, read: Read<'_>| {
            let mut out = Functions::default();
            let Some(shape) = shapes.get(&b, read) else { return out };
            let holds = |rva: u32, p: &Print| shape.exact(rva, base, read) == Some(p.exact);
            for (rva, _, idle, new) in marks.into_iter().filter(|m| holds(m.0, &m.1)) {
                if idle { &mut out.idle } else { &mut out.ran }.push(rva);
                out.new.extend(new.then_some(rva));
            }
            if !called.is_empty() {
                out.ran.extend(called.iter().filter(|c| holds(c.0, &c.1)).map(|c| c.0));
                out.ran.sort_unstable();
                out.idle.retain(|rva| out.ran.binary_search(rva).is_err());
            }
            out
        })
    }

    /// Goes up with every change to anything.
    pub fn version(&self) -> u64 {
        self.by.values().map(|s| s.version + 1).sum()
    }

    /// Bytes of a file that any instruction was seen to use, in whichever file that is, and how often.
    pub fn used<'a>(&'a self, b: &'a Build) -> impl Iterator<Item = (Range<u32>, u32)> + 'a {
        self.by.values().flat_map(move |s| {
            // The number this file has among those the other one knows.
            let own = (0..=s.others.len() as u16).find(|n| s.of(*n) == Some(b));
            s.code.values().filter(move |_| own.is_some()).flat_map(|c| &c.uses).filter_map(move |u| match u.data {
                Data::Module { build, rva } if Some(build) == own => Some((rva..rva.saturating_add(u.size.max(1) as u32), u.hits)),
                _ => None,
            })
        })
    }

    /// Whether anything ran in the last round of this start, apart from what was under way when it began.
    pub fn ran_in(&self, round: u32) -> bool {
        let fresh = |b: &Build, i: u32, (rva, m): (&u32, &Marked)| m.ran >> i & 1 != 0 && !self.under_way.contains(&(b.clone(), *rva));
        self.rounds.iter().any(|((b, n), &i)| *n == round && self.by.get(b).is_some_and(|s| s.marks.iter().any(|m| fresh(b, i, m))))
    }

    /// Call a round of this start something else.
    pub fn name_round(&mut self, round: u32, name: &str) {
        for ((b, _), i) in self.rounds.iter().filter(|r| r.0.1 == round) {
            if let Some(s) = self.by.get_mut(b).map(Arc::make_mut)
                && let Some(r) = s.rounds.get_mut(*i as usize)
            {
                (r.name, s.version) = (name.into(), s.version + 1);
            }
        }
    }

    /// The function that was the first of the new ones to run in the last round that watched a file.
    pub fn newest(&self, b: &Build) -> Option<u32> {
        let seen = self.by.get(b)?;
        let rounds = || self.rounds.iter().filter(|r| r.0.0 == *b);
        let last = rounds().max_by_key(|r| r.0.1)?.1;
        let before = rounds().filter(|r| r.1 != last).fold(0u32, |all, r| all | 1 << r.1);
        let new = seen.marks.iter().filter(|(rva, m)| m.start && m.ran >> last & 1 != 0 && m.ran & before == 0 && !self.under_way.contains(&(b.clone(), **rva)));
        new.filter(|_| before != 0).min_by_key(|m| m.1.order).map(|m| *m.0)
    }

    /// A round begins while these functions are on the stack of a thread. They count as running in
    /// it, though no mark at their start will say so, and none of them is new.
    pub fn under_way(&mut self, functions: impl IntoIterator<Item = (Build, u32)>) {
        self.under_way = functions.into_iter().collect();
    }

    /// Another program starts, whose rounds and calls are counted from 0 again.
    pub fn started(&mut self) {
        self.open.clear();
        self.rounds.clear();
        self.cut.clear();
        self.under_way.clear();
        self.changed = false;
    }

    /// Whether the instruction that a fact was seen on is there now. `read` answers by rva.
    pub fn holds(&self, b: &Build, rva: u32, p: &Print, base: u64, read: Read) -> bool {
        self.shapes.holds(b, rva, p, base, read)
    }

    /// Whether the function or block around it is still the same as well.
    pub fn undisturbed(&self, b: &Build, rva: u32, p: &Print, base: u64, read: Read) -> bool {
        self.shapes.get(b, read).is_some_and(|s| s.around(s.function(rva, base, read), base, read) == p.around)
    }

    /// Take in what the engine handed over. Returns the builds something new is known about.
    pub fn fold(&mut self, b: &Batch, f: &Folder) -> Vec<Build> {
        // What earlier sessions saw is of use before anything new is seen.
        f.modules.iter().filter_map(|m| m.build.as_ref()).for_each(|b| self.load(b));
        let mut prints = Prints { modules: f.modules, bytes: f.bytes, exact: HashMap::new(), around: HashMap::new() };
        let mut touched = HashSet::new();
        self.fold_marks(b, f, &mut prints, &mut touched);
        // The numbers of a recording must not be taken for those of the run.
        let run = f.recorded.then(|| std::mem::take(&mut self.open));
        for e in &b.entries {
            self.fold_entry(e, f, &mut prints, b.dropped > 0, &mut touched);
        }
        if let Some(run) = run {
            self.open = run;
        }
        self.changed |= b.entries.iter().any(|e| e.changed);
        if self.changed {
            for ((build, round), i) in &self.rounds {
                if *round == f.round.0
                    && let Some(r) = self.by.get_mut(build).map(Arc::make_mut).and_then(|s| s.rounds.get_mut(*i as usize))
                    && !std::mem::replace(&mut r.changed, true)
                {
                    touched.insert(build.clone());
                }
            }
        }
        for b in &touched {
            if let Some(s) = self.by.get_mut(b).map(Arc::make_mut) {
                s.version += 1;
            }
        }
        touched.into_iter().collect()
    }

    /// What is known of the module a place is in, and the place in it.
    fn module(&mut self, at: Spot, modules: &[Module]) -> Option<(Build, u32)> {
        let m = at.module(modules)?;
        let (build, rva) = (m.build.as_ref()?, u32::try_from(at.offset).ok()?);
        if !self.by.contains_key(build) {
            self.by.insert(build.clone(), Arc::new(Seen { build: Some(build.clone()), ..Default::default() }));
        }
        if of_windows(&m.path) {
            self.system.insert(build.clone());
        }
        Some((build.clone(), rva))
    }

    fn fold_marks(&mut self, b: &Batch, f: &Folder, prints: &mut Prints, touched: &mut HashSet<Build>) {
        for p in &b.marked {
            let Some((build, rva)) = self.module(p.at, f.modules) else { continue };
            let bit = 1 << self.round(&build, p.round, f);
            let seen = self.by.get_mut(&build).map(Arc::make_mut).unwrap();
            touched.insert(build.clone());
            let print = prints.of(&self.shapes, p.at);
            let room = seen.marks.len() < MARKS;
            match (seen.marks.get_mut(&rva), print) {
                (Some(m), print) => {
                    // The program has put other code there since.
                    if let Some(p) = print.filter(|p| p.exact != m.print.exact) {
                        *m = Marked { print: p, ..Default::default() };
                    }
                    m.start |= p.start;
                    m.marked |= bit;
                }
                (None, Some(print)) if room => {
                    seen.marks.insert(rva, Marked { print, start: p.start, marked: bit, ..Default::default() });
                }
                _ => drop(self.cut.insert((build.clone(), p.round))),
            }
            if p.round == f.round.0
                && self.under_way.contains(&(build, rva))
                && let Some(m) = seen.marks.get_mut(&rva)
            {
                m.ran |= bit;
            }
        }
        for r in &b.ran {
            let Some((build, rva)) = self.module(r.at, f.modules) else { continue };
            let bit = 1 << self.round(&build, r.round, f);
            // Each one was announced when it was put there.
            if let Some(m) = self.by.get_mut(&build).map(Arc::make_mut).and_then(|s| s.marks.get_mut(&rva)) {
                (m.ran, m.marked, m.order) = (m.ran | bit, m.marked | bit, r.order);
                touched.insert(build);
            }
        }
        if let Some(round) = b.complete {
            for ((build, _), i) in self.rounds.iter().filter(|r| r.0.1 == round && !self.cut.contains(r.0)) {
                if let Some(r) = self.by.get_mut(build).map(Arc::make_mut).and_then(|s| s.rounds.get_mut(*i as usize)) {
                    r.complete = true;
                    touched.insert(build.clone());
                }
            }
        }
        // Marks can still follow for a round that was complete before.
        for (build, round) in &self.cut {
            if let Some(i) = self.rounds.get(&(build.clone(), *round))
                && let Some(r) = self.by.get_mut(build).map(Arc::make_mut).and_then(|s| s.rounds.get_mut(*i as usize))
            {
                r.complete = false;
            }
        }
    }

    /// The bit of a round of this start in what is known of a file.
    fn round(&mut self, build: &Build, round: u32, f: &Folder) -> u32 {
        let key = (build.clone(), round);
        if let Some(i) = self.rounds.get(&key) {
            return *i;
        }
        let seen = self.by.get_mut(build).map(Arc::make_mut).unwrap();
        if seen.rounds.len() == ROUNDS {
            seen.join_oldest();
            self.rounds.iter_mut().filter(|r| r.0.0 == *build).for_each(|r| *r.1 = r.1.saturating_sub(1));
        }
        let name = if round == f.round.0 { f.round.1 } else { "" };
        seen.rounds.push(Round { name: name.into(), ..Default::default() });
        let i = seen.rounds.len() as u32 - 1;
        self.rounds.insert(key, i);
        i
    }

    /// What is known of an instruction, made if there is room. `None` as well while the bytes it was
    /// seen on are away: those the user changes may come back.
    fn place(&mut self, at: Spot, e: &Entry, f: &Folder, prints: &mut Prints) -> Option<(&mut Seen, u32)> {
        let (build, rva) = self.module(at, f.modules)?;
        let print = prints.of(&self.shapes, at);
        let seen = self.by.get_mut(&build).map(Arc::make_mut)?;
        let room = seen.code.len() < CODE;
        match (seen.code.get_mut(&rva), print) {
            // Gone with the program, but it was the same place all along.
            (Some(_), None) => {}
            (Some(c), Some(p)) if p.exact == c.print.exact => {
                if !e.changed {
                    c.print.around = p.around;
                }
            }
            (Some(_), Some(_)) if e.changed => return None,
            // The program itself has put other code there.
            (Some(c), Some(print)) => *c = Code { print, ..Default::default() },
            (None, Some(print)) if room => drop(seen.code.insert(rva, Code { print, ..Default::default() })),
            (None, _) => return None,
        }
        Some((seen, rva))
    }

    fn fold_entry(&mut self, e: &Entry, f: &Folder, prints: &mut Prints, lost: bool, touched: &mut HashSet<Build>) {
        let all = match keep(e) {
            Keepable::Nothing => return,
            Keepable::Places => false,
            Keepable::All => true,
        };
        let n = e.times;
        match &e.what {
            // Where it went after a change says nothing about where it goes.
            What::Branch { .. } if !all => return,
            // It is not sure that this instruction did it.
            What::Access { writer: Writer::JustBefore | Writer::Outside, .. } => return,
            What::Branch { .. } | What::Went { .. } | What::Call { .. } | What::Access { .. } | What::Logged { .. } | What::Answered(_) => {}
            What::Return { call, kind, error, value } => {
                let Some(c) = self.open.remove(call) else { return };
                // The last error after a call that went well, or that never sets it, is that of another one.
                let failed = all && *error != 0 && c.name.as_deref().is_some_and(|name| (f.failed)(name, *value));
                for at in [Some(c.at), Some(c.to).filter(|to| *to != c.at)].into_iter().flatten() {
                    let Some((seen, rva)) = self.place(at, e, f, prints) else { continue };
                    let code = seen.code.get_mut(&rva).unwrap();
                    code.value = code.value.and(*kind);
                    if failed && !code.errors.contains(error) && code.errors.len() < ERRORS {
                        code.errors.push(*error);
                    }
                    touched.extend(seen.build.clone());
                }
                return;
            }
            _ => return,
        }
        // Worked out first, because it needs the store.
        let data = if let What::Access { address, to, frame, .. } = &e.what { Some(landed(e, *address, *to, *frame, f)) } else { None };
        if let Some((seen, rva)) = self.place(e.at, e, f, prints) {
            touched.extend(seen.build.clone());
            let code = seen.code.get_mut(&rva).unwrap();
            code.hits = code.hits.saturating_add(n);
            code.at_least |= e.at_least || lost;
            match &e.what {
                What::Branch { taken } => {
                    let c = if *taken { &mut code.taken } else { &mut code.not_taken };
                    *c = c.saturating_add(n);
                }
                What::Went { to, name } => seen.went(rva, *to, name.as_deref(), n, f.modules),
                What::Call { to, name, kinds, .. } => {
                    code.agree(kinds);
                    seen.went(rva, *to, name.as_deref(), n, f.modules);
                }
                What::Access { write, size, base, .. } => seen.used(rva, *write, *size, *base, data.unwrap(), n, f.modules),
                _ => {}
            }
        }
        if let What::Call { to, name, kinds, .. } = &e.what {
            // What a function is given is known at the function too. Others may call it as well.
            if *to != e.at
                && let Some((seen, rva)) = self.place(*to, e, f, prints)
            {
                touched.extend(seen.build.clone());
                let code = seen.code.get_mut(&rva).unwrap();
                (code.hits, code.at_least) = (code.hits.saturating_add(n), true);
                code.agree(kinds);
            }
            if self.open.len() == OPEN {
                self.open.pop_first();
            }
            self.open.insert(e.seq, Open { at: e.at, to: *to, name: name.clone() });
        }
    }

    /// Fetch what earlier sessions left about a file. Cheap when it is there already.
    pub fn load(&mut self, b: &Build) {
        let Some(folder) = &self.folder else { return };
        if !self.asked.insert(b.clone()) || self.by.contains_key(b) {
            return;
        }
        let path = folder.join(file_name(b));
        if let Some(s) = fs::read(&path).ok().and_then(|d| disk::read(&d)).filter(|s| s.build.as_ref() == Some(b)) {
            // Files that are not used for the longest time go first.
            let _ = fs::File::options().write(true).open(&path).and_then(|f| f.set_modified(SystemTime::now()));
            self.written.insert(b.clone(), s.version);
            self.by.insert(b.clone(), Arc::new(s));
        }
    }

    /// Write down what has changed since the last time.
    pub fn save(&mut self) {
        let Some(folder) = self.folder.clone() else { return };
        let mut any = false;
        for (b, s) in &self.by {
            let empty = s.marks.is_empty() && s.code.is_empty();
            if empty || self.system.contains(b) || self.written.get(b) == Some(&s.version) {
                continue;
            }
            // What cannot be written now is tried again the next time.
            if write_file(&folder, &file_name(b), &disk::write(s)).is_ok() {
                self.written.insert(b.clone(), s.version);
                any = true;
            }
        }
        if any {
            make_room(&folder, DISK);
        }
    }

    /// Delete everything about a file, on disk too.
    pub fn forget(&mut self, b: &Build) {
        self.by.remove(b);
        self.written.remove(b);
        self.rounds.retain(|r, _| r.0 != *b);
        self.cut.retain(|r| r.0 != *b);
        self.under_way.retain(|f| f.0 != *b);
        self.open.clear();
        if let Some(folder) = &self.folder {
            let _ = fs::remove_file(folder.join(file_name(b)));
        }
    }
}

/// What an access went to. Never the address, which means nothing in the next run.
enum Landed {
    In(Spot),
    At(Data),
}

fn landed(e: &Entry, address: u64, to: Option<Spot>, frame: Option<i32>, f: &Folder) -> Landed {
    if let Some(to) = to.filter(|t| t.module(f.modules).is_some()) {
        return Landed::In(to);
    }
    Landed::At(if let Some(at) = frame {
        Data::Stack(at)
    } else if let Some((ty, at)) = (f.field)(e) {
        Data::Field(ty, at)
    } else {
        let block = (f.block)(address).and_then(|(start, size)| Some(Data::Block(u32::try_from(size).ok()?, u32::try_from(address.checked_sub(start)?).ok()?)));
        block.unwrap_or(Data::Elsewhere)
    })
}

impl Code {
    fn agree(&mut self, kinds: &[Kinds; 6]) {
        for (a, k) in self.args.iter_mut().zip(kinds) {
            *a = a.and(*k);
        }
    }

    /// Whether what was passed and returned here is that of a function which begins here, rather than
    /// that of a call: only a call goes somewhere. One logged at its first instruction goes to itself.
    fn is_start(&self, rva: u32) -> bool {
        let called = self.value != Kinds::UNKNOWN || self.args != [Kinds::UNKNOWN; 6];
        called && (self.to.is_empty() && !self.more || self.to.iter().any(|t| (t.build, t.rva) == (0, rva)))
    }

    /// The one place where it always went.
    fn target(&self, rva: u32) -> Option<&To> {
        match &self.to[..] {
            [t] if !self.more && (t.build, t.rva) != (0, rva) => Some(t),
            _ => None,
        }
    }
}

impl Seen {
    /// The build that a number in `To` and `Data` stands for.
    pub fn of(&self, build: u16) -> Option<&Build> {
        match build {
            0 => self.build.as_ref(),
            n => self.others.get(n as usize - 1).map(|o| &o.0),
        }
    }

    /// The number of a module in `To` and `Data`. `None` if nobody knows its build.
    fn number(&mut self, m: &Module) -> Option<u16> {
        let b = m.build.as_ref()?;
        if self.build.as_ref() == Some(b) {
            return Some(0);
        }
        let i = self.others.iter().position(|o| o.0 == *b).unwrap_or_else(|| {
            self.others.push((b.clone(), m.name.clone()));
            self.others.len() - 1
        });
        u16::try_from(i + 1).ok()
    }

    fn went(&mut self, rva: u32, to: Spot, name: Option<&str>, n: u32, modules: &[Module]) {
        let there = to.module(modules).and_then(|m| Some((self.number(m)?, u32::try_from(to.offset).ok()?)));
        let c = self.code.get_mut(&rva).unwrap();
        // An address outside of all files cannot be kept, only that there was one.
        let Some((build, to)) = there else { return c.more = true };
        if let Some(t) = c.to.iter_mut().find(|t| (t.build, t.rva) == (build, to)) {
            t.hits = t.hits.saturating_add(n);
            t.name = t.name.take().or(name.map(Into::into));
        } else if c.to.len() < TARGETS {
            c.to.push(To { build, rva: to, name: name.map(Into::into), hits: n });
        } else {
            c.more = true;
        }
    }

    #[expect(clippy::too_many_arguments)]
    fn used(&mut self, rva: u32, write: bool, size: u8, base: Option<(u8, i64)>, landed: Landed, n: u32, modules: &[Module]) {
        let data = match landed {
            Landed::At(d) => d,
            Landed::In(to) => {
                let there = to.module(modules).and_then(|m| Some((self.number(m)?, u32::try_from(to.offset).ok()?)));
                there.map_or(Data::Elsewhere, |(build, rva)| Data::Module { build, rva })
            }
        };
        let (base, disp) = base.and_then(|(r, d)| Some((r, i32::try_from(d).ok()?))).unwrap_or((Use::NO_BASE, 0));
        let c = self.code.get_mut(&rva).unwrap();
        let same = |u: &&mut Use| (u.base, u.disp, u.size, u.write) == (base, disp, size, write) && u.data == data;
        if let Some(u) = c.uses.iter_mut().find(same) {
            u.hits = u.hits.saturating_add(n);
        } else if c.uses.len() < USES {
            c.uses.push(Use { base, disp, size, write, data, hits: n });
        } else {
            c.more_uses = true;
        }
    }

    /// One bit for each of these rounds, as in `Marked`.
    fn those(&self, which: impl Fn(&Round) -> bool) -> u32 {
        self.rounds.iter().enumerate().filter(|(_, r)| which(r)).fold(0, |all, (i, _)| all | 1 << i)
    }

    fn idle(&self, m: &Marked, counted: u32) -> bool {
        m.ran == 0 && m.marked & counted & self.those(|r| r.complete) != 0
    }

    /// Whether a function or block is known not to have run: a complete round watched it. Of
    /// everything else nothing can be said.
    pub fn did_not_run(&self, m: &Marked) -> bool {
        self.idle(m, u32::MAX)
    }

    /// Make one round of the two oldest. What ran in either of them ran.
    fn join_oldest(&mut self) {
        let old = self.rounds.remove(0);
        let r = &mut self.rounds[0];
        *r = Round { name: "Earlier rounds".into(), changed: r.changed || old.changed, complete: r.complete && old.complete };
        let join = |bits: u32| bits >> 1 | bits & 1;
        for m in self.marks.values_mut() {
            (m.marked, m.ran) = (join(m.marked), join(m.ran));
        }
    }
}

/// Whether a file belongs to Windows.
pub fn of_windows(path: &Path) -> bool {
    static WINDOWS: LazyLock<String> = LazyLock::new(|| std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()).to_string_lossy().to_lowercase());
    let path = path.to_string_lossy().replace('/', "\\").to_lowercase();
    path.strip_prefix(&**WINDOWS).is_some_and(|rest| rest.starts_with('\\'))
}

fn file_name(b: &Build) -> String {
    format!("{:08X}{:08X}{:08X}.bin", b.stamp, b.size, b.sum)
}

/// Written under another name first, so that nobody ever finds half of it.
fn write_file(folder: &Path, name: &str, data: &[u8]) -> io::Result<()> {
    fs::create_dir_all(folder)?;
    let work = folder.join(format!("{name}.{}", std::process::id()));
    fs::write(&work, data)?;
    fs::rename(&work, folder.join(name)).inspect_err(|_| drop(fs::remove_file(&work)))
}

/// Delete what was not used for the longest time until the rest fits.
fn make_room(folder: &Path, limit: u64) {
    let Ok(all) = fs::read_dir(folder) else { return };
    let mut all: Vec<_> = all.flatten().filter_map(|f| f.metadata().ok().filter(|m| m.is_file()).and_then(|m| Some((m.modified().ok()?, m.len(), f.path())))).collect();
    all.sort();
    let mut size: u64 = all.iter().map(|f| f.1).sum();
    for (_, len, path) in all {
        if size <= limit {
            break;
        }
        if fs::remove_file(path).is_ok() {
            size -= len;
        }
    }
}

/// The file format: little-endian, with a checksum at the end.
mod disk {
    use super::*;

    const MAGIC: &[u8; 8] = b"hxseen\0\0";
    /// Goes up with every change of the format. Files of another version are not read.
    pub const VERSION: u32 = 1;

    #[derive(Default)]
    struct Out(Vec<u8>);

    impl Out {
        fn put(&mut self, b: &[u8]) {
            self.0.extend(b);
        }
        fn byte(&mut self, v: u8) {
            self.0.push(v);
        }
        fn short(&mut self, v: u16) {
            self.put(&v.to_le_bytes());
        }
        fn int(&mut self, v: u32) {
            self.put(&v.to_le_bytes());
        }
        fn text(&mut self, t: &str) {
            let t = &t[..t.floor_char_boundary(u16::MAX as usize)];
            self.short(t.len() as u16);
            self.put(t.as_bytes());
        }
        fn list<T>(&mut self, all: impl ExactSizeIterator<Item = T>, mut one: impl FnMut(&mut Self, T)) {
            self.int(all.len() as u32);
            all.for_each(|x| one(self, x));
        }
        fn build(&mut self, b: &Build) {
            [b.stamp, b.size, b.sum].into_iter().for_each(|v| self.int(v));
            self.byte(b.debug.is_some() as u8);
            if let Some((guid, age)) = &b.debug {
                self.put(guid);
                self.int(*age);
            }
        }
        fn print(&mut self, p: &Print) {
            self.int(p.exact);
            self.int(p.around);
        }
    }

    struct In<'a>(&'a [u8]);

    impl In<'_> {
        fn put<const N: usize>(&mut self) -> Option<[u8; N]> {
            let (a, rest) = self.0.split_first_chunk()?;
            self.0 = rest;
            Some(*a)
        }
        fn byte(&mut self) -> Option<u8> {
            Some(self.put::<1>()?[0])
        }
        fn yes(&mut self) -> Option<bool> {
            Some(self.byte()? != 0)
        }
        fn short(&mut self) -> Option<u16> {
            self.put().map(u16::from_le_bytes)
        }
        fn int(&mut self) -> Option<u32> {
            self.put().map(u32::from_le_bytes)
        }
        fn text(&mut self) -> Option<String> {
            let len = self.short()? as usize;
            let (t, rest) = self.0.split_at_checked(len)?;
            self.0 = rest;
            String::from_utf8(t.into()).ok()
        }
        fn list<T>(&mut self, limit: usize, mut one: impl FnMut(&mut Self) -> Option<T>) -> Option<Vec<T>> {
            let n = self.int().filter(|n| *n as usize <= limit)?;
            (0..n).map(|_| one(self)).collect()
        }
        fn build(&mut self) -> Option<Build> {
            let [stamp, size, sum] = [self.int()?, self.int()?, self.int()?];
            let debug = if self.yes()? { Some((self.put()?, self.int()?)) } else { None };
            Some(Build { stamp, size, sum, debug })
        }
        fn print(&mut self) -> Option<Print> {
            Some(Print { exact: self.int()?, around: self.int()? })
        }
    }

    pub fn write(s: &Seen) -> Vec<u8> {
        let mut o = Out::default();
        o.put(MAGIC);
        o.int(VERSION);
        o.build(s.build.as_ref().unwrap());
        o.list(s.others.iter(), |o, (b, name)| {
            o.build(b);
            o.text(name);
        });
        o.list(s.rounds.iter(), |o, r| {
            o.text(&r.name);
            o.byte(r.changed as u8 | (r.complete as u8) << 1);
        });
        o.list(s.marks.iter(), |o, (rva, m)| {
            o.int(*rva);
            o.print(&m.print);
            o.byte(m.start as u8);
            [m.marked, m.ran, m.order].into_iter().for_each(|v| o.int(v));
        });
        o.list(s.code.iter(), |o, (rva, c)| {
            o.int(*rva);
            o.print(&c.print);
            o.byte(c.at_least as u8 | (c.more as u8) << 1 | (c.more_uses as u8) << 2);
            [c.hits, c.taken, c.not_taken].into_iter().for_each(|v| o.int(v));
            o.list(c.to.iter(), |o, t| {
                o.short(t.build);
                o.int(t.rva);
                o.text(t.name.as_deref().unwrap_or_default());
                o.int(t.hits);
            });
            c.args.iter().chain([&c.value]).for_each(|k| o.short(k.0));
            o.list(c.uses.iter(), |o, u| {
                o.byte(u.base);
                o.int(u.disp as u32);
                o.byte(u.size);
                o.byte(u.write as u8);
                o.int(u.hits);
                match &u.data {
                    Data::Module { build, rva } => {
                        o.byte(0);
                        o.short(*build);
                        o.int(*rva);
                    }
                    Data::Stack(at) => {
                        o.byte(1);
                        o.int(*at as u32);
                    }
                    Data::Field(ty, at) => {
                        o.byte(2);
                        o.text(ty);
                        o.int(*at);
                    }
                    Data::Block(size, at) => {
                        o.byte(3);
                        o.int(*size);
                        o.int(*at);
                    }
                    Data::Elsewhere => o.byte(4),
                }
            });
            o.list(c.errors.iter(), |o, e| o.int(*e));
        });
        let sum = crc32fast::hash(&o.0);
        o.int(sum);
        o.0
    }

    /// `None` for anything but a whole file of this version.
    pub fn read(d: &[u8]) -> Option<Seen> {
        let (d, sum) = d.split_last_chunk::<4>()?;
        let mut i = In(d);
        if &i.put()? != MAGIC || i.int()? != VERSION || crc32fast::hash(d) != u32::from_le_bytes(*sum) {
            return None;
        }
        let build = Some(i.build()?);
        let others = i.list(u16::MAX as usize - 1, |i| Some((i.build()?, i.text()?)))?;
        let one_of = |b: u16| Some(b).filter(|b| *b as usize <= others.len());
        let rounds = i.list(ROUNDS, |i| {
            let (name, flags) = (i.text()?, i.byte()?);
            Some(Round { name, changed: flags & 1 != 0, complete: flags & 2 != 0 })
        })?;
        let marks = i.list(MARKS, |i| Some((i.int()?, Marked { print: i.print()?, start: i.yes()?, marked: i.int()?, ran: i.int()?, order: i.int()? })))?;
        let code = i.list(CODE, |i| {
            let (rva, print, flags) = (i.int()?, i.print()?, i.byte()?);
            let [hits, taken, not_taken] = [i.int()?, i.int()?, i.int()?];
            let to = i.list(TARGETS, |i| Some(To { build: one_of(i.short()?)?, rva: i.int()?, name: Some(i.text()?).filter(|n| !n.is_empty()), hits: i.int()? }))?;
            let mut args = [Kinds::UNKNOWN; 6];
            for a in &mut args {
                *a = Kinds(i.short()?);
            }
            let value = Kinds(i.short()?);
            let uses = i.list(USES, |i| {
                let (base, disp, size, write, hits) = (i.byte()?, i.int()? as i32, i.byte()?, i.yes()?, i.int()?);
                let data = match i.byte()? {
                    0 => Data::Module { build: one_of(i.short()?)?, rva: i.int()? },
                    1 => Data::Stack(i.int()? as i32),
                    2 => Data::Field(i.text()?, i.int()?),
                    3 => Data::Block(i.int()?, i.int()?),
                    4 => Data::Elsewhere,
                    _ => return None,
                };
                Some(Use { base, disp, size, write, data, hits })
            })?;
            let errors = i.list(ERRORS, |i| i.int())?;
            Some((rva, Code { print, hits, at_least: flags & 1 != 0, taken, not_taken, to, more: flags & 2 != 0, args, value, uses, more_uses: flags & 4 != 0, errors }))
        })?;
        i.0.is_empty().then(|| Seen { build, others, rounds, marks: marks.into_iter().collect(), code: code.into_iter().collect(), version: 0 })
    }
}

/// Functions of a file by rva, sorted.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Functions {
    pub ran: Vec<u32>,
    /// Ran in the round under way, and in none before it since the program started.
    pub new: Vec<u32>,
    /// Watched in a complete round, without running.
    pub idle: Vec<u32>,
}

/// The small extract that background jobs need, never the whole thing. Counts are left out, so it
/// changes only when there is something new to say. By address of the document, which can show the
/// memory of a program and with it several files.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Digest {
    /// Where an indirect call or jump always went, if the document shows that as well.
    pub targets: BTreeMap<u64, u64>,
    /// What the arguments and results of functions were, by function start.
    pub args: BTreeMap<u64, [Kinds; 6]>,
    pub values: BTreeMap<u64, Kinds>,
    /// Import slots and where they led.
    pub slots: BTreeMap<u64, Slot>,
}

/// The one function that all calls through a pointer went to.
#[derive(Clone, PartialEq, Debug)]
pub struct Slot {
    pub name: String,
    /// The file it is in. Empty for the one that made the calls.
    pub file: String,
}

/// A name as the program gave it, without what would reach beyond it on the screen.
fn clean(name: &str) -> String {
    name.chars().filter(|c| !c.is_control() && !matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')).take(NAME).collect()
}

impl Seen {
    /// Adds what is known of this file, which begins at `base`. `holds` tells whether the bytes a fact
    /// was seen on are there, as what sleeps says nothing, and `home` where a build of `To` begins.
    fn digest(&self, base: u64, holds: &dyn Fn(u32, &Print) -> bool, home: &dyn Fn(u16) -> Option<u64>, d: &mut Digest) {
        let place = |base: u64, rva: u32| base.wrapping_add(rva as u64);
        for (&rva, c) in self.code.iter().filter(|(rva, c)| holds(**rva, &c.print)) {
            let va = place(base, rva);
            d.targets.extend(c.target(rva).and_then(|t| Some((va, place(home(t.build)?, t.rva)))));
            if c.is_start(rva) {
                let args = c.args.map(|k| k.agreed().unwrap_or_default());
                if args != [Kinds::UNKNOWN; 6] {
                    d.args.insert(va, args);
                }
                d.values.extend(c.value.agreed().map(|k| (va, k)));
            }
        }
    }

    /// Pointers that code calls through, and where they led each time.
    fn slots(&self, bits: u32, base: u64, read: Read, holds: &dyn Fn(u32, &Print) -> bool) -> BTreeMap<u64, Slot> {
        let mut out: BTreeMap<u32, (Option<&To>, u32)> = BTreeMap::new();
        for (&rva, c) in self.code.iter().filter(|(rva, c)| !c.to.is_empty() && holds(**rva, &c.print)) {
            let mut b = [0; 15];
            let n = read(rva as u64, &mut b);
            let i = Decoder::with_ip(bits, &b[..n], base.wrapping_add(rva as u64), DecoderOptions::NONE).decode();
            let through = matches!(i.flow_control(), FlowControl::IndirectCall | FlowControl::IndirectBranch) && i.op0_kind() == OpKind::Memory;
            if !through || !matches!(i.memory_base(), Register::None | Register::RIP) || i.memory_index() != Register::None {
                continue;
            }
            let Ok(slot) = u32::try_from(i.memory_displacement64().wrapping_sub(base)) else { continue };
            let went = c.target(rva).filter(|t| t.name.is_some());
            let known = out.entry(slot).or_insert((went, 0));
            // Two libraries can have functions of the same name.
            known.0 = known.0.filter(|k| went.is_some_and(|w| (w.build, w.rva) == (k.build, k.rva)));
            known.1 = known.1.saturating_add(went.map_or(0, |w| w.hits));
        }
        // Once is only a sighting.
        let named = out.into_iter().filter(|(_, (_, hits))| *hits > 1).filter_map(|(slot, (to, _))| {
            let to = to?;
            let file = (to.build as usize).checked_sub(1).and_then(|n| self.others.get(n)).map_or(String::new(), |o| clean(&o.1));
            Some((base.wrapping_add(slot as u64), Slot { name: clean(to.name.as_deref()?), file }))
        });
        named.filter(|(_, s)| !s.name.is_empty()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn files_not_used_for_the_longest_time_go_first() {
        let folder = std::env::temp_dir().join(format!("hexed-room-{}", std::process::id()));
        for i in 0..5u64 {
            write_file(&folder, &format!("{i}.bin"), &[0; 100]).unwrap();
            let f = fs::File::options().write(true).open(folder.join(format!("{i}.bin"))).unwrap();
            // The first was written first, but read last.
            f.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1000 + if i == 0 { 50 } else { i })).unwrap();
        }
        let left = || (0..5).filter(|i| folder.join(format!("{i}.bin")).exists()).collect::<Vec<_>>();
        make_room(&folder, 500);
        assert_eq!(left(), [0, 1, 2, 3, 4]);
        make_room(&folder, 299);
        assert_eq!(left(), [0, 4]);
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn kinds_agree_on_what_they_share() {
        let a = Kinds::of(Kinds::TEXT | Kinds::HEAP);
        assert_eq!(Kinds::UNKNOWN.and(a), a);
        assert_eq!(a.and(Kinds::UNKNOWN), a);
        assert!(a.and(Kinds::of(Kinds::TEXT)).has(Kinds::TEXT));
        let none = a.and(Kinds::of(Kinds::CODE));
        assert_ne!(none, Kinds::UNKNOWN, "a disagreement stays one");
        assert_eq!(none.and(a), none);
        // Two that say the same are an agreement, one is not, and an unknown one changes nothing.
        assert_eq!((a.agreed(), a.and(Kinds::UNKNOWN).agreed(), none.agreed()), (None, None, None));
        assert_eq!(a.and(a).agreed(), Some(Kinds(Kinds::TEXT | Kinds::HEAP)));
    }
}
