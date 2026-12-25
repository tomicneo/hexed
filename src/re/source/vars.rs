//! Where variables are at one instruction, and what types they have.
use super::{
    frame::{Flow, Stack},
    lines::FileId,
    module::{Base, Function, Global, Piece, Spot, Var, bare},
    say,
};
use crate::{
    core::jobs::Token,
    re::{
        sym::debug::{Bytes, Records},
        types::{Prim, Type, read},
    },
};
use iced_x86::Register;
use pdb2::{FallibleIterator, IdData, PDB, PdbInternalSectionOffset, SymbolData, TypeIndex, UserDefinedTypeSourceFileRef};
use std::{
    collections::{BTreeMap, HashMap},
    ops::Range,
    sync::Arc,
};

/// A name of the source, and where its value is right now.
#[derive(Clone, PartialEq, Debug)]
pub struct Variable {
    pub name: String,
    pub ty: Type,
    pub size: u32,
    pub arg: bool,
    /// Which of `At::levels` it belongs to.
    pub level: usize,
    /// Where its bytes are, in order and without overlaps. Empty when it is not kept here: the
    /// compiler removed it, or it has no value yet or any more. Then there is nothing to show.
    pub parts: Vec<Part>,
    /// The compiler keeps it somewhere, but the PDB does not let hexed say where at this instruction.
    pub lost: bool,
    /// A reference of C++: what the source means by the name is what the address in it leads to.
    pub refers: bool,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Part {
    /// Which bytes of the variable.
    pub of: Range<u32>,
    pub at: Where,
    /// It may not be the variable yet, or it may be another of the same name: the compiler has a
    /// place for it, but does not say from when.
    pub maybe: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Where {
    Register(Register),
    /// At the address in a register plus an offset.
    Memory(Register, i32),
    /// At the address that is stored there, plus another offset.
    Behind(Register, i32, i32),
    /// Offset from the base of the image.
    Static(u32),
    Constant(u64),
}

impl Variable {
    /// Its address, if all of it lies in memory in one piece. `register` gives what a whole register
    /// such as `rax` holds, if that is known; `memory` reads all or nothing.
    pub fn address(&self, base: u64, register: impl Fn(&str) -> Option<u128>, memory: impl Fn(u64, &mut [u8]) -> bool) -> Option<u64> {
        let [part] = &self.parts[..] else { return None };
        (part.of == (0..self.size)).then_some(())?;
        address(part.at, base, &register, &memory)
    }

    /// Where it is, in hexed's language. `base` stands for the start of the module: its name, which is
    /// known before it is loaded, or its address.
    pub fn spot(&self, base: &str) -> Result<say::Spot, &'static str> {
        const ELSEWHERE: &str = "The compiler does not keep this in one place here";
        let [part] = &self.parts[..] else { return Err(ELSEWHERE) };
        if self.lost || part.maybe || part.of != (0..self.size) {
            return Err(ELSEWHERE);
        }
        let sum = |inner: &str, by: i32| match by {
            0 => inner.to_string(),
            ..0 => format!("{inner}-{:X}", by.unsigned_abs()),
            _ => format!("{inner}+{by:X}"),
        };
        let name = |r: Register| format!("{r:?}").to_lowercase();
        Ok(say::Spot::At(match part.at {
            // The lowest byte of the newer ones is called otherwise by the compiler.
            Where::Register(r) if r.is_gpr() => return Ok(say::Spot::Value(name(r).replace('l', if r.is_gpr8() && name(r).starts_with('r') { "b" } else { "l" }))),
            Where::Register(_) => return Err("The debugger cannot ask about numbers with a decimal point yet"),
            Where::Constant(n) => return Ok(say::Spot::Value(format!("0x{n:X}"))),
            Where::Memory(r, by) => sum(&name(r), by),
            Where::Behind(r, by, more) => sum(&format!("[{}]", sum(&name(r), by)), more),
            Where::Static(to) => format!("{base}+{to:X}"),
        }))
    }

    /// Its bytes, `None` for those that are not kept or could not be read.
    pub fn bytes(&self, base: u64, register: impl Fn(&str) -> Option<u128>, memory: impl Fn(u64, &mut [u8]) -> bool) -> Vec<Option<u8>> {
        let mut out = vec![None; self.size.min(1 << 20) as usize];
        for part in &self.parts {
            let Some(to) = out.get_mut(part.of.start as usize..part.of.end.min(self.size) as usize) else { continue };
            let value = match part.at {
                Where::Register(r) => whole(r, &register).map(|v| v.to_le_bytes().to_vec()),
                Where::Constant(n) => Some(n.to_le_bytes().to_vec()),
                at => address(at, base, &register, &memory).and_then(|at| {
                    let mut b = vec![0; to.len()];
                    memory(at, &mut b).then_some(b)
                }),
            };
            for (to, from) in to.iter_mut().zip(value.into_iter().flatten()) {
                *to = Some(from);
            }
        }
        out
    }
}

/// What a register holds, its lowest byte first, read out of the whole register it is part of.
fn whole(r: Register, register: &impl Fn(&str) -> Option<u128>) -> Option<u128> {
    let get = |r: Register| register(&format!("{r:?}").to_lowercase());
    if !r.is_gpr() {
        return get(r);
    }
    let value = get(r.full_register()).or_else(|| get(r.full_register32()))?;
    Some(if matches!(r, Register::AH | Register::BH | Register::CH | Register::DH) { value >> 8 } else { value })
}

fn address(at: Where, base: u64, register: &impl Fn(&str) -> Option<u128>, memory: &impl Fn(u64, &mut [u8]) -> bool) -> Option<u64> {
    let sum = |r: Register, offset: i32| {
        let sum = (whole(r, register)? as u64).wrapping_add_signed(offset as i64);
        Some(if r.size() == 4 { sum as u32 as u64 } else { sum })
    };
    match at {
        Where::Memory(r, offset) => sum(r, offset),
        Where::Behind(r, offset, more) => {
            let mut b = [0; 8];
            memory(sum(r, offset)?, b.get_mut(..r.size())?).then(|| u64::from_le_bytes(b).wrapping_add_signed(more as i64))
        }
        Where::Static(rva) => Some(base.wrapping_add(rva as u64)),
        Where::Register(_) | Where::Constant(_) => None,
    }
}

/// What is known of a type for its variables.
#[derive(Clone)]
struct Kind {
    ty: Type,
    size: u32,
    refers: bool,
    /// It has a constructor.
    made: bool,
}

/// Types by their number, spelled as in the `TypeLib` of the same PDB, and where they are defined.
#[derive(Default)]
pub struct Table {
    types: Vec<Kind>,
    pub places: HashMap<Arc<str>, (FileId, u32)>,
    /// Variables outside of functions by the last part of their name, and whether all modules see them.
    globals: HashMap<String, Vec<(Global, bool)>>,
}

/// `function` and what is around it, each with `::` behind it, from the inside out. Last comes nothing.
fn spaces(function: &str) -> Vec<&str> {
    let (mut out, mut depth) = (vec![""], 0);
    for (i, c) in function.char_indices() {
        match c {
            '<' | '(' => depth += 1,
            '>' | ')' => depth -= 1,
            ':' if depth == 0 && function[..i].ends_with(':') => out.push(&function[..=i]),
            _ => {}
        }
    }
    out.reverse();
    out
}

impl Table {
    fn get(&self, ty: u32) -> Kind {
        self.types.get(ty as usize).cloned().unwrap_or(Kind { ty: Type::Prim(Prim::Void), size: 0, refers: false, made: false })
    }

    /// A variable outside of functions as code of `function` means it, whose module has these `statics`.
    /// One around the function hides those further out. Where the code itself sees none, the only one of
    /// that name will do.
    pub fn outside(&self, statics: &[Global], function: &str, name: &str) -> Result<Option<Variable>, String> {
        let function = bare(function) + "::";
        let spaces = spaces(&function);
        let name = match name.strip_prefix("crate::") {
            Some(rest) => spaces.iter().rev().nth(1).copied().unwrap_or("").to_string() + rest,
            None => name.into(),
        };
        let all = self.globals.get(name.rsplit("::").next().unwrap_or(&name)).map_or(&[][..], |g| g);
        let seen = || all.iter().filter(|g| g.1).map(|g| &g.0).chain(statics);
        let one = |full: &str| seen().find(|g| g.name.strip_prefix(full) == Some(&name));
        let found = spaces.iter().find_map(|s| one(s)).map_or_else(
            || {
                let mut rest: Vec<&Global> = all.iter().map(|g| &g.0).filter(|g| g.name.strip_suffix(&*name).is_some_and(|s| s.is_empty() || s.ends_with("::"))).collect();
                rest.sort_by_key(|g| g.rva);
                rest.dedup_by_key(|g| g.rva);
                rest
            },
            |g| vec![g],
        );
        let g = match &found[..] {
            [] => return Ok(None),
            [g] => g,
            [a, rest @ ..] => {
                return Err(match rest.iter().find(|g| g.name != a.name) {
                    Some(b) => format!("Several variables are called '{name}', such as {} and {}. Write which one", a.name, b.name),
                    None => format!("Several files have a variable '{name}' of their own, but not the one of this code"),
                });
            }
        };
        let k = self.get(g.ty);
        let part = Part { of: 0..k.size, at: Where::Static(g.rva), maybe: false };
        Ok(Some(Variable { name: g.name.clone(), ty: k.ty, size: k.size, arg: false, level: 0, parts: vec![part], lost: false, refers: k.refers }))
    }
}

/// `at` says where something is in the image.
pub fn table<'a>(pdb: &mut PDB<'a, Bytes<'a>>, ptr: u8, file: &dyn Fn(&str) -> Option<FileId>, at: &dyn Fn(PdbInternalSectionOffset) -> Option<u32>) -> Table {
    let mut typedefs = vec![];
    let mut globals: HashMap<String, Vec<(Global, bool)>> = HashMap::new();
    if let Ok(all) = pdb.global_symbols() {
        let mut iter = all.iter();
        while let Ok(Some(s)) = iter.next() {
            // S_UDT, S_LDATA32, S_GDATA32
            if !matches!(s.raw_kind(), 0x1108 | 0x110C | 0x110D) {
                continue;
            }
            match s.parse() {
                Ok(SymbolData::UserDefinedType(u)) => typedefs.push((u.type_index.0, u.name.to_string().into_owned())),
                Ok(SymbolData::Data(d)) => {
                    let (name, Some(rva)) = (bare(&d.name.to_string()), at(d.offset)) else { continue };
                    let last = name.rsplit("::").next().unwrap_or(&name).to_string();
                    globals.entry(last).or_default().push((Global { name, ty: d.type_index.0, rva }, d.global));
                }
                _ => {}
            }
        }
    }
    let Ok(info) = pdb.type_information() else { return Table::default() };
    let records = Records::read(&info, &typedefs, ptr, &Token::default());
    let kind = |i| Kind { ty: records.ty(i), size: records.size(i).min(u32::MAX as u64) as u32, refers: records.refers(i), made: records.made(i) };
    let types = (0..records.end()).map(|i| kind(TypeIndex(i))).collect();
    let mut places = HashMap::new();
    let (Ok(ids), strings) = (pdb.id_information(), pdb.string_table().ok()) else { return Table { types, places, globals } };
    let mut texts = HashMap::new();
    let mut iter = ids.iter();
    while let Ok(Some(i)) = iter.next() {
        // LF_STRING_ID, LF_UDT_SRC_LINE, LF_UDT_MOD_SRC_LINE
        match i.raw_kind() {
            0x1605 => {
                if let Ok(IdData::String(s)) = i.parse() {
                    texts.insert(i.index(), file(&s.name.to_string()));
                }
            }
            0x1606 | 0x1607 => {
                let Ok(IdData::UserDefinedTypeSource(s)) = i.parse() else { continue };
                let id = match s.source_file {
                    UserDefinedTypeSourceFileRef::Local(i) => texts.get(&i).copied().flatten(),
                    UserDefinedTypeSourceFileRef::Remote(_, at) => strings.as_ref().and_then(|t| file(&t.get(at).ok()?.to_string())),
                };
                if let (Some(id), Some(name)) = (id, records.name(s.udt)) {
                    places.entry(name.clone()).or_insert((id, s.line));
                }
            }
            _ => {}
        }
    }
    Table { types, places, globals }
}

/// CodeView's numbers for registers.
pub fn register(n: u16, ptr: u32) -> Option<Register> {
    use Register::{AL, AX, BPL, DIL, EAX, R8, R8D, R8L, R8W, RAX, RBP, RBX, RCX, RDI, RDX, RSI, RSP, SIL, SPL, XMM0, XMM8, YMM0};
    let wide = [RAX, RBX, RCX, RDX, RSI, RDI, RBP, RSP];
    let from = |first: Register, by: u16| Register::try_from(first as usize + by as usize).ok();
    match n {
        1..=8 => from(AL, n - 1),
        9..=16 => from(AX, n - 9),
        17..=24 => from(EAX, n - 17),
        154..=161 => from(XMM0, n - 154),
        // The lowest lane by itself, and the lower half.
        162..=193 if (n - 162) % 4 == 0 => from(XMM0, (n - 162) / 4),
        194..=201 => from(XMM0, n - 194),
        252..=259 if ptr == 4 => from(YMM0, n - 252),
        252..=259 => from(XMM8, n - 252),
        _ if ptr == 4 => None,
        260..=291 if (n - 260) % 4 == 0 => from(XMM8, (n - 260) / 4),
        292..=299 => from(XMM8, n - 292),
        324..=327 => [SIL, DIL, BPL, SPL].get(n as usize - 324).copied(),
        328..=335 => wide.get(n as usize - 328).copied(),
        336..=343 => from(R8, n - 336),
        344..=351 => from(R8L, n - 344),
        352..=359 => from(R8W, n - 352),
        360..=367 => from(R8D, n - 360),
        368..=383 => from(YMM0, n - 368),
        _ => None,
    }
}

/// `edx:eax`, where x86 keeps 64-bit values.
const PAIR: u16 = 212;
/// The return address as a base, in x86 code without a frame pointer.
const VFRAME: u16 = 30006;

/// Offset from the return address, for what has one place in the frame for good.
fn from_return(f: &Function, flow: &Flow, spot: Spot, arg: bool) -> Option<i32> {
    let up = match spot {
        Spot::Frame(o) => match if arg { f.params } else { f.locals } {
            Base::Stack | Base::Return => Some(f.from_return(o)),
            Base::Register(_) => flow.frame()?.checked_add(o),
            Base::None => None,
        },
        Spot::Stack(o) => Some(f.from_return(o)),
        Spot::At(VFRAME, o) => Some(o),
        Spot::At(334 | 22, o) => flow.frame()?.checked_add(o),
        _ => None,
    };
    up.filter(|up| *up > 0 || !flow.aligns())
}

/// `Err` when the place is known in general but not at this instruction.
fn locate(f: &Function, flow: &Flow, p: &Piece, arg: bool, stack: Option<Stack>, ptr: u32) -> Result<Where, ()> {
    let (sp, bp) = if ptr == 8 { (Register::RSP, Register::RBP) } else { (Register::ESP, Register::EBP) };
    let based = |n: u16, o: i32| match register(n, ptr).filter(|r| r.is_gpr32() || r.is_gpr64()).ok_or(())? {
        // Before the prologue is through, the frame pointer is still the caller's.
        r if r == bp && p.ranges.is_none() && stack.is_none_or(|s| s.frame.is_none()) => Err(()),
        r => Ok(Where::Memory(r, o)),
    };
    let slot = |up: i32| {
        let s = stack.ok_or(())?;
        // In a function that rounds its stack pointer down, variables are counted from there.
        let low = up < 0 && flow.aligns();
        match (s.depth, s.frame) {
            (Some(d), _) if d.aligned == low => d.below.checked_add(up).filter(|o| *o >= 0).map(|o| Where::Memory(sp, o)).ok_or(()),
            (_, Some(Some(frame))) if !low => Ok(Where::Memory(bp, up.wrapping_sub(frame))),
            _ => Err(()),
        }
    };
    // From the stack pointer of the standing frame, which x64 code leaves alone.
    let stood = |o: i32| match stack.and_then(|s| s.depth) {
        Some(d) if ptr == 8 && flow.aligns() => if d.aligned { Ok(Where::Memory(sp, o)) } else { Err(()) },
        _ => slot(f.from_return(o)),
    };
    let behind = |at, more| if let Where::Memory(r, o) = at { Ok(Where::Behind(r, o, more)) } else { Err(()) };
    match p.spot {
        Spot::Register(n) => register(n, ptr).map(Where::Register).ok_or(()),
        Spot::At(VFRAME, o) => slot(o),
        Spot::At(n, o) => based(n, o),
        Spot::Behind(VFRAME, o, more) => behind(slot(o)?, more),
        Spot::Behind(n, o, more) => behind(based(n, o)?, more),
        Spot::StackBehind(o, more) => behind(stood(o)?, more),
        Spot::Frame(o) => match if arg { f.params } else { f.locals } {
            Base::Stack | Base::Return => stood(o),
            Base::Register(n) => based(n, o),
            Base::None => Err(()),
        },
        Spot::Stack(o) => stood(o),
        Spot::Static(rva) => Ok(Where::Static(rva)),
        Spot::Constant(n) => Ok(Where::Constant(n)),
    }
}

/// On x64 a structure that does not fit a register is handed over by its address, which the records of
/// Microsoft's compiler do not mention.
fn by_address(arg: bool, size: u32, ptr: u32) -> bool {
    ptr == 8 && arg && !matches!(size, 1 | 2 | 4 | 8)
}

fn fixed(p: &Piece) -> bool {
    matches!(p.spot, Spot::Static(_) | Spot::Constant(_))
}

/// Whether the records can be believed. Older compilers note one place for each variable of optimised
/// code and nothing about when it is right. It shows by variables in registers, and by arguments that
/// the function never puts where it is said to keep them.
fn followed(f: &Function, vars: &[Var], flow: &Flow, ptr: u32) -> bool {
    f.tracked
        || vars.iter().all(|v| {
            v.pieces.iter().filter(|p| p.ranges.is_none()).all(|p| match p.spot {
                Spot::Register(_) => false,
                Spot::Stack(_) if ptr == 8 && v.arg => from_return(f, flow, p.spot, true).is_none_or(|up| up > 32 || flow.homed(up)),
                _ => true,
            })
        })
}

pub fn at(f: &Function, vars: &[Var], chain: &[u32], rva: u32, flow: &Flow, types: &Table, ptr: u32) -> Vec<Variable> {
    let stack = flow.stack(rva);
    let early = rva - f.range.start < f.ready;
    let followed = followed(f, vars, flow, ptr);
    let mut out = vec![];
    for v in vars.iter().filter(|v| v.scope.contains(&rva)) {
        let level = match v.site {
            None => chain.len(),
            Some(s) => match chain.iter().rev().position(|c| *c == s) {
                Some(level) => level,
                None => continue,
            },
        };
        let Kind { ty, size, refers, made } = types.get(v.ty);
        let mut parts: BTreeMap<u32, Part> = BTreeMap::new();
        let mut lost = !v.pieces.is_empty() && !followed;
        // Places given for a stretch of code are exact; one for all of the scope is where it rests.
        let holds = |p: &&Piece| (followed || fixed(p)) && p.ranges.as_ref().is_none_or(|r| r.iter().any(|r| r.contains(&rva)));
        let mut pieces: Vec<&Piece> = v.pieces.iter().filter(holds).collect();
        pieces.sort_by_key(|p| p.ranges.is_none());
        let mut starts: Vec<u32> = v.pieces.iter().map(|p| p.from).collect();
        starts.sort_unstable();
        // LLVM gives what stays in memory its place where it is declared.
        let since = match &v.pieces[..] {
            [Piece { ranges: Some(r), spot: Spot::At(..) | Spot::Frame(_) | Spot::Stack(_), .. }] if f.llvm => r.iter().map(|r| r.start).min(),
            _ => None,
        };
        for p in pieces {
            // Nothing is put in its place before the prologue is through, except by the caller.
            let up = from_return(f, flow, p.spot, v.arg).filter(|_| v.arg);
            let handed = up.is_some_and(|up| up > if ptr == 8 { 32 } else { 0 });
            if p.ranges.is_none() && early && !handed && !fixed(p) {
                continue;
            }
            // Microsoft's compiler also names the room the caller left for an argument if nothing is put there.
            if p.ranges.is_none() && ptr == 8 && up.is_some_and(|up| up > 0 && up <= 32 && !flow.homed(up)) {
                continue;
            }
            // Optimised code writes to a resting place some time before it reads it, nobody says when. And
            // LLVM notes a variable as constant for good if it lost track of every later value.
            // What has a constructor lives there, as that works on it by its address.
            let rests = f.tracked && !v.arg && !(made && size > ptr) && p.ranges.is_none() && matches!(p.spot, Spot::Frame(_) | Spot::Stack(_) | Spot::Constant(_));
            let next = starts.get(starts.partition_point(|n| *n <= p.from)).copied().unwrap_or(size);
            let mut add = |from: u32, at: Where| {
                let len = if let Where::Register(r) = at { r.size() as u32 } else { size };
                let of = from..(from.saturating_add(len)).min(if matches!(at, Where::Register(_)) { size } else { next });
                if of.start < of.end && parts.range(..of.end).next_back().is_none_or(|(_, q)| q.of.end <= of.start) {
                    parts.insert(of.start, Part { of, at, maybe: p.maybe || rests });
                }
            };
            let handed_over = !p.part && by_address(v.arg, size, ptr);
            match locate(f, flow, p, v.arg, stack, ptr) {
                Ok(Where::Register(r)) if handed_over && r.is_gpr64() => add(p.from, Where::Memory(r, 0)),
                // Above the return address, where only the caller's values and copies of them are.
                Ok(Where::Memory(r, o)) if handed_over && from_return(f, flow, p.spot, true).is_some_and(|up| up > 0) => add(p.from, Where::Behind(r, o, 0)),
                Ok(at) => add(p.from, at),
                Err(()) if p.spot == Spot::Register(PAIR) && ptr == 4 => {
                    add(p.from, Where::Register(Register::EAX));
                    add(p.from + 4, Where::Register(Register::EDX));
                }
                Err(()) => lost = true,
            }
        }
        let parts: Vec<Part> = parts.into_values().collect();
        out.push((v.scope.len(), since, Variable { name: v.name.clone(), ty, size, arg: v.arg, level, lost: lost && parts.is_empty(), parts, refers }));
    }
    out.sort_by_key(|(len, _, v)| (v.level, *len));
    named_again(out)
}

/// Several variables of one scope can have the same name: `let v = f(v)` makes a new one, and compilers
/// also lose blocks. Each comes with the length of its scope, and where it was declared if that is known.
fn named_again(all: Vec<(usize, Option<u32>, Variable)>) -> Vec<Variable> {
    let mut groups: HashMap<(usize, usize, &str), Vec<usize>> = HashMap::new();
    for (i, (len, _, v)) in all.iter().enumerate() {
        groups.entry((v.level, *len, &v.name)).or_default().push(i);
    }
    let (mut hidden, mut unsure) = (vec![false; all.len()], vec![false; all.len()]);
    for g in groups.into_values().filter(|g| g[1..].iter().any(|i| all[*i].2.parts != all[g[0]].2.parts || all[*i].2.ty != all[g[0]].2.ty)) {
        if g.iter().all(|i| all[*i].1.is_some()) {
            // The one declared last hides the others.
            let last = g.iter().copied().filter(|i| !all[*i].2.parts.is_empty()).max_by_key(|i| all[*i].1);
            g.iter().for_each(|i| hidden[*i] = *i != last.unwrap_or(g[0]));
        } else {
            g.iter().for_each(|i| unsure[*i] = true);
        }
    }
    let mut out = vec![];
    for (i, (_, _, mut v)) in all.into_iter().enumerate().filter(|(i, _)| !hidden[*i]) {
        v.parts.iter_mut().for_each(|p| p.maybe |= unsure[i]);
        out.push(v);
    }
    out
}

/// What a function takes, name and type, whether or not the compiler kept it.
pub fn arguments(vars: &[Var], types: &Table) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = vec![];
    for v in vars.iter().filter(|v| v.arg && v.site.is_none()) {
        if out.iter().all(|o| o.0 != v.name) {
            out.push((v.name.clone(), read::name(&types.get(v.ty).ty)));
        }
    }
    out
}

/// What has a fixed place in the frame of a function: offset from the return address, name, type.
pub fn slots(f: &Function, vars: &[Var], flow: &Flow, types: &Table, ptr: u32) -> Vec<(i32, String, String)> {
    let mut out: BTreeMap<i32, (String, String)> = BTreeMap::new();
    if !followed(f, vars, flow, ptr) {
        return vec![];
    }
    for v in vars.iter().filter(|v| v.site.is_none()) {
        for p in v.pieces.iter().filter(|p| p.from == 0) {
            if let Some(at) = from_return(f, flow, p.spot, v.arg).filter(|at| !out.contains_key(at)) {
                let Kind { ty, size, .. } = types.get(v.ty);
                let ty = if at > 0 && by_address(v.arg, size, ptr) { Type::Pointer(Box::new(ty)) } else { ty };
                out.insert(at, (v.name.clone(), read::name(&ty)));
            }
        }
    }
    out.into_iter().map(|(at, (name, ty))| (at, name, ty)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_looked_for_from_the_inside_out() {
        assert_eq!(spaces("a::B<c::D>::f::"), ["a::B<c::D>::f::", "a::B<c::D>::", "a::", ""]);
        let global = |name: &str, rva| Global { name: name.into(), ty: 0, rva };
        let mut t = Table::default();
        for (g, all) in [(global("limit", 1), true), (global("one::limit", 2), true), (global("two::limit", 3), true), (global("two::left", 4), true), (global("count", 5), false), (global("count", 6), false), (global("own", 7), false)] {
            t.globals.entry(g.name.rsplit("::").next().unwrap().into()).or_default().push((g, all));
        }
        let statics = [global("count", 6)];
        let at = |statics: &[Global], f: &str, name: &str| {
            t.outside(statics, f, name).map(|v| match v?.parts[0].at {
                Where::Static(rva) => Some(rva),
                _ => None,
            })
        };
        for (f, name, want) in [("one::f", "limit", 2), ("two::Gate::f", "limit", 3), ("two::(anonymous)::f", "limit", 3), ("f", "limit", 1), ("one::f", "two::limit", 3), ("one::f", "left", 4), ("two::f", "crate::limit", 3), ("f", "count", 6), ("f", "own", 7)] {
            assert_eq!(at(&statics, f, name), Ok(Some(want)), "{name} in {f}");
        }
        assert_eq!(at(&statics, "f", "nobody"), Ok(None));
        assert!(at(&[], "f", "count").unwrap_err().contains("Several files"));
        t.globals.get_mut("limit").unwrap().remove(0);
        assert!(t.outside(&[], "f", "limit").is_err_and(|e| e.contains("one::limit and two::limit")));
    }
}
