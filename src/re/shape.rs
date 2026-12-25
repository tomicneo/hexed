//! A type from how memory is used.
//!
//! A pointer to the object is followed through the code: from register to register, through the
//! stack and into the functions it is handed to. Every access through it says that there is a field,
//! how large it is, and often what it holds. What was seen while the program ran joins that.
use super::{
    disasm::x86_target,
    evidence,
    image::{Arch, Image},
    know::Holds,
    seen::Kinds,
    types::Types,
};
use crate::core::buffer::Snapshot;
use iced_x86::{Decoder, DecoderOptions, FlowControl, Instruction, InstructionInfoFactory, MemorySize, Mnemonic, OpAccess, OpKind, Register};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fmt::Write,
    ops::Range,
};

/// Calls followed into each other, and instructions looked at in all of them.
const DEPTH: usize = 4;
const STEPS: usize = 40_000;
/// Nothing further from the start of an object is taken for a part of it.
const LARGE: i64 = 1 << 16;
/// Of these as many as are needed to know what one instruction has at hand.
const FEW: usize = 8_000;
/// Seen this often at equal distances, an instruction goes through an array.
const OFTEN: usize = 4;
/// How far back the beginning of a function is looked for.
const LONG: u64 = 16 << 10;

/// Said by an instruction beside what `Kinds` knows: it calculates with fractions.
pub const FLOAT: u16 = 1 << 9;
/// It takes one of several, by a number.
pub const ARRAY: u16 = 1 << 10;

/// One access through a pointer that is being looked at.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Touch {
    pub at: u64,
    pub offset: u32,
    pub size: u8,
    pub write: bool,
    pub kind: Kinds,
    /// Where it takes one of several: how far apart they are, 0 if that is not known.
    pub step: u32,
}

/// Function and register, to where in the function that points to the start of the object.
pub type Held = BTreeMap<(u64, u8), Vec<Range<u32>>>;

/// A struct as C source, to be looked over before it is kept.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Draft {
    pub source: String,
    /// Fields it is not sure about, each as a sentence.
    pub unsure: Vec<String>,
    /// Which registers hold a pointer to it, and where.
    pub holds: Holds,
}

/// What `function` and those it calls do with parameter `param`, from the code alone.
pub fn reached(snap: &Snapshot, image: &Image, function: u64, param: u8) -> Vec<Touch> {
    follow(snap, image, function, param).0
}

/// The same, with the registers that hold the pointer on the way.
pub fn follow(snap: &Snapshot, image: &Image, function: u64, param: u8) -> (Vec<Touch>, Held) {
    let mut w = Walk::new(snap, image);
    w.function(function, param as usize, 0, 0);
    w.done()
}

/// The same for the pointer that a register holds at one instruction: from the parameter it came
/// from, or else from there on.
pub fn around(snap: &Snapshot, image: &Image, at: u64, register: u8) -> (Vec<Touch>, Held) {
    let here = |held: &Held| held.iter().any(|((f, r), places)| *r == register && at.checked_sub(*f).is_some_and(|d| places.iter().any(|p| p.contains(&(d as u32)))));
    let w = Walk::new(snap, image);
    if let Some(start) = w.start_of(at) {
        for param in 0..6 {
            let found = follow(snap, image, start, param);
            if here(&found.1) {
                return found;
            }
        }
    }
    let mut w = Walk::new(snap, image);
    let mut s = State::default();
    s.set(register, Val::Object(0));
    let start = w.start_of(at).unwrap_or(at);
    w.code(start, at, s, 0);
    w.done()
}

/// How much a 32-bit function takes off the stack when it returns, beside the return address.
pub fn takes(snap: &Snapshot, image: &Image, function: u64) -> Option<i64> {
    Walk::new(snap, image).takes(function)
}

/// The functions that are certain to be about the whole object. One that only gets at what comes first in it
/// may take a pointer to just that, and be called with others too.
pub fn certain(touches: &[Touch], held: &Held) -> BTreeSet<u64> {
    let mut ends = BTreeMap::new();
    for ((f, _), places) in held {
        let end = ends.entry(*f).or_insert(0);
        *end = places.iter().map(|p| p.end as u64).fold(*end, u64::max);
    }
    let beyond = |f: u64, end: u64| touches.iter().any(|t| t.offset != 0 && t.at.checked_sub(f).is_some_and(|d| d < end));
    ends.into_iter().filter(|(f, end)| beyond(*f, *end)).map(|e| e.0).collect()
}

/// The register that an instruction reaches memory through, and how far from it. Not for the stack,
/// nor for one of several, whose place depends on a number.
pub fn base(snap: &Snapshot, image: &Image, at: u64) -> Option<(u8, i64)> {
    let i = Walk::new(snap, image).decode(at)?;
    let r = i.memory_base();
    let memory = i.op_kinds().any(|k| k == OpKind::Memory) && r.is_gpr() && number(r) != 4 && i.memory_index() == Register::None;
    memory.then(|| (number(r), displacement(&i, image.arch)))
}

/// How an instruction gets at an object.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Way {
    /// This register points to it, from this instruction on.
    pub register: u8,
    pub from: u64,
    /// It was loaded from the stack, this far from this register.
    pub slot: Option<(u8, i64)>,
}

/// The object that an instruction reaches, or whose address it takes from the stack.
pub fn through(snap: &Snapshot, image: &Image, at: u64) -> Option<Way> {
    let mut w = Walk::new(snap, image);
    let i = w.decode(at).filter(|i| i.op_kinds().any(|k| k == OpKind::Memory))?;
    let (base, index) = (i.memory_base(), i.memory_index());
    // Every parameter might be an object, which tells one from a number beside it.
    let mut s = State::default();
    s.set(4, Val::Stack(0));
    let v = Val::Object(0);
    if w.ptr == 8 {
        [1, 2, 8, 9].iter().for_each(|r| s.set(*r, v));
    } else {
        s.set(1, v);
        s.slots.extend((1..6).map(|n| (n * 4, v)));
    }
    let known = w.start_of(at).and_then(|start| w.states(start, start, s, FEW).remove(&at)).unwrap_or_default();
    let is = |r: Register, what: fn(&Val) -> bool| known.get(r).is_some_and(|v| what(&v));
    if base.is_gpr() && number(base) == 4 || is(base, |v| matches!(v, Val::Stack(_))) {
        let loads = i.mnemonic() == Mnemonic::Mov && i.op0_kind() == OpKind::Register && index == Register::None;
        let r = Some(i.op0_register()).filter(|r| loads && r.is_gpr() && r.size() as i64 == w.ptr)?;
        return Some(Way { register: number(r), from: i.next_ip(), slot: Some((number(base), displacement(&i, image.arch))) });
    }
    let object = |r: &Register| is(*r, |v| matches!(v, Val::Object(_)));
    let other = Some(index).filter(|r| i.memory_index_scale() == 1 && object(r) && !object(&base));
    let r = other.unwrap_or(base);
    r.is_gpr().then(|| Way { register: number(r), from: at, slot: None })
}

/// Whether a function begins here: at a name, or behind the end of another.
pub fn begins(snap: &Snapshot, image: &Image, at: u64) -> bool {
    let mut before = [0];
    let behind = at.is_multiple_of(16) && evidence::bytes(image, snap, at.wrapping_sub(1), &mut before) == 1;
    // What looks like a return may be the end of another instruction.
    let inside = || {
        let mut w = Walk::new(snap, image);
        w.start_of(at).is_some_and(|start| w.states(start, start, State::default(), FEW).contains_key(&at))
    };
    image.name_at(at).is_some() || behind && (before[0] == 0xCC || before[0] == 0xC3 && !inside())
}

/// The register that the first parameter of a function comes in, if it is one.
pub fn first(snap: &Snapshot, image: &Image, function: u64) -> Option<u8> {
    (image.arch == Arch::X64 || Walk::new(snap, image).method(function)).then_some(1)
}

/// How many bytes of memory an instruction reads or writes.
pub fn width(snap: &Snapshot, image: &Image, at: u64) -> Option<u64> {
    let i = Walk::new(snap, image).decode(at)?;
    let n = if i.op_kinds().any(|k| k == OpKind::Memory) { i.memory_size().size() } else { 0 };
    (n > 0).then_some(n as u64)
}

fn number(r: Register) -> u8 {
    r.full_register().number() as u8
}

fn displacement(i: &Instruction, arch: Arch) -> i64 {
    if arch == Arch::X64 { i.memory_displacement64() as i64 } else { i.memory_displacement64() as u32 as i32 as i64 }
}

/// What is known about a value on the way.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Val {
    /// The object's address and this much.
    Object(i64),
    /// From the stack pointer at the function's entry.
    Stack(i64),
    /// Taken out of the object by the instruction there.
    From(u64),
    /// A number that was multiplied by this.
    Times(u32),
}

#[derive(Clone, PartialEq, Default)]
struct State {
    registers: [Option<Val>; 16],
    /// By their distance from the stack pointer at the entry.
    slots: BTreeMap<i64, Val>,
    /// Registers that are as the caller left them, a bit for each. Pushing one saves it.
    saved: u16,
    /// Bytes pushed for the next call, so far as that can be told.
    pushed: i64,
}

impl State {
    fn get(&self, r: Register) -> Option<Val> {
        if r.is_gpr() { self.registers[number(r) as usize] } else { None }
    }
    /// What the number in a register was multiplied by, as far as anybody knows.
    fn times(&self, r: Register) -> u32 {
        if let Some(Val::Times(n)) = self.get(r) { n } else { 1 }
    }
    fn set(&mut self, r: u8, v: impl Into<Option<Val>>) {
        self.registers[r as usize] = v.into();
        self.saved &= !(1 << r);
    }
    /// Keep what both say. Returns whether that is less than before.
    fn meet(&mut self, o: &State) -> bool {
        let was = self.clone();
        for (a, b) in self.registers.iter_mut().zip(&o.registers) {
            if a != b {
                *a = None;
            }
        }
        self.slots.retain(|k, v| o.slots.get(k) == Some(v));
        self.saved &= o.saved;
        self.pushed = self.pushed.min(o.pushed);
        *self != was
    }
}

struct Walk<'a> {
    snap: &'a Snapshot,
    image: &'a Image,
    info: InstructionInfoFactory,
    ptr: i64,
    steps: usize,
    touches: Vec<Touch>,
    held: Held,
    /// Function, parameter and where in the object that points.
    entered: HashSet<(u64, usize, i64)>,
}

impl<'a> Walk<'a> {
    fn new(snap: &'a Snapshot, image: &'a Image) -> Self {
        Self { snap, image, info: InstructionInfoFactory::new(), ptr: image.arch.ptr_size() as i64, steps: 0, touches: vec![], held: Held::new(), entered: HashSet::new() }
    }

    fn done(mut self) -> (Vec<Touch>, Held) {
        // What is known about a loaded value belongs to the access that loaded it.
        let (proofs, mut touches): (Vec<Touch>, Vec<Touch>) = self.touches.drain(..).partition(|t| t.size == 0);
        for p in proofs {
            touches.iter_mut().filter(|t| t.at == p.at && !t.write).for_each(|t| t.kind.0 |= p.kind.0);
        }
        self.touches = touches;
        self.touches.sort_by_key(|t| (t.at, t.offset, t.size, t.write));
        self.touches.dedup_by(|b, a| {
            let same = (a.at, a.offset, a.size, a.write) == (b.at, b.offset, b.size, b.write);
            if same {
                a.kind.0 |= b.kind.0;
                a.step = a.step.max(b.step);
            }
            same
        });
        for places in self.held.values_mut() {
            places.sort_by_key(|p| p.start);
            let mut out: Vec<Range<u32>> = vec![];
            for p in places.drain(..) {
                match out.last_mut() {
                    Some(l) if p.start <= l.end => l.end = l.end.max(p.end),
                    _ => out.push(p),
                }
            }
            *places = out;
        }
        (self.touches, self.held)
    }

    fn decode(&self, at: u64) -> Option<Instruction> {
        if !self.image.arch.is_x86() {
            return None;
        }
        let mut b = [0; 15];
        let n = evidence::bytes(self.image, self.snap, at, &mut b);
        let i = Decoder::with_ip(self.ptr as u32 * 8, &b[..n], at, DecoderOptions::NONE).decode();
        (!i.is_invalid()).then_some(i)
    }

    /// Where the function around an instruction begins: at a name, or behind the filling between two.
    fn start_of(&self, at: u64) -> Option<u64> {
        let named = self.image.names.partition_point(|n| n.0 <= at).checked_sub(1).map(|i| self.image.names[i].0).filter(|n| at - n < LONG);
        let section = self.image.sections.iter().find(|s| at >= s.va && at - s.va < s.vsize)?;
        let from = named.unwrap_or(at.saturating_sub(LONG)).max(section.va);
        let mut b = vec![0; (at - from) as usize];
        let n = evidence::bytes(self.image, self.snap, from, &mut b);
        let filled = (1..n).rev().find(|i| (from + *i as u64).is_multiple_of(16) && b[i - 1] == 0xCC && b[*i] != 0xCC);
        filled.map(|i| from + i as u64).or(named)
    }

    /// Whether a 32-bit function takes its first parameter in ecx, as methods do.
    fn method(&mut self, function: u64) -> bool {
        let mut at = function;
        for _ in 0..64 {
            let Some(i) = self.decode(at) else { return false };
            // Pushed at the start it only makes room.
            if i.mnemonic() != Mnemonic::Push {
                let used = |write: bool, info: &iced_x86::InstructionInfo| {
                    info.used_registers().iter().any(|r| r.register().full_register32() == Register::ECX && if write { writes(r.access()) } else { !matches!(r.access(), OpAccess::Write | OpAccess::CondWrite) })
                };
                let info = self.info.info(&i);
                if used(false, info) {
                    return true;
                }
                if used(true, info) || i.flow_control() == FlowControl::Call {
                    return false;
                }
            }
            match i.flow_control() {
                FlowControl::Return | FlowControl::UnconditionalBranch | FlowControl::IndirectBranch => return false,
                _ => at = i.next_ip(),
            }
        }
        false
    }

    /// Parameter `param` of a function points `by` behind the start of the object.
    fn function(&mut self, function: u64, param: usize, by: i64, depth: usize) {
        if depth > DEPTH || !self.entered.insert((function, param, by)) {
            return;
        }
        let mut s = State::default();
        s.set(4, Val::Stack(0));
        let v = Val::Object(by);
        if self.ptr == 8 {
            match [1, 2, 8, 9].get(param) {
                Some(r) => s.set(*r, v),
                None => drop(s.slots.insert(8 + 8 * param as i64, v)),
            }
        } else {
            match (self.method(function), param) {
                (true, 0) => s.set(1, v),
                (method, n) => drop(s.slots.insert(4 + 4 * (n - method as usize) as i64, v)),
            }
        }
        s.saved = !0;
        self.code(function, function, s, depth);
    }

    /// Follow a function from one of its instructions, and note what is done with the object.
    fn code(&mut self, function: u64, from: u64, s: State, depth: usize) {
        for (at, s) in self.states(function, from, s, STEPS) {
            let Some(i) = self.decode(at) else { continue };
            self.look(function, &i, &s);
            let target = match i.flow_control() {
                FlowControl::Call => x86_target(&i).filter(|_| i.is_call_near()),
                FlowControl::UnconditionalBranch => Some(i.near_branch_target()).filter(|t| self.leaves(function, *t)),
                _ => None,
            };
            if let Some(t) = target {
                self.hand_on(&i, t, &s, depth);
            }
        }
    }

    /// What each instruction of a function has at hand, once nothing new is learned about any.
    fn states(&mut self, function: u64, from: u64, s: State, steps: usize) -> HashMap<u64, State> {
        let mut known: HashMap<u64, State> = HashMap::new();
        let mut open = vec![(from, s)];
        while let Some((mut at, mut s)) = open.pop() {
            loop {
                match known.get_mut(&at) {
                    Some(k) => {
                        if !k.meet(&s) {
                            break;
                        }
                        s = k.clone();
                    }
                    None => drop(known.insert(at, s.clone())),
                }
                self.steps += 1;
                let Some(i) = self.decode(at).filter(|_| self.steps < steps) else { break };
                self.step(&i, &mut s);
                match i.flow_control() {
                    FlowControl::ConditionalBranch => open.push((i.near_branch_target(), s.clone())),
                    FlowControl::UnconditionalBranch if self.leaves(function, i.near_branch_target()) => break,
                    FlowControl::UnconditionalBranch => {
                        at = i.near_branch_target();
                        continue;
                    }
                    FlowControl::Return | FlowControl::IndirectBranch | FlowControl::Interrupt | FlowControl::Exception => break,
                    _ => {}
                }
                at = i.next_ip();
            }
        }
        known
    }

    /// Whether a jump goes to another function.
    fn leaves(&self, function: u64, to: u64) -> bool {
        to < function || to - function > LONG * 4 || to != function && self.image.names.binary_search_by_key(&to, |n| n.0).is_ok()
    }

    /// The parameters of a call that point into the object.
    fn hand_on(&mut self, i: &Instruction, to: u64, s: &State, depth: usize) {
        let mut given = vec![];
        let mut give = |param: usize, v: Option<Val>| {
            if let Some(Val::Object(by)) = v {
                given.push((param, by));
            }
        };
        // At the entry of the other function the return address lies on top.
        let top = match s.get(Register::RSP) {
            Some(Val::Stack(sp)) if i.flow_control() == FlowControl::Call => Some(sp),
            Some(Val::Stack(sp)) => Some(sp + self.ptr),
            _ => None,
        };
        let ptr = self.ptr;
        let slot = |n: i64| top.and_then(|t| s.slots.get(&(t + n * ptr))).copied();
        if ptr == 8 {
            [1, 2, 8, 9].iter().enumerate().for_each(|(n, r)| give(n, s.registers[*r]));
            (4..8).for_each(|n| give(n, slot(n as i64)));
        } else {
            let method = s.registers[1].is_some_and(|v| matches!(v, Val::Object(_))) && self.method(to);
            if method {
                give(0, s.registers[1]);
            }
            (0..6).for_each(|n| give(n + method as usize, slot(n as i64)));
        }
        for (param, by) in given {
            self.function(to, param, by, depth + 1);
        }
    }

    /// Where memory is that an instruction names, if it is known.
    fn place(&self, i: &Instruction, s: &State) -> Option<Val> {
        if i.memory_index() != Register::None {
            return None;
        }
        let by = displacement(i, self.image.arch);
        match s.get(i.memory_base())? {
            Val::Object(o) => Some(Val::Object(o + by)),
            Val::Stack(o) => Some(Val::Stack(o + by)),
            Val::From(_) | Val::Times(_) => None,
        }
    }

    /// What an instruction multiplies a number by, which is then the distance between two of several.
    fn multiplied(&self, i: &Instruction, s: &State) -> Option<Val> {
        let register = |n: u32| (i.op_count() > n && i.op_kind(n) == OpKind::Register).then(|| i.op_register(n)).filter(|r| r.is_gpr() && r.size() >= 4);
        let by = match i.mnemonic() {
            Mnemonic::Mov | Mnemonic::Movsxd => s.times(register(1)?),
            Mnemonic::Cdqe => s.times(Register::RAX),
            Mnemonic::Shl => s.times(register(0)?).checked_mul(1u32.checked_shl(i.try_immediate(1).ok()? as u32)?)?,
            Mnemonic::Imul => register(1).map_or(1, |r| s.times(r)).checked_mul(u32::try_from(i.try_immediate(2).ok()?).ok()?)?,
            Mnemonic::Add if register(0)? == register(1)? => s.times(i.op0_register()).checked_mul(2)?,
            Mnemonic::Lea => {
                let (base, index) = (i.memory_base(), i.memory_index());
                let scaled = s.times(index).checked_mul(i.memory_index_scale())?;
                match () {
                    _ if index == Register::None => s.times(base),
                    _ if base == Register::None => scaled,
                    _ if base == index => scaled.checked_add(s.times(base))?,
                    _ => return None,
                }
            }
            _ => return None,
        };
        (by > 1).then_some(Val::Times(by))
    }

    /// What an instruction changes about what is known.
    fn step(&mut self, i: &Instruction, s: &mut State) {
        let ptr = self.ptr;
        let whole = |r: Register| r.is_gpr() && r.size() as i64 == ptr;
        let moved = |v: Val, by: i64| match v {
            Val::Object(o) => Some(Val::Object(o + by)),
            Val::Stack(o) => Some(Val::Stack(o + by)),
            Val::From(_) => None,
            // One further on, or something beside it.
            Val::Times(n) => Some(Val::Times(n)),
        };
        let immediate = || i.try_immediate(1).ok().map(|n| n as i64);
        let to = (i.op_count() > 0 && i.op0_kind() == OpKind::Register).then(|| i.op0_register());
        // What the instruction gives a register, where that is worth knowing.
        let new = match i.mnemonic() {
            Mnemonic::Mov if i.op1_kind() == OpKind::Register => s.get(i.op1_register()).filter(|_| whole(i.op1_register())),
            Mnemonic::Mov if i.op1_kind() == OpKind::Memory => match self.place(i, s) {
                Some(Val::Stack(at)) => s.slots.get(&at).copied(),
                Some(Val::Object(_)) => Some(Val::From(i.ip())),
                _ => None,
            },
            Mnemonic::Lea => self.place(i, s),
            Mnemonic::Add if to.is_some() => s.get(i.op0_register()).zip(immediate()).and_then(|(v, by)| moved(v, by)),
            Mnemonic::Sub if to.is_some() => s.get(i.op0_register()).zip(immediate()).and_then(|(v, by)| moved(v, -by)),
            // Aligned, it is no longer known where it is, but parameters are then taken from ebp.
            _ => None,
        };
        let new = new.or_else(|| self.multiplied(i, s));
        let stored = (i.op_count() > 1 && i.op0_kind() == OpKind::Memory).then(|| self.place(i, s)).flatten();
        let sp = s.get(Register::RSP);
        match i.mnemonic() {
            Mnemonic::Push => {
                let v = if i.op0_kind() == OpKind::Register { s.get(i.op0_register()) } else { None };
                if let Some(Val::Stack(at)) = sp {
                    put(&mut s.slots, at - ptr, v);
                }
                if i.op0_kind() != OpKind::Register || s.saved >> number(i.op0_register()) & 1 == 0 {
                    s.pushed += ptr;
                }
            }
            Mnemonic::Pop => {
                if let (Some(Val::Stack(at)), Some(r)) = (sp, to) {
                    s.set(number(r), s.slots.get(&at).copied());
                }
                s.set(4, sp.and_then(|v| moved(v, ptr)));
                return;
            }
            _ => {}
        }
        if let Some(Val::Stack(at)) = stored {
            let v = (i.mnemonic() == Mnemonic::Mov && i.op1_kind() == OpKind::Register && whole(i.op1_register())).then(|| s.get(i.op1_register())).flatten();
            s.slots.retain(|k, _| k + ptr <= at || *k >= at + (i.memory_size().size() as i64).max(1));
            put(&mut s.slots, at, v);
        }
        if i.flow_control() == FlowControl::Call || i.flow_control() == FlowControl::IndirectCall {
            let gone: &[u8] = if ptr == 8 { &[0, 1, 2, 8, 9, 10, 11] } else { &[0, 1, 2] };
            gone.iter().for_each(|r| s.set(*r, None));
            if ptr == 4 {
                // The function may take its parameters off the stack itself.
                let by = self.taken(i).unwrap_or(s.pushed);
                s.pushed = 0;
                s.set(4, sp.and_then(|v| moved(v, by)));
            }
            return;
        }
        let pointer = sp.and_then(|v| moved(v, i.stack_pointer_increment() as i64)).filter(|_| i.mnemonic() != Mnemonic::Leave);
        for r in self.info.info(i).used_registers() {
            if writes(r.access()) && r.register().is_gpr() {
                s.set(number(r.register()), None);
            }
        }
        if i.is_stack_instruction() {
            s.set(4, pointer);
        }
        let number_only = matches!(new, Some(Val::Times(_)));
        if i.mnemonic() == Mnemonic::Cdqe {
            s.set(0, new);
        } else if let Some(r) = to.filter(|r| whole(*r) || number_only && r.is_gpr32())
            && new.is_some()
        {
            s.set(number(r), new);
        }
    }

    /// How much a 32-bit call takes off the stack beside the return address. `None` where the function
    /// cannot be read: those are methods and Windows, which take all that was pushed for them.
    fn taken(&self, call: &Instruction) -> Option<i64> {
        let next = self.decode(call.next_ip())?;
        if next.mnemonic() == Mnemonic::Add && next.op0_register() == Register::ESP {
            return Some(0);
        }
        self.takes(x86_target(call).filter(|_| call.is_call_near())?)
    }

    /// The same by the function itself.
    fn takes(&self, mut at: u64) -> Option<i64> {
        let mut pushed = false;
        for _ in 0..2000 {
            let i = self.decode(at)?;
            // Helpers of the compiler make room for whoever calls them, or end by pushing where they return to.
            if i.mnemonic() == Mnemonic::Xchg && [i.op0_register(), i.op1_register()].contains(&Register::ESP) || i.mnemonic() == Mnemonic::Sub && i.op0_register() == Register::ESP && i.op1_kind() == OpKind::Register {
                return None;
            }
            match i.flow_control() {
                FlowControl::Return if pushed => return None,
                FlowControl::Return => return Some(i.stack_pointer_increment() as i64 - 4),
                FlowControl::UnconditionalBranch if i.near_branch_target() > at => at = i.near_branch_target(),
                FlowControl::IndirectBranch => return None,
                _ => at = i.next_ip(),
            }
            pushed = i.mnemonic() == Mnemonic::Push;
        }
        None
    }

    /// Note what an instruction does with the object, and which registers point to it.
    fn look(&mut self, function: u64, i: &Instruction, s: &State) {
        for (r, _) in s.registers.iter().enumerate().filter(|(_, v)| **v == Some(Val::Object(0))) {
            let at = (i.ip() - function.min(i.ip())) as u32;
            self.held.entry((function, r as u8)).or_default().push(at..at + i.len() as u32);
        }
        // What was taken out of the object is an address if it is used as one.
        let mut proven = |v: Option<Val>, bit: u16| {
            if let Some(Val::From(at)) = v {
                self.touches.push(Touch { at, offset: u32::MAX, size: 0, write: false, kind: Kinds::of(bit), step: 0 });
            }
        };
        // Also as the last thing a function does, when it leaves by it.
        let calls = matches!(i.flow_control(), FlowControl::IndirectCall | FlowControl::IndirectBranch);
        if calls && i.op0_kind() == OpKind::Register {
            proven(s.get(i.op0_register()), Kinds::CODE);
        }
        if i.mnemonic() != Mnemonic::Lea && i.op_kinds().any(|k| k == OpKind::Memory) {
            proven(s.get(i.memory_base()), Kinds::DATA);
        }
        let used = self.info.info(i).used_memory().to_vec();
        for m in used {
            let object = |r| if let Some(Val::Object(o)) = s.get(r) { Some(o) } else { None };
            // The number beside it can stand in either place.
            let (o, other) = match (object(m.base()), object(m.index())) {
                (Some(o), _) => (o, m.index()),
                (_, Some(o)) if m.scale() == 1 => (o, m.base()),
                _ => continue,
            };
            let size = m.memory_size();
            let by = if self.ptr == 8 { m.displacement() as i64 } else { m.displacement() as u32 as i32 as i64 };
            let (at, n) = (o + by, size.size());
            if !(0..LARGE).contains(&at) || n == 0 || n > 64 || matches!(m.access(), OpAccess::NoMemAccess | OpAccess::None) {
                continue;
            }
            let mut bits = 0;
            if matches!(size, MemorySize::Float32 | MemorySize::Float64) {
                bits |= FLOAT;
            }
            let (mut n, mut step) = (n, 0);
            if other != Register::None {
                bits |= ARRAY;
                step = s.times(other).saturating_mul(if other == m.index() { m.scale() } else { 1 });
                if n > 8 && matches!(step, 2 | 4 | 8) {
                    // Several at once.
                    n = step as usize;
                } else if (step as usize) < n || step as i64 >= LARGE {
                    // It counts bytes, in steps that nobody can tell from here.
                    step = 0;
                }
            }
            if calls {
                bits |= Kinds::CODE;
            }
            let kind = if bits == 0 { Kinds::UNKNOWN } else { Kinds::of(bits) };
            self.touches.push(Touch { at: i.ip(), offset: at as u32, size: n as u8, write: writes(m.access()), kind, step });
        }
    }
}

fn put(slots: &mut BTreeMap<i64, Val>, at: i64, v: Option<Val>) {
    match v {
        Some(v) => drop(slots.insert(at, v)),
        None => drop(slots.remove(&at)),
    }
}

fn writes(a: OpAccess) -> bool {
    matches!(a, OpAccess::Write | OpAccess::CondWrite | OpAccess::ReadWrite | OpAccess::ReadCondWrite)
}

// ---- the struct

/// All that is known about one offset and size.
#[derive(Clone, Copy)]
struct Field {
    offset: u32,
    size: u32,
    kind: Kinds,
    /// Of an array: how far apart its elements are, 0 if that is not known, and how many there are at least.
    step: u32,
    least: u32,
}

impl Field {
    fn array(&self) -> bool {
        self.kind.has(ARRAY)
    }
    fn end(&self) -> u32 {
        self.offset + self.apart() * (self.least - 1) + self.size
    }
    fn apart(&self) -> u32 {
        self.step.max(self.size)
    }
    fn overlaps(&self, o: &Field) -> bool {
        self.offset < o.end() && o.offset < self.end()
    }
}

/// Elements of an array that have several fields, or more to them than is known.
struct Row {
    offset: u32,
    step: u32,
    least: u32,
    /// By their distance from the start of an element.
    fields: Vec<Field>,
}

fn gcd(a: u32, b: u32) -> u32 {
    if b == 0 { a } else { gcd(b, a % b) }
}

/// What one instruction was seen to reach in several places is one field with several elements. Each
/// touch comes with whether it was seen, and how many elements there are at least.
fn folded(seen: &[Touch], found: &[Touch]) -> Vec<(Touch, bool, u32)> {
    let mut by: BTreeMap<u64, Vec<Touch>> = BTreeMap::new();
    seen.iter().filter(|t| t.size > 0).for_each(|t| by.entry(t.at).or_default().push(*t));
    by.values_mut().for_each(|all| all.sort_by_key(|t| (t.offset, t.size)));
    let mut out: Vec<(Touch, bool, u32)> = vec![];
    for t in found.iter().filter(|t| t.size > 0) {
        let (mut t, mut least) = (*t, 1);
        if let Some(all) = by.get_mut(&t.at).filter(|_| t.kind.has(ARRAY)) {
            let from = all.partition_point(|s| s.offset < t.offset);
            let apart = all[from..].iter().fold(t.step, |n, s| gcd(n, s.offset - t.offset));
            if apart >= t.size as u32 {
                t.step = apart;
                for s in all.drain(from..) {
                    least = least.max((s.offset - t.offset + s.size as u32).div_ceil(apart));
                    out.push((Touch { offset: t.offset, size: t.size, ..s }, true, 1));
                }
            }
        }
        out.push((t, false, least));
    }
    for all in by.into_values() {
        let mut places = all.clone();
        places.dedup_by_key(|t| t.offset);
        let first = places.first().copied();
        let apart = places.windows(2).map(|w| w[1].offset - w[0].offset).reduce(|a, b| if a == b { a } else { 0 });
        // The code itself is right about an instruction that serves several fields.
        if let (Some(first), Some(apart)) = (first, apart)
            && places.len() >= OFTEN
            && all.iter().all(|t| t.size == first.size && apart >= t.size as u32)
            && !found.iter().any(|t| t.at == first.at)
        {
            out.push((Touch { step: apart, kind: Kinds::of(ARRAY), ..first }, false, places.len() as u32));
            out.extend(all.iter().map(|t| (Touch { offset: first.offset, ..*t }, true, 1)));
        } else {
            out.extend(all.into_iter().map(|t| (t, true, 1)));
        }
    }
    out
}

/// Fields that do not overlap. Those of a row count from `from`.
fn apart(fields: Vec<Field>, from: u32, unsure: &mut Vec<String>) -> Vec<Field> {
    // Copying and clearing goes over several fields at once, so who has others inside comes last.
    let several = |f: &Field| f.size > 8 || !f.array() && fields.iter().any(|o| o.offset > f.offset && o.end() <= f.end());
    let mut order = fields.clone();
    order.sort_by_key(|f| (several(f), std::cmp::Reverse(f.size), f.offset));
    let mut kept: Vec<Field> = vec![];
    for f in order {
        match kept.iter_mut().find(|k| k.overlaps(&f)) {
            None => kept.push(f),
            Some(k) if !several(&f) => {
                let (a, b, at) = (k.size, f.size, from + f.offset);
                unsure.push(if k.offset == f.offset { format!("+{at:X} is used as {a} bytes and as {b}") } else { format!("{b} bytes at +{at:X} overlap those at +{:X}", from + k.offset) });
            }
            Some(_) => {}
        }
    }
    kept.sort_by_key(|f| f.offset);
    kept
}

/// Take the arrays whose elements are larger than one field out of these, together with whatever
/// belongs to their elements.
fn rows(fields: &mut Vec<Field>, unsure: &mut Vec<String>) -> Vec<Row> {
    let wide = |f: &Field| f.array() && f.step > f.size;
    let mut rows: Vec<Row> = vec![];
    for f in fields.extract_if(.., |f| wide(f)) {
        // The next element can have been asked for as well.
        let within = |r: &Row| r.step == f.step && (f.offset - r.offset) / r.step <= r.least && (f.offset - r.offset) % r.step + f.size <= r.step;
        match rows.last_mut().filter(|r| within(r)) {
            Some(r) => {
                let by = f.offset - r.offset;
                r.least = r.least.max(by / r.step + f.least);
                r.fields.push(Field { offset: by % r.step, ..f });
            }
            None => rows.push(Row { offset: f.offset, step: f.step, least: f.least, fields: vec![Field { offset: 0, ..f }] }),
        }
    }
    // An array inside the elements of another is more than can be told apart here.
    let starts: Vec<u32> = rows.iter().map(|r| r.offset).chain(fields.iter().filter(|f| f.array()).map(|f| f.offset)).collect();
    let next = |r: &Row| starts.iter().copied().filter(|s| *s > r.offset).min().unwrap_or(u32::MAX);
    for r in rows.extract_if(.., |r| next(r) < r.offset + r.step) {
        fields.extend(r.fields.iter().map(|f| Field { offset: r.offset + f.offset, step: 0, least: 1, ..*f }));
    }
    fields.sort_by_key(|f| (f.offset, f.size));
    for r in &mut rows {
        let end = next(r);
        let mut on = true;
        fields.retain(|f| {
            let (Some(by), true) = (f.offset.checked_sub(r.offset), on && f.offset < end) else { return true };
            let (nth, by) = (by / r.step, by % r.step);
            if f.size > 8 {
                return nth >= r.least;
            }
            // Behind the elements that are certain, the row goes on as long as the fields are the same.
            let same = r.fields.iter().any(|o| (o.offset, o.size, o.kind.has(FLOAT)) == (by, f.size, f.kind.has(FLOAT)));
            on = same && nth <= r.least || nth < r.least && by + f.size <= r.step;
            if on {
                r.least = r.least.max(nth + 1);
                r.fields.push(Field { offset: by, ..*f });
            }
            !on
        });
        r.fields.iter_mut().for_each(|f| (f.kind.0, f.step, f.least) = (f.kind.0 & !ARRAY, 0, 1));
        r.fields.sort_by_key(|f| (f.offset, f.size));
        r.fields.dedup_by(|b, a| {
            let same = (a.offset, a.size) == (b.offset, b.size);
            if same {
                a.kind.0 |= b.kind.0;
            }
            same
        });
        r.fields = apart(std::mem::take(&mut r.fields), r.offset, unsure);
    }
    rows
}

/// `size` is that of the heap block, when it is known.
pub fn from_uses(seen: &[Touch], found: &[Touch], size: Option<u32>, types: &Types) -> Draft {
    let mut unsure = vec![];
    let mut all: BTreeMap<(u32, u8), (Kinds, Field)> = BTreeMap::new();
    for (t, ran, least) in folded(seen, found) {
        let (values, f) = all.entry((t.offset, t.size)).or_insert((Kinds::UNKNOWN, Field { offset: t.offset, size: t.size as u32, kind: Kinds::UNKNOWN, step: 0, least }));
        // Values have to agree. What an instruction does with it holds for all of them.
        if ran {
            *values = values.and(t.kind);
        } else {
            f.kind.0 |= t.kind.0;
        }
        (f.step, f.least) = (gcd(f.step, t.step), f.least.max(least));
    }
    let mut fields: Vec<Field> = all.into_values().map(|(values, f)| Field { kind: Kinds(values.0 | f.kind.0), ..f }).collect();
    if let Some(size) = size {
        let beyond = fields.iter().filter(|f| f.end() > size).map(|f| f.offset).min();
        if let Some(b) = beyond {
            unsure.push(format!("+{b:X} is used too, although the block ends at {size:X}. Perhaps some are larger"));
        }
        fields.retain(|f| f.end() <= size);
    }
    if fields.is_empty() {
        return Draft::default();
    }
    let mut rows = rows(&mut fields, &mut unsure);
    // Elements of an array that are certain, but were reached without a number.
    let arrays: Vec<Field> = fields.iter().filter(|f| f.array()).copied().collect();
    fields.retain(|f| f.array() || !arrays.iter().any(|a| f.size == a.size && f.offset > a.offset && f.end() <= a.end() && (f.offset - a.offset).is_multiple_of(a.apart())));
    let single = |f: Field| Row { offset: f.offset, step: f.apart(), least: f.least, fields: vec![Field { offset: 0, ..f }] };
    rows.extend(apart(fields, 0, &mut unsure).into_iter().map(single));
    rows.sort_by_key(|r| r.offset);

    let name = (1..).map(|n| if n == 1 { "Object".to_string() } else { format!("Object{n}") }).find(|n| types.get(n).is_none()).unwrap();
    let mut body = String::new();
    let mut packed = false;
    let mut at = 0;
    let unknown = |body: &mut String, indent: &str, from: u32, to: u32| {
        if to > from {
            let _ = writeln!(body, "{indent}BYTE unknown_{from:X}[0x{:X}];", to - from);
        }
    };
    let starts: Vec<u32> = rows.iter().map(|r| r.offset).collect();
    for (i, r) in rows.iter_mut().enumerate() {
        let next = starts.get(i + 1).copied().or(size);
        let f = r.fields[0];
        let plain = r.fields.len() == 1 && f.size == r.step;
        let array = !plain || f.array();
        // An element begins where the field before ends, if only then all of them fit exactly.
        if let Some(n) = next.filter(|n| !plain && r.offset - at < r.step && (n - at).is_multiple_of(r.step)) {
            r.fields.iter_mut().for_each(|f| f.offset += r.offset - at);
            r.least = r.least.min((n - at) / r.step);
            r.offset = at;
        }
        unknown(&mut body, "    ", at, r.offset);
        at = r.offset;
        let start = r.offset;
        let room = next.map(|n| (n - start) / r.step);
        if !plain && room.is_some_and(|n| n < r.least) {
            unsure.push(format!("There are several like those at +{start:X}, {:X} apart, but there is no room for them", r.step));
            for f in r.fields.iter().filter(|f| next.is_none_or(|n| start + f.end() <= n)) {
                unknown(&mut body, "    ", at, start + f.offset);
                let _ = writeln!(body, "    {};", declared(&Field { offset: start + f.offset, ..*f }, None, types.ptr() as u32));
                packed |= f.size <= 8 && !(start + f.offset).is_multiple_of(f.size);
                at = start + f.end();
            }
            continue;
        }
        let many = if array { room.unwrap_or(0).max(r.least) } else { 1 };
        if array {
            match room {
                None => unsure.push(format!("How many there are at +{start:X} is unknown")),
                Some(n) if n > r.least => unsure.push(format!("How many there are at +{start:X} is not certain. There is room for {n}")),
                _ => {}
            }
        }
        if plain {
            if f.array() && f.step == 0 {
                unsure.push(format!("The elements at +{start:X} may be further apart"));
            }
            let _ = writeln!(body, "    {};", declared(&Field { offset: start, ..f }, array.then_some(many), types.ptr() as u32));
        } else {
            let mut by = 0;
            body += "    struct {\n";
            for f in &r.fields {
                unknown(&mut body, "        ", by, f.offset);
                let _ = writeln!(body, "        {};", declared(f, None, types.ptr() as u32));
                by = f.end();
            }
            unknown(&mut body, "        ", by, r.step);
            let _ = writeln!(body, "    }} field_{start:X}[{many}];");
        }
        packed |= r.fields.iter().any(|f| f.size <= 8 && !((start + f.offset).is_multiple_of(f.size) && (plain || r.step.is_multiple_of(f.size))));
        at = start + r.step * many;
    }
    if let Some(size) = size {
        unknown(&mut body, "    ", at, size);
        at = size;
    } else {
        unsure.push("How large it is as a whole is unknown".into());
    }
    // Otherwise a larger field before would round the size up.
    packed |= rows.iter().flat_map(|r| &r.fields).any(|f| f.size <= 8 && !at.is_multiple_of(f.size)) && size.is_some();
    let source = format!("typedef struct {name} {{\n{body}}} {name};\n");
    let source = if packed { format!("#pragma pack(push, 1)\n{source}#pragma pack(pop)\n") } else { source };
    Draft { source, unsure, holds: Holds::new() }
}

fn declared(f: &Field, many: Option<u32>, ptr: u32) -> String {
    let at = f.offset;
    let n = many.map_or(String::new(), |n| format!("[{n}]"));
    if f.size == ptr && !f.kind.has(FLOAT) {
        let k = |bit| f.kind.has(bit);
        let what = match () {
            _ if k(Kinds::CODE) => return format!("void (*call_{at:X}{n})(void)"),
            _ if k(Kinds::TEXT) && k(Kinds::DATA | Kinds::HEAP | Kinds::STACK) => "char *text",
            _ if k(Kinds::WIDE) && k(Kinds::DATA | Kinds::HEAP | Kinds::STACK) => "WCHAR *text",
            // A table at the start, whose entries are called.
            _ if k(Kinds::DATA) && at == 0 => return "void **vtable".into(),
            _ if k(Kinds::DATA | Kinds::HEAP | Kinds::STACK) => "void *pointer",
            _ if k(Kinds::HANDLE) => "HANDLE handle",
            _ if ptr == 8 => "QWORD field",
            _ => "int field",
        };
        return format!("{what}_{at:X}{n}");
    }
    let float = f.kind.has(FLOAT);
    match f.size {
        1 => format!("BYTE field_{at:X}{n}"),
        2 => format!("WORD field_{at:X}{n}"),
        4 if float => format!("float field_{at:X}{n}"),
        4 => format!("int field_{at:X}{n}"),
        8 if float => format!("double field_{at:X}{n}"),
        8 => format!("QWORD field_{at:X}{n}"),
        size => format!("BYTE field_{at:X}[{}]", size * many.unwrap_or(1)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        core::buffer::Buffer,
        re::{
            image::Section,
            types::{Type, parse, read, win32},
        },
    };
    use std::sync::Arc;

    const BASE: u64 = 0x40_1000;

    /// A file that is nothing but this code.
    fn code(arch: Arch, bytes: &[u8]) -> (Snapshot, Image) {
        let n = bytes.len() as u64;
        let section = Section { name: ".text".into(), offset: 0, size: n, va: BASE, vsize: n, read: true, write: false, exec: true };
        (Buffer::from_vec(bytes.to_vec()).snapshot(), Image::live(arch, BASE, None, vec![section], vec![]))
    }
    fn reach(arch: Arch, bytes: &[u8], param: u8) -> Vec<(u32, u8, bool)> {
        let (snap, image) = code(arch, bytes);
        let mut all: Vec<_> = reached(&snap, &image, BASE, param).iter().map(|t| (t.offset, t.size, t.write)).collect();
        all.sort_unstable();
        all.dedup();
        all
    }
    fn touch(offset: u32, size: u8, bits: u16) -> Touch {
        Touch { at: 1, offset, size, write: false, kind: Kinds::of(bits), step: 0 }
    }
    /// One of several, which are this far apart.
    fn one_of(at: u64, offset: u32, size: u8, step: u32) -> Touch {
        Touch { at, step, ..touch(offset, size, ARRAY) }
    }
    fn types() -> Types {
        Types { libs: vec![win32::lib(8)] }
    }
    fn size(source: &str) -> u32 {
        parse::c("Yours", source, 8, &types()).unwrap().defs.last().unwrap().size as u32
    }

    /// A function that is given the object, reads its second field and hands it on to one that only lowers
    /// a number.
    #[test]
    fn a_pointer_to_the_first_field_is_not_one_to_the_object() {
        let bytes = [
            &[0x8B, 0x51, 0x04][..],             // mov edx,[rcx+4]
            &[0xE8, 0x08, 0, 0, 0],              // call 10
            &[0xC3, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC],
            &[0x29, 0x11, 0xC3],                 // sub [rcx],edx; ret
        ]
        .concat();
        let (snap, image) = code(Arch::X64, &bytes);
        let (touches, held) = follow(&snap, &image, BASE, 0);
        assert_eq!(held.keys().copied().collect::<Vec<_>>(), [(BASE, 1), (BASE + 0x10, 1)]);
        assert_eq!(certain(&touches, &held), [BASE].into());
    }

    #[test]
    fn what_a_function_takes_off_the_stack() {
        let takes = |bytes: &[u8]| {
            let (snap, image) = code(Arch::X86, bytes);
            takes(&snap, &image, BASE)
        };
        assert_eq!(takes(&[0x53, 0x5B, 0xC2, 0x08, 0x00]), Some(8)); // push ebx; pop ebx; ret 8
        assert_eq!(takes(&[0x33, 0xC0, 0xC3]), Some(0));
        // Helpers that leave the stack another one: xchg eax,esp; ret and sub esp,eax; ret and push ecx; ret.
        assert_eq!([&[0x94, 0xC3][..], &[0x2B, 0xE0, 0xC3], &[0x51, 0xC3]].map(takes), [None; 3]);
    }

    #[test]
    fn a_pointer_is_followed_through_registers_stack_and_calls() {
        let bytes = [
            &[0x53, 0x48, 0x83, 0xEC, 0x20][..], // push rbx; sub rsp,20
            &[0x48, 0x89, 0x4C, 0x24, 0x08],       // mov [rsp+8],rcx
            &[0x48, 0x8B, 0x5C, 0x24, 0x08],       // mov rbx,[rsp+8]
            &[0x33, 0xC9],                         // xor ecx,ecx
            &[0x8B, 0x41, 0x40],                   // mov eax,[rcx+40], which is another object
            &[0x48, 0x8D, 0x53, 0x10],             // lea rdx,[rbx+10]
            &[0xE8, 0x09, 0, 0, 0],                // call the function below
            &[0x89, 0x43, 0x18],                   // mov [rbx+18],eax
            &[0x48, 0x83, 0xC4, 0x20, 0x5B, 0xC3], // add rsp,20; pop rbx; ret
            &[0xF3, 0x0F, 0x10, 0x42, 0x04, 0xC3], // movss xmm0,[rdx+4]; ret
        ]
        .concat();
        assert_eq!(reach(Arch::X64, &bytes, 0), [(0x14, 4, false), (0x18, 4, true)]);
        let (snap, image) = code(Arch::X64, &bytes);
        let (touches, held) = follow(&snap, &image, BASE, 0);
        assert!(touches[1].kind.has(FLOAT) && !touches[0].kind.has(FLOAT));
        // rcx until it is cleared, rbx from where it is loaded to where it is given back.
        assert_eq!(held[&(BASE, 1)], [0..17]);
        assert_eq!(held[&(BASE, 3)], [15..37]);
        assert_eq!(held.len(), 2);
    }

    #[test]
    fn what_holds_only_on_one_way_is_not_believed() {
        let bytes = [
            &[0x84, 0xD2, 0x74, 0x03][..], // test dl,dl; je past the next
            &[0x48, 0x8B, 0xC8],             // mov rcx,rax
            &[0x8B, 0x41, 0x08, 0xC3],       // mov eax,[rcx+8]; ret
        ]
        .concat();
        assert!(reach(Arch::X64, &bytes, 0).is_empty());
    }

    #[test]
    fn a_loop_ends_and_a_function_can_call_itself() {
        let bytes = [
            &[0x8B, 0x41, 0x0C][..],       // mov eax,[rcx+C]
            &[0x48, 0x83, 0xC1, 0x04],     // add rcx,4
            &[0x48, 0x3B, 0xCA, 0x75, 0xF4], // cmp rcx,rdx; jne to the start
            &[0xE8, 0xEF, 0xFF, 0xFF, 0xFF, 0xC3], // call itself; ret
        ]
        .concat();
        // How far it has gone by then is not known, but the function begins with it.
        assert!(reach(Arch::X64, &bytes, 0).iter().all(|t| t.1 == 4));
        assert_eq!(reach(Arch::Arm64, &bytes, 0), []);
    }

    #[test]
    fn parameters_of_32_bit_code_are_on_the_stack_or_in_ecx() {
        // mov eax,[esp+8]; mov cx,[eax+6]; ret
        assert_eq!(reach(Arch::X86, &[0x8B, 0x44, 0x24, 0x08, 0x66, 0x8B, 0x48, 0x06, 0xC3], 1), [(6, 2, false)]);
        // push esi; mov esi,ecx; push 1; call the next; mov [esi+8],eax; pop esi; ret; next: ret 4
        let method = [0x56, 0x8B, 0xF1, 0x6A, 0x01, 0xE8, 0x05, 0, 0, 0, 0x89, 0x46, 0x08, 0x5E, 0xC3, 0xC2, 0x04, 0x00];
        assert_eq!(reach(Arch::X86, &method, 0), [(8, 4, true)]);
    }

    /// push esi; mov esi,[esp+8]; push 1; mov eax,[esi]; call [eax+4]; mov eax,[esi+C]; pop esi; mov eax,[esp+4]; mov ecx,[eax+10]; ret
    #[test]
    fn a_method_that_cannot_be_read_takes_what_was_pushed() {
        let bytes = [0x56, 0x8B, 0x74, 0x24, 0x08, 0x6A, 0x01, 0x8B, 0x06, 0xFF, 0x50, 0x04, 0x8B, 0x46, 0x0C, 0x5E, 0x8B, 0x44, 0x24, 0x04, 0x8B, 0x48, 0x10, 0xC3];
        assert_eq!(reach(Arch::X86, &bytes, 0), [(0, 4, false), (0xC, 4, false), (0x10, 4, false)]);
    }

    #[test]
    fn a_struct_has_the_offsets_that_were_used() {
        let pointer = touch(8, 8, Kinds::DATA);
        let found = [touch(0x18, 4, 0), touch(0x18, 1, 0), pointer, touch(0x20, 16, 0), touch(0x20, 4, FLOAT), touch(0x24, 4, FLOAT), one_of(1, 0x30, 4, 4)];
        let d = from_uses(&[], &found, Some(0x48), &types());
        assert_eq!(size(&d.source), 0x48, "{}", d.source);
        for line in ["    BYTE unknown_0[0x8];", "    void *pointer_8;", "    int field_18;", "    float field_20;", "    float field_24;", "    int field_30[6];"] {
            assert!(d.source.contains(line), "{line} in\n{}", d.source);
        }
        assert_eq!(d.unsure, ["+18 is used as 4 bytes and as 1", "How many there are at +30 is not certain. There is room for 6"]);
        // Nothing known gives nothing.
        assert_eq!(from_uses(&[], &[], Some(8), &types()), Draft::default());
    }

    /// In the draft and without the lines around the fields.
    fn fields(d: &Draft) -> Vec<&str> {
        d.source.lines().filter(|l| l.starts_with("    ")).map(str::trim).collect()
    }

    #[test]
    fn an_array_that_was_seen_running_is_one_field() {
        let found = [one_of(0x1000, 0x30, 4, 4), touch(8, 4, 0)];
        let seen: Vec<Touch> = (0..4).map(|i| Touch { at: 0x1000, ..touch(0x30 + i * 4, 4, 0) }).collect();
        // Every one of them is certain now.
        let d = from_uses(&seen, &found, Some(0x40), &types());
        assert!(fields(&d).contains(&"int field_30[4];") && d.unsure.is_empty(), "{d:?}");
        let d = from_uses(&seen[..3], &found, None, &types());
        assert!(fields(&d).contains(&"int field_30[3];"), "{d:?}");
        // Where the code hides the distance, what was seen has it.
        let far: Vec<Touch> = [0, 2, 1].map(|i| Touch { at: 0x1000, ..touch(0x30 + i * 20, 4, 0) }).into();
        let found = [one_of(0x1000, 0x30, 4, 0)];
        let d = from_uses(&far, &found, Some(0x30 + 60), &types());
        assert_eq!(fields(&d), ["BYTE unknown_0[0x30];", "struct {", "int field_0;", "BYTE unknown_4[0x10];", "} field_30[3];"], "{d:?}");
        assert_eq!(from_uses(&[], &found, Some(0x34), &types()).unsure, ["The elements at +30 may be further apart"]);
        // A loop that moves a pointer has nothing in its code that says array.
        let many: Vec<Touch> = (0..5000).map(|i| touch(0x10 + i * 4, 4, 0)).collect();
        let d = from_uses(&many, &[], Some(0x10 + 5000 * 4), &types());
        assert_eq!(fields(&d), ["BYTE unknown_0[0x10];", "int field_10[5000];"]);
        // But a function that is handed one field after the other does.
        let each: Vec<Touch> = (0..4).map(|i| touch(0x10 + i * 4, 4, 0)).collect();
        assert_eq!(fields(&from_uses(&each, &each, Some(0x20), &types())).len(), 5);
    }

    #[test]
    fn elements_have_fields_and_a_distance() {
        // Two fields of each, one of the second without a number, and something else behind them.
        let found = [touch(0, 4, 0), one_of(1, 0x10, 4, 8), Touch { kind: Kinds::of(ARRAY | FLOAT), ..one_of(2, 0x14, 4, 8) }, touch(0x18, 4, 0), touch(0x50, 2, 0)];
        let d = from_uses(&[], &found, Some(0x58), &types());
        assert_eq!(fields(&d)[2..6], ["struct {", "int field_0;", "float field_4;", "} field_10[8];"], "{}", d.source);
        assert_eq!(d.unsure, ["How many there are at +10 is not certain. There is room for 8"]);
        assert_eq!(size(&d.source), 0x58);
        // Only one field in the middle: elements begin where all of them fit.
        let d = from_uses(&[], &[touch(0x5C, 4, 0), one_of(1, 0x68, 4, 20), touch(0xB0, 4, 0)], Some(0xB4), &types());
        assert_eq!(fields(&d)[2..7], ["struct {", "BYTE unknown_0[0x8];", "int field_8;", "BYTE unknown_C[0x8];", "} field_60[4];"], "{}", d.source);
        assert_eq!(size(&d.source), 0xB4);
        // No room for a second one, and an array inside of another.
        for found in [vec![one_of(1, 0x10, 4, 0x40)], vec![one_of(1, 0x10, 4, 16), one_of(2, 0x14, 4, 4)]] {
            let d = from_uses(&[], &found, Some(0x28), &types());
            assert_eq!(size(&d.source), 0x28, "{}", d.source);
            assert!(!d.unsure.is_empty());
        }
    }

    #[test]
    fn a_number_that_was_multiplied_says_how_far_apart() {
        let steps = |arch, bytes: &[u8]| {
            let (snap, image) = code(arch, bytes);
            reached(&snap, &image, BASE, 0).iter().map(|t| (t.offset, t.size, t.step, t.kind.has(ARRAY))).collect::<Vec<_>>()
        };
        // movsxd rax,edx; lea rdx,[rax+rax*4]; mov eax,[rcx+rdx*4+60]; ret
        assert_eq!(steps(Arch::X64, &[0x48, 0x63, 0xC2, 0x48, 0x8D, 0x14, 0x80, 0x8B, 0x44, 0x91, 0x60, 0xC3]), [(0x60, 4, 20, true)]);
        // imul eax,edx,58; cdqe; mov eax,[rax+rcx+10]; ret
        assert_eq!(steps(Arch::X64, &[0x6B, 0xC2, 0x58, 0x48, 0x98, 0x8B, 0x44, 0x08, 0x10, 0xC3]), [(0x10, 4, 0x58, true)]);
        // shl rdx,4; mov eax,[rcx+rdx]; mov edx,eax; mov al,[rcx+rdx+8]; mov eax,[rcx+rdx+C]; ret
        let shifted = [&[0x48, 0xC1, 0xE2, 0x04][..], &[0x8B, 0x04, 0x11], &[0x8B, 0xD0], &[0x8A, 0x44, 0x11, 0x08], &[0x8B, 0x44, 0x11, 0x0C, 0xC3]].concat();
        assert_eq!(steps(Arch::X64, &shifted), [(0, 4, 16, true), (8, 1, 1, true), (0xC, 4, 0, true)]);
        // mov eax,[esp+8]; mov ecx,[esp+4]; lea eax,[eax+eax*2]; mov eax,[ecx+eax*8+8]; ret
        assert_eq!(steps(Arch::X86, &[0x8B, 0x44, 0x24, 0x08, 0x8B, 0x4C, 0x24, 0x04, 0x8D, 0x04, 0x40, 0x8B, 0x44, 0xC1, 0x08, 0xC3]), [(8, 4, 24, true)]);
    }

    #[test]
    fn the_stack_and_a_number_are_no_object() {
        // push ebp; mov ebp,esp; mov esi,[ebp+8]; mov [ebp-4],eax; mov eax,[esi+ecx*4+10]; mov eax,[esp+eax*4]
        let bytes = [0x55, 0x8B, 0xEC, 0x8B, 0x75, 0x08, 0x89, 0x45, 0xFC, 0x8B, 0x44, 0x8E, 0x10, 0x8B, 0x04, 0x84];
        // Behind the filling after another function, as nothing has a name here.
        let bytes = [&[0xCC; 16][..], &bytes].concat();
        let (snap, image) = code(Arch::X86, &bytes);
        let at = |by: u64| through(&snap, &image, BASE + 16 + by);
        assert_eq!(at(3), Some(Way { register: 6, from: BASE + 22, slot: Some((5, 8)) }));
        assert_eq!(at(6), None);
        assert_eq!(at(9), Some(Way { register: 6, from: BASE + 25, slot: None }));
        assert_eq!(at(13), None);
        assert!(begins(&snap, &image, BASE + 16) && !begins(&snap, &image, BASE + 19));
        // mov eax,[rax+rcx+30] and [rcx+rax+30]: rcx is what the function was given.
        for sib in [0x08, 0x01] {
            let (snap, image) = code(Arch::X64, &[&[0xCC; 16][..], &[0x33, 0xC0, 0x8B, 0x44, sib, 0x30, 0xC3]].concat());
            assert_eq!(through(&snap, &image, BASE + 18).map(|w| w.register), Some(1));
        }
    }

    #[test]
    fn values_that_agree_say_what_a_field_is() {
        let seen = [touch(0, 8, Kinds::DATA | Kinds::HEAP | Kinds::TEXT), touch(0, 8, Kinds::HEAP | Kinds::TEXT), touch(8, 8, Kinds::HEAP), touch(8, 8, Kinds::SMALL)];
        let d = from_uses(&seen, &[], None, &types());
        assert!(d.source.contains("    char *text_0;\n    QWORD field_8;\n"), "{}", d.source);
        assert_eq!(d.unsure, ["How large it is as a whole is unknown"]);
    }

    #[test]
    fn odd_offsets_and_taken_names_are_no_trouble() {
        let known = Types { libs: vec![Arc::new(parse::c("Yours", "struct Object { int a; };", 8, &types()).unwrap()), win32::lib(8)] };
        let d = from_uses(&[], &[touch(1, 4, 0), touch(5, 8, FLOAT), touch(0x40, 4, 0)], Some(0x13), &known);
        assert!(d.source.contains("typedef struct Object2 {"), "{}", d.source);
        assert_eq!(size(&d.source), 0x13);
        assert_eq!(d.unsure, ["+40 is used too, although the block ends at 13. Perhaps some are larger"]);
        let lib = parse::c("Yours", &d.source, 8, &known).unwrap();
        let all = Types { libs: vec![Arc::new(lib), win32::lib(8)] };
        assert_eq!(read::place(&all, &Type::Named("Object2".into()), 0, 5).unwrap().path, "field_5");
    }
}
