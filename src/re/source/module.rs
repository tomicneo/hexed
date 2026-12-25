//! Reads what a PDB says about the code of one module: lines, inlined functions, variables.
//!
//! The records are read by hand. The parser that reads the rest of the PDB skips hidden lines, so
//! that the line before swallows their code, and panics on some of what is damaged or newer than it.
use crate::re::sym::debug::{Map, compact};
use pdb2::PdbInternalSectionOffset;
use std::{collections::HashMap, ops::Range};

/// Code of one line. A line of 0 is code that belongs to no line, which compilers mark as such.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Row {
    pub start: u32,
    pub end: u32,
    pub file: u32,
    pub line: u32,
}

/// One function inlined at one place. Its rows cover what is inlined into it in turn.
pub struct Site {
    /// Number of the function in the PDB, by which its name is found.
    pub id: u32,
    /// The site it lies in, or the function itself.
    pub parent: Option<u32>,
    pub rows: Vec<Row>,
}

/// Where the compiler says a variable, or a part of it, can be found.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Spot {
    Register(u16),
    /// Register and offset, as the register is at that very instruction.
    At(u16, i32),
    /// The address that lies there, plus another offset.
    Behind(u16, i32, i32),
    /// The same with a place as in `Stack`.
    StackBehind(i32, i32),
    /// Offset from the frame pointer of the function, as it is once the frame stands.
    Frame(i32),
    /// Offset from the stack pointer once the frame stands, for x86 from the return address.
    Stack(i32),
    Static(u32),
    Constant(u64),
}

pub struct Piece {
    pub spot: Spot,
    /// Offset in the variable, for one kept in several places.
    pub from: u32,
    /// Only a part of the variable, however much would fit.
    pub part: bool,
    /// Every address where it holds. `None` for all of the scope.
    pub ranges: Option<Vec<Range<u32>>>,
    /// On some way through the code it may not hold the variable yet.
    pub maybe: bool,
}

pub struct Var {
    pub name: String,
    pub ty: u32,
    pub arg: bool,
    pub site: Option<u32>,
    pub scope: Range<u32>,
    pub pieces: Vec<Piece>,
}

impl Var {
    /// About how many bytes it takes.
    pub fn weight(&self) -> usize {
        size_of::<Self>() + self.name.len() + self.pieces.iter().map(|p| size_of::<Piece>() + p.ranges.as_ref().map_or(0, |r| r.len() * 8)).sum::<usize>()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Base {
    #[default]
    None,
    /// The stack pointer once the frame stands.
    Stack,
    /// `rbp`, `ebp`, or another register that the function keeps for this.
    Register(u16),
    /// Where the return address lies.
    Return,
}

#[derive(Default)]
pub struct Function {
    pub name: String,
    pub range: Range<u32>,
    /// Where the frame stands and arguments are in place, as compilers record it. 0 if they did not.
    pub ready: u32,
    /// Optimised, with variables followed through the code.
    pub tracked: bool,
    /// Bytes between the stack pointer and the return address once the frame stands.
    pub frame: u32,
    pub locals: Base,
    pub params: Base,
    pub sites: Vec<Site>,
    /// Made by LLVM, as by clang and rustc.
    pub llvm: bool,
    /// Where its records are among the symbols of the module. `variables` reads what is left out here.
    pub records: Range<u32>,
}

impl Function {
    /// An offset from the stack pointer of the standing frame, counted from the return address.
    pub fn from_return(&self, offset: i32) -> i32 {
        if self.locals == Base::Return || self.params == Base::Return { offset } else { offset.wrapping_sub(self.frame as i32) }
    }
}

#[derive(Default)]
pub struct Module {
    /// By address, without overlaps.
    pub rows: Vec<Row>,
    pub functions: Vec<Function>,
    /// Variables outside of functions that only this module sees.
    pub statics: Vec<Global>,
}

/// A variable outside of functions.
pub struct Global {
    pub name: String,
    pub ty: u32,
    pub rva: u32,
}

impl Module {
    /// About how many bytes it takes.
    pub fn weight(&self) -> usize {
        let site = |s: &Site| size_of::<Site>() + s.rows.len() * size_of::<Row>();
        let function = |f: &Function| size_of::<Function>() + f.name.len() + f.sites.iter().map(site).sum::<usize>();
        let statics = self.statics.iter().map(|g| size_of::<Global>() + g.name.len()).sum::<usize>();
        1000 + self.rows.len() * size_of::<Row>() + self.functions.iter().map(function).sum::<usize>() + statics
    }
}

/// Most ranges, rows and sites accepted per module, far above anything real.
const LIMIT: usize = 4_000_000;

#[derive(Clone, Copy)]
pub struct Bytes<'a>(pub &'a [u8]);

impl<'a> Bytes<'a> {
    pub fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n)?;
        self.0 = b;
        Some(a)
    }
    pub fn u16(&mut self) -> Option<u16> {
        self.take(2).map(|b| u16::from_le_bytes([b[0], b[1]]))
    }
    pub fn u32(&mut self) -> Option<u32> {
        self.take(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn i32(&mut self) -> Option<i32> {
        self.u32().map(|n| n as i32)
    }
    pub fn text(&mut self) -> Option<String> {
        let n = self.0.iter().position(|b| *b == 0)?;
        let s = String::from_utf8_lossy(&self.0[..n]).into_owned();
        self.take(n + 1)?;
        Some(s)
    }
    /// A number of a record: small ones stand for themselves, others say their size first.
    pub fn number(&mut self) -> Option<u64> {
        let n = self.u16()?;
        Some(match n {
            0..0x8000 => n as u64,
            0x8000 => self.take(1)?[0] as i8 as u64,
            0x8001 => self.u16()? as i16 as u64,
            0x8002 => self.u16()? as u64,
            0x8003 => self.i32()? as u64,
            0x8004 => self.u32()? as u64,
            0x8009 | 0x800A => u64::from_le_bytes(self.take(8)?.try_into().ok()?),
            _ => return None,
        })
    }
    /// The variable-length numbers of inline records.
    fn packed(&mut self) -> Option<u32> {
        let a = self.take(1)?[0] as u32;
        Some(match a {
            0..0x80 => a,
            0x80..0xC0 => (a & 0x3F) << 8 | self.take(1)?[0] as u32,
            _ => {
                let b = self.take(3)?;
                (a & 0x1F) << 24 | (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32
            }
        })
    }
    fn signed(&mut self) -> Option<i32> {
        self.packed().map(turn)
    }
}

/// The sign of packed numbers is in the lowest bit.
fn turn(n: u32) -> i32 {
    if n & 1 == 1 { -((n >> 1) as i32) } else { (n >> 1) as i32 }
}

/// What the rest of the PDB has to say while a module is read.
pub struct Around<'a, 'm> {
    pub base: u64,
    pub map: &'a Map<'m>,
    /// Offset in the PDB's string table to the number of a file.
    pub file: &'a (dyn Fn(u32) -> Option<u32> + Sync),
}

impl Around<'_, '_> {
    /// A stretch of code, unless it is empty, outside the image, or was cut up after linking.
    fn code(&self, section: u16, offset: u32, len: u32) -> Option<Range<u32>> {
        let at = |offset| u32::try_from(self.map.va(PdbInternalSectionOffset { section, offset })?.checked_sub(self.base)?).ok();
        let start = at(offset)?;
        let last = at(offset.checked_add(len.checked_sub(1)?)?)?;
        (last.wrapping_sub(start) == len - 1).then(|| start..last + 1)
    }
}

/// The parts of what a module says about lines that are of one kind.
fn sections(lines: &[u8], kind: u32) -> impl Iterator<Item = &[u8]> {
    let mut rest = Bytes(lines);
    std::iter::from_fn(move || {
        let (k, len) = (rest.u32()?, rest.u32()? as usize);
        let body = rest.take(len).or_else(|| rest.take(rest.0.len()))?;
        rest.take((4 - len % 4) % 4);
        Some((k, body))
    })
    .filter(move |s| s.0 == kind)
    .map(|s| s.1)
}

/// The files of a module by the number that rows and inlined functions use for them.
fn files(lines: &[u8], around: &Around, mut each: impl FnMut(u32, super::Checksum)) -> HashMap<u32, u32> {
    let mut out = HashMap::new();
    for body in sections(lines, 0xF4) {
        let mut b = Bytes(body);
        while let Some((at, (name, len, kind))) = Some((body.len() - b.0.len()) as u32).zip((|| Some((b.u32()?, b.take(1)?[0] as usize, b.take(1)?[0])))()) {
            let Some(sum) = b.take(len) else { break };
            b.take((4 - (6 + len) % 4) % 4);
            if let Some(file) = (around.file)(name) {
                out.insert(at, file);
                each(file, super::Checksum::new(kind, sum));
            }
        }
    }
    out
}

/// What a module knows of one file.
pub fn checksum(lines: &[u8], around: &Around, file: u32) -> Option<super::Checksum> {
    let mut out = None;
    files(lines, around, |f, sum| out = out.or(Some(sum).filter(|_| f == file)));
    out
}

/// `symbols` and `lines` are the parts of the module's stream.
pub fn read(symbols: &[u8], lines: &[u8], ptr: u32, around: &Around) -> Module {
    let mut m = Module::default();
    let names = files(lines, around, |_, _| ());
    let mut inlinees: HashMap<u32, (u32, u32)> = HashMap::new();
    for body in sections(lines, 0xF6) {
        let mut b = Bytes(body);
        let more = b.u32() == Some(1);
        while let (Some(id), Some(file), Some(line)) = (b.u32(), b.u32(), b.u32()) {
            if more {
                let n = b.u32().unwrap_or(0);
                b.take((n as usize).saturating_mul(4));
            }
            inlinees.insert(id, (names.get(&file).copied().unwrap_or(u32::MAX), line));
        }
    }
    for body in sections(lines, 0xF2) {
        rows(body, &names, around, &mut m.rows);
    }
    m.rows.sort_by_key(|r| r.start);
    m.rows.dedup_by_key(|r| r.start);
    for i in 1..m.rows.len() {
        m.rows[i - 1].end = m.rows[i - 1].end.min(m.rows[i].start);
    }
    functions(symbols, ptr, &names, &inlinees, around, &mut m);
    m.functions.sort_by_key(|f| f.range.start);
    // Functions do not lie in each other. Those that became one keep the first name, as their rows do.
    let mut end = 0;
    m.functions.retain(|f| f.range.start >= end && {
        end = f.range.end;
        true
    });
    m.rows.shrink_to_fit();
    m.functions.shrink_to_fit();
    m
}

/// Where each stretch of code that has lines begins: its extent, file and line. One function is one
/// stretch, or several.
pub fn starts(lines: &[u8], around: &Around) -> Vec<(Range<u32>, u32, u32)> {
    let names = files(lines, around, |_, _| {});
    let first = |body| {
        let (code, _, mut b) = stretch(body, around)?;
        let (file, _, _, _, line) = (b.u32()?, b.u32()?, b.u32()?, b.u32()?, b.u32()?);
        let (file, line) = (*names.get(&file)?, line & 0xFF_FFFF);
        (line != 0 && line < HIDDEN).then_some((code, file, line))
    };
    sections(lines, 0xF2).filter_map(first).collect()
}

/// From this number on, a line means something else, such as code that is to be passed over.
const HIDDEN: u32 = 0xF0_0F00;

/// The code that a piece of the line table is about, whether it has columns, and its blocks.
fn stretch<'a>(body: &'a [u8], around: &Around) -> Option<(Range<u32>, bool, Bytes<'a>)> {
    let mut b = Bytes(body);
    let (offset, section, flags, size) = (b.u32()?, b.u16()?, b.u16()?, b.u32()?);
    Some((around.code(section, offset, size)?, flags & 1 == 1, b))
}

fn rows(body: &[u8], names: &HashMap<u32, u32>, around: &Around, out: &mut Vec<Row>) {
    let Some((code, columns, mut b)) = stretch(body, around) else { return };
    let from = out.len();
    while let (Some(file), Some(count), Some(_)) = (b.u32(), b.u32(), b.u32()) {
        let Some(block) = b.take((count as usize).saturating_mul(if columns { 12 } else { 8 })) else { break };
        if out.len() + count as usize > LIMIT {
            break;
        }
        let file = names.get(&file).copied().unwrap_or(u32::MAX);
        for r in block[..count as usize * 8].as_chunks::<8>().0 {
            let at = u32::from_le_bytes([r[0], r[1], r[2], r[3]]);
            let line = u32::from_le_bytes([r[4], r[5], r[6], r[7]]) & 0xFF_FFFF;
            let line = if line >= HIDDEN || file == u32::MAX { 0 } else { line };
            if at < code.end - code.start {
                out.push(Row { start: code.start + at, end: code.end, file, line });
            }
        }
    }
    // Blocks of several files interleave, so the end of a row is only known now.
    out[from..].sort_by_key(|r| r.start);
    let mut keep = from;
    for i in from..out.len() {
        let end = out.get(i + 1).map_or(code.end, |next| next.start);
        if out[i].start < end {
            out[keep] = Row { end, ..out[i] };
            keep += 1;
        }
    }
    out.truncate(keep);
}

/// The records of a list of symbols: where each begins, its kind and what follows.
fn records(symbols: &[u8]) -> impl Iterator<Item = (u32, u16, Bytes<'_>)> {
    let mut b = Bytes(symbols);
    std::iter::from_fn(move || {
        let at = (symbols.len() - b.0.len()) as u32;
        let len = b.u16()?;
        let mut r = Bytes(b.take(len as usize)?);
        Some((at, r.u16()?, r))
    })
}

/// The name of a variable or function without namespaces that have no name themselves, as the source
/// writes it.
pub fn bare(name: &str) -> String {
    compact(name).replace("`anonymous namespace'::", "")
}

/// What S_LDATA32 and S_GDATA32 say.
fn global(mut r: Bytes, around: &Around) -> Option<Global> {
    let (ty, offset, section) = (r.u32()?, r.u32()?, r.u16()?);
    let rva = around.code(section, offset, 1)?.start;
    Some(Global { name: r.text()?, ty, rva })
}

/// The number of the function in S_INLINESITE or S_INLINESITE2.
fn inlinee(kind: u16, r: &mut Bytes) -> Option<u32> {
    r.take(8)?;
    let id = r.u32()?;
    if kind == 0x115D {
        r.u32()?;
    }
    Some(id)
}

fn functions(symbols: &[u8], ptr: u32, names: &HashMap<u32, u32>, inlinees: &HashMap<u32, (u32, u32)>, around: &Around, out: &mut Module) {
    let mut now: Option<Function> = None;
    // For each open scope, the inlined function that it lies in.
    let mut scopes: Vec<Option<u32>> = vec![];
    let mut budget = LIMIT;
    let mut llvm = false;
    for (at, kind, mut r) in records(symbols) {
        let f = &mut now;
        let _: Option<()> = (|| {
            let site = scopes.last().copied().flatten();
            match kind {
                // S_COMPILE3
                0x113C => {
                    r.take(22)?;
                    llvm = r.text()?.contains("LLVM");
                }
                // S_GPROC32, S_LPROC32, and the two that number their type differently.
                0x110F | 0x1110 | 0x1146 | 0x1147 => {
                    r.take(12)?;
                    let (len, start, _, _, offset, section, flags) = (r.u32()?, r.u32()?, r.u32()?, r.u32()?, r.u32()?, r.u16()?, r.take(1)?[0]);
                    let range = around.code(section, offset, len)?;
                    let ready = if start < len { start } else { 0 };
                    *f = Some(Function { name: compact(&r.text()?), range, ready, tracked: flags & 0x80 != 0, llvm, records: at..at, ..Default::default() });
                    scopes.clear();
                }
                // S_BLOCK32
                0x1103 => scopes.push(site),
                // S_INLINESITE, S_INLINESITE2
                0x114D | 0x115D => {
                    let id = inlinee(kind, &mut r)?;
                    let f = f.as_mut()?;
                    let rows = inlinees.get(&id).map_or(vec![], |at| inlined(r, *at, names, &f.range, &mut budget));
                    scopes.push(Some(f.sites.len() as u32));
                    f.sites.push(Site { id, parent: site, rows });
                }
                // S_INLINESITE_END, S_END, S_PROC_ID_END
                0x114E | 0x0006 | 0x114F if scopes.pop().is_none() => {
                    let mut f = f.take()?;
                    f.records.end = at;
                    f.sites.shrink_to_fit();
                    out.functions.push(f);
                }
                // S_LDATA32
                0x110C if f.is_none() => {
                    let g = global(r, around)?;
                    out.statics.push(Global { name: bare(&g.name), ..g });
                }
                // S_FRAMEPROC
                0x1012 => {
                    let f = f.as_mut()?;
                    let size = r.u32()?;
                    r.take(8)?;
                    f.frame = size.saturating_add(r.u32()?);
                    r.take(6)?;
                    let flags = r.u32()?;
                    let base = |n: u32| match (n & 3, ptr) {
                        (1, 8) => Base::Stack,
                        (2, 8) => Base::Register(334),
                        (3, 8) => Base::Register(341),
                        (1, _) => Base::Return,
                        (2, _) => Base::Register(22),
                        (3, _) => Base::Register(20),
                        _ => Base::None,
                    };
                    (f.locals, f.params) = (base(flags >> 14), base(flags >> 16));
                }
                _ => {}
            }
            Some(())
        })();
    }
}

/// Everything that the records of one function name.
pub fn variables(symbols: &[u8], f: &Function, ptr: u32, around: &Around) -> Vec<Var> {
    let mut out: Vec<Var> = vec![];
    // The inlined function and the block that each open scope lies in.
    let mut scopes: Vec<(Option<u32>, Range<u32>)> = vec![(None, f.range.clone())];
    let mut sites = 0;
    // Behind the frame record of optimised code stand places that nobody keeps up to date.
    let mut framed = false;
    let mut budget = LIMIT;
    // RBP or EBP, for records that say no register.
    let frame = if ptr == 8 { 334 } else { 22 };
    // The first record is that of the function itself.
    for (_, kind, mut r) in records(symbols.get(f.records.start as usize..f.records.end as usize).unwrap_or(&[])).skip(1) {
        let Some((site, scope)) = scopes.last().cloned() else { break };
        // Where the stack pointer leads to once the frame stands is known better by its distance from the
        // return address.
        let at = |register, offset| if matches!(register, 335 | 21) { Spot::Stack(offset) } else { Spot::At(register, offset) };
        let _: Option<()> = (|| {
            let mut add = |name: String, ty, arg, pieces: Vec<Piece>| out.push(Var { name, ty, arg, site, scope: scope.clone(), pieces });
            let whole = |spot| vec![Piece { spot, from: 0, part: false, ranges: None, maybe: false }];
            match kind {
                0x1103 => {
                    r.take(8)?;
                    let (len, offset, section) = (r.u32()?, r.u32()?, r.u16()?);
                    scopes.push((site, around.code(section, offset, len).unwrap_or(0..0)));
                }
                0x114D | 0x115D => {
                    inlinee(kind, &mut r)?;
                    scopes.push((Some(sites), scope.clone()));
                    sites += 1;
                }
                0x114E | 0x0006 | 0x114F => drop(scopes.pop()),
                0x1012 => framed = true,
                // S_LOCAL. Names that a compiler made up are of no use.
                0x113E => {
                    let (ty, flags, name) = (r.u32()?, r.u16()?, r.text()?);
                    add(if flags & 4 != 0 { String::new() } else { name }, ty, flags & 1 != 0, vec![]);
                }
                // S_REGREL32, S_BPREL32, S_REGISTER
                0x1111 | 0x110B | 0x1106 if !(framed && f.tracked) => {
                    let (spot, ty) = match kind {
                        0x1111 => {
                            let (offset, ty, register) = (r.i32()?, r.u32()?, r.u16()?);
                            (at(register, offset), ty)
                        }
                        0x110B => (Spot::At(frame, r.i32()?), r.u32()?),
                        _ => {
                            let ty = r.u32()?;
                            (Spot::Register(r.u16()?), ty)
                        }
                    };
                    // The caller's side of the return address holds arguments.
                    let arg = matches!(spot, Spot::At(_, o) if o > ptr as i32) || matches!(spot, Spot::Stack(o) if f.from_return(o) > 0);
                    add(r.text()?, ty, arg, whole(spot));
                }
                // S_REGREL32_INDIR, S_BPREL32_INDIR: what a coroutine keeps lies behind a pointer in its frame.
                0x1171 | 0x1170 => {
                    let (offset, ty, more) = (r.i32()?, r.u32()?, r.i32()?);
                    let register = if kind == 0x1171 { r.u16()? } else { frame };
                    let spot = match at(register, offset) {
                        Spot::Stack(o) => Spot::StackBehind(o, more),
                        _ => Spot::Behind(register, offset, more),
                    };
                    add(r.text()?, ty, false, whole(spot));
                }
                // S_LDATA32, S_GDATA32
                0x110C | 0x110D => {
                    let g = global(r, around)?;
                    add(g.name, g.ty, false, whole(Spot::Static(g.rva)));
                }
                // S_CONSTANT
                0x1107 => {
                    let (ty, value) = (r.u32()?, r.number()?);
                    add(r.text()?, ty, false, whole(Spot::Constant(value)));
                }
                _ => {
                    let piece = piece(kind, r, around)?;
                    budget = budget.checked_sub(1)?;
                    out.last_mut()?.pieces.push(piece);
                }
            }
            Some(())
        })();
    }
    out.retain(|v| !v.name.is_empty());
    out
}

/// One S_DEFRANGE record: where the variable before it is, and in which code.
fn piece(kind: u16, mut r: Bytes, around: &Around) -> Option<Piece> {
    let mut p = Piece { spot: Spot::Constant(0), from: 0, part: false, ranges: None, maybe: false };
    match kind {
        // S_DEFRANGE_REGISTER
        0x1141 => {
            p.spot = Spot::Register(r.u16()?);
            p.maybe = r.u16()? & 1 == 1;
        }
        // S_DEFRANGE_FRAMEPOINTER_REL and its variant for all of the scope
        0x1142 => p.spot = Spot::Frame(r.i32()?),
        0x1144 => {
            p.spot = Spot::Frame(r.i32()?);
            return Some(p);
        }
        // S_DEFRANGE_SUBFIELD_REGISTER
        0x1143 => {
            p.spot = Spot::Register(r.u16()?);
            p.maybe = r.u16()? & 1 == 1;
            p.from = r.u32()? & 0xFFF;
            p.part = true;
        }
        // S_DEFRANGE_REGISTER_REL, and LLVM's for a register that leads to the address
        0x1145 | 0x1177 => {
            let (reg, flags, offset) = (r.u16()?, r.u16()?, r.i32()?);
            p.spot = if kind == 0x1145 { Spot::At(reg, offset) } else { Spot::Behind(reg, offset, r.i32()?) };
            p.from = (flags >> 4) as u32;
            p.part = flags & 1 == 1;
        }
        _ => return None,
    }
    let (offset, section, len) = (r.u32()?, r.u16()?, r.u16()?);
    let mut out = vec![];
    // An empty or displaced range holds nowhere, which is not the same as everywhere.
    if let Some(all) = around.code(section, offset, len as u32) {
        let mut at = all.start;
        while let (Some(gap), Some(len)) = (r.u16(), r.u16()) {
            let gap = all.start.saturating_add(gap as u32);
            if gap > at {
                out.push(at..gap.min(all.end));
            }
            at = at.max(gap.saturating_add(len as u32));
        }
        if at < all.end {
            out.push(at..all.end);
        }
    }
    p.ranges = Some(out);
    Some(p)
}

/// The rows of an inlined function, from a little program of steps through code and lines.
fn inlined(mut r: Bytes, (mut file, first): (u32, u32), names: &HashMap<u32, u32>, function: &Range<u32>, budget: &mut usize) -> Vec<Row> {
    let mut out: Vec<(Row, bool)> = vec![];
    let (mut at, mut line) = (function.start, first as i64);
    let mut add = |out: &mut Vec<(Row, bool)>, at: u32, line: i64, file: u32, len: Option<u32>| -> Option<()> {
        *budget = budget.checked_sub(1)?;
        // The row before lasts until here, unless it says how long it is.
        if let Some((last, open)) = out.last_mut().filter(|l| l.1) {
            (last.end, *open) = (at.max(last.start), false);
        }
        let line = if file == u32::MAX { 0 } else { u32::try_from(line).unwrap_or(0) };
        out.push((Row { start: at, end: at.saturating_add(len.unwrap_or(0)), file, line }, len.is_none()));
        Some(())
    };
    let _: Option<()> = (|| {
        while let Some(op) = r.packed() {
            match op {
                1 => at = function.start.saturating_add(r.packed()?),
                3 => {
                    at = at.saturating_add(r.packed()?);
                    add(&mut out, at, line, file, None)?;
                }
                4 => {
                    let len = r.packed()?;
                    if let Some((last, open)) = out.last_mut() {
                        (last.end, *open) = (last.start.saturating_add(len), false);
                    }
                    at = at.saturating_add(len);
                }
                5 => file = names.get(&r.packed()?).copied().unwrap_or(u32::MAX),
                6 => line += r.signed()? as i64,
                11 => {
                    let both = r.packed()?;
                    line += turn(both >> 4) as i64;
                    at = at.saturating_add(both & 15);
                    add(&mut out, at, line, file, None)?;
                }
                12 => {
                    let (len, step) = (r.packed()?, r.packed()?);
                    at = at.saturating_add(step);
                    add(&mut out, at, line, file, Some(len))?;
                }
                // Ends of lines and columns, and the kind of range.
                7..=10 | 13 => drop(r.packed()?),
                // Padding, and code counted from elsewhere, which no compiler here has been seen to use.
                _ => break,
            }
        }
        Some(())
    })();
    let mut out: Vec<Row> = out.into_iter().map(|r| r.0).filter(|r| r.start < r.end && function.contains(&r.start)).collect();
    out.iter_mut().for_each(|r| r.end = r.end.min(function.end));
    out.sort_by_key(|r| r.start);
    out.shrink_to_fit();
    out
}

