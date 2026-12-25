//! A single walk over one function that remembers what registers and stack slots hold.
//!
//! This is constant propagation along straight-line code, merged at joins. It is cheap
//! enough to run on every cursor move and records what the detectors ask about.
use crate::{
    core::buffer::Snapshot,
    re::{
        disasm::Flow,
        image::{Arch, Image},
    },
};

/// Where code runs decides what `gs:[60h]` means.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Os {
    Windows,
    WindowsKernel,
    Other,
}

pub struct Env<'a> {
    pub snap: &'a Snapshot,
    pub image: Option<&'a Image>,
    pub arch: Arch,
    pub os: Os,
    /// Pointer slots of the control flow guard helpers.
    pub guard_check: [u64; 2],
    pub guard_dispatch: [u64; 2],
}

impl Env<'_> {
    pub fn offset(&self, va: u64) -> Option<u64> {
        match self.image {
            Some(i) => i.va_to_offset(va),
            None => (va < self.snap.len()).then_some(va),
        }
    }

    pub fn u32_at(&self, off: u64) -> Option<u32> {
        let b = self.snap.slice(off..off.saturating_add(4));
        Some(u32::from_le_bytes(b.get(..4)?.try_into().ok()?))
    }

    pub fn u64_at(&self, off: u64) -> Option<u64> {
        let b = self.snap.slice(off..off.saturating_add(8));
        Some(u64::from_le_bytes(b.get(..8)?.try_into().ok()?))
    }

    /// Bytes at a fixed address that cannot change at run time.
    fn constant(&self, va: u64, n: usize) -> Option<[u8; 32]> {
        let off = self.offset(va)?;
        if self.image.is_some_and(|i| i.section_at(off).is_none_or(|s| s.write)) {
            return None;
        }
        let b = self.snap.slice(off..off + n as u64);
        let mut out = [0; 32];
        (b.len() == n && n <= 32).then(|| out[..n].copy_from_slice(&b))?;
        Some(out)
    }
}

/// A computed jump through a table: `target = base + (entry << shift)`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Table {
    pub at: u64,
    pub size: u8,
    pub signed: bool,
    pub shift: u8,
    pub base: u64,
    /// Byte map that turns the case number into an index for this table.
    pub via: Option<u64>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Val {
    /// Unknown, but distinguishable from other unknowns.
    Any(u32),
    Const(u64),
    /// Offset from the stack pointer on entry.
    Stack(i64),
    Teb,
    Peb,
    /// Returned by the call at this step.
    Ret(u32),
    /// Loaded from this fixed address.
    Slot(u64),
    /// First pointer of the object with this identity.
    Vtable(u32),
    Method {
        obj: u32,
        disp: u32,
    },
    Cpu {
        leaf: u32,
        reg: u8,
    },
    /// Loaded from a jump table, by index into `Trace::tables`.
    Entry(u32),
    /// Computed from such an entry.
    Dest(u32),
}

impl Val {
    pub fn constant(self) -> Option<u64> {
        if let Val::Const(c) = self { Some(c) } else { None }
    }
    pub fn ident(self) -> u32 {
        let mix = |tag: u32, v: u64| ((v ^ v >> 32) as u32).wrapping_mul(0x9E37_79B1) ^ tag << 29 | 1 << 31;
        match self {
            Val::Any(n) => n,
            Val::Ret(n) => mix(1, n as u64),
            Val::Slot(a) => mix(2, a),
            Val::Stack(a) => mix(3, a as u64),
            Val::Method { obj, disp } => mix(4, (obj as u64) << 32 | disp as u64),
            Val::Const(a) => mix(5, a),
            _ => 0,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cc {
    Eq,
    Ne,
    Above,
    AboveEq,
    Below,
    BelowEq,
    Less,
    LessEq,
    Greater,
    GreaterEq,
    Neg,
    Pos,
    Other,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Flags {
    pub step: u32,
    /// Bitwise test rather than comparison.
    pub test: bool,
    pub a: Val,
    pub b: Val,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Callee {
    Direct(u64),
    Slot(u64),
    Method { obj: u32, disp: u32 },
    Unknown,
}

#[derive(Clone, Debug)]
pub enum What {
    Call { to: Callee, guarded: bool, args: [Option<(Val, u32)>; 6] },
    /// Tail jump out through a pointer.
    TailSlot(u64),
    Branch { cc: Cc, on: Flags },
    /// With the step of the range check and the number of cases it allows.
    Switch { table: Table, cases: Option<(u32, u64)> },
    Peb { field: u32, write: bool },
    Teb { field: u32, write: bool },
    /// Offset into KUSER_SHARED_DATA.
    Shared(u32),
    Cpuid(Option<u32>),
    Hypervisor,
    Clock,
    Interrupt(u8, Val),
    Syscall(Option<u64>),
    Imm(u64),
    /// Address of data that the instruction mentions.
    Data(u64),
}

#[derive(Clone, Copy, Debug)]
pub struct Step {
    pub at: u32,
    pub len: u8,
    pub flow: Flow,
    pub to: u64,
    /// Registers changed: 0..32 general, 32..64 vector.
    pub writes: u64,
}

#[derive(Clone, Copy, Debug)]
pub enum Data {
    Val(Val),
    Bytes([u8; 32]),
    Unknown,
}

/// A store to the stack frame.
#[derive(Clone, Copy, Debug)]
pub struct Store {
    pub addr: i64,
    pub n: u8,
    pub step: u32,
    pub data: Data,
    /// The value came out of an XOR of two known values.
    pub xored: bool,
}

#[derive(Clone)]
pub struct State {
    pub r: [Val; 32],
    pub def: [u32; 32],
    /// Constants that a join made uncertain: good guesses if something else confirms them.
    pub(super) hint: [u64; 32],
    v: [Option<[u8; 32]>; 32],
    /// Registers and vectors whose known value is the result of an XOR.
    xored: u64,
    flags: Option<Flags>,
    bound: Option<(u32, u64)>,
}

pub struct Trace {
    pub va: u64,
    /// File offset of the first step.
    pub base: u64,
    pub steps: Vec<Step>,
    pub events: Vec<(u32, What)>,
    pub stores: Vec<Store>,
    /// Number of stores made before each call or jump.
    pub marks: Vec<usize>,
    /// State on entry to each loop, by step.
    pub heads: Vec<(u32, Box<State>)>,
    pub x86: Vec<iced_x86::Instruction>,
    pub words: Vec<u32>,
    pushes: Vec<(Val, u32)>,
    tables: Vec<Table>,
    fresh: u32,
}

/// Address of a memory operand.
#[derive(Clone, Copy, Debug)]
pub enum Ea {
    Fixed(u64),
    Stack(i64),
    Rel(Val, i64),
    Seg(u32),
    Table { at: u64, scale: u8, index: Val },
    None,
}

impl Trace {
    pub fn offset(&self, step: u32) -> u64 {
        self.base + self.steps[step as usize].at as u64
    }
    pub fn end(&self, step: u32) -> u64 {
        let s = &self.steps[step as usize];
        self.base + s.at as u64 + s.len as u64
    }
    pub fn va(&self, step: u32) -> u64 {
        self.va.wrapping_add(self.steps[step as usize].at as u64)
    }
    pub fn step_at(&self, offset: u64) -> Option<u32> {
        let at = u32::try_from(offset.checked_sub(self.base)?).ok()?;
        let i = self.steps.partition_point(|s| s.at + s.len as u32 <= at);
        (i < self.steps.len() && self.steps[i].at <= at).then_some(i as u32)
    }
    pub fn step_of_va(&self, va: u64) -> Option<u32> {
        let at = u32::try_from(va.checked_sub(self.va)?).ok()?;
        self.steps.binary_search_by_key(&at, |s| s.at).ok().map(|i| i as u32)
    }

    pub(super) fn any(&mut self) -> Val {
        self.fresh += 1;
        Val::Any(self.fresh)
    }
    pub(super) fn emit(&mut self, k: u32, w: What) {
        self.events.push((k, w));
    }

    /// Values stay small, so tables are kept aside. Equal tables share an index.
    pub(super) fn intern(&mut self, t: Table) -> u32 {
        let i = self.tables.iter().position(|x| *x == t).unwrap_or_else(|| {
            self.tables.push(t);
            self.tables.len() - 1
        });
        i as u32
    }
    pub(super) fn table(&self, i: u32) -> Table {
        self.tables[i as usize]
    }
    /// Table that supplied this byte-sized index, if any.
    pub(super) fn byte_map(&self, index: Val) -> Option<u64> {
        if let Val::Entry(i) = index { Some(self.table(i)).filter(|t| t.size == 1).map(|t| t.at) } else { None }
    }

    fn sp(env: &Env) -> usize {
        if env.arch == Arch::Arm64 { 31 } else { 4 }
    }

    pub fn empty(base: u64, va: u64) -> Trace {
        Trace { va, base, steps: vec![], events: vec![], stores: vec![], marks: vec![], heads: vec![], x86: vec![], words: vec![], pushes: vec![], tables: vec![], fresh: 0 }
    }

    pub fn run(env: &Env, base: u64, va: u64, code: &[u8]) -> Trace {
        let mut t = Self::empty(base, va);
        if env.arch == Arch::Arm64 { super::arm64::decode(&mut t, code) } else { super::x86::decode(&mut t, env, code) }
        let n = t.steps.len();
        // For each step: how far back the last loop edge into it comes from.
        let mut loops = vec![0u32; n];
        let mut joins = vec![false; n];
        for k in 0..n {
            let s = t.steps[k];
            if matches!(s.flow, Flow::Jump | Flow::Cond)
                && let Some(j) = t.step_of_va(s.to)
            {
                if j as usize <= k {
                    loops[j as usize] = k as u32;
                } else {
                    joins[j as usize] = true;
                }
            }
        }
        let mut s = State { r: [Val::Any(0); 32], def: [0; 32], hint: [0; 32], v: [None; 32], xored: 0, flags: None, bound: None };
        for r in &mut s.r {
            *r = t.any();
        }
        let sp = Self::sp(env);
        s.r[sp] = Val::Stack(0);
        if env.arch != Arch::Arm64 {
            // A frame pointer set up before the window begins gets a region of its own.
            s.r[5] = Val::Stack(1 << 32);
        } else {
            s.r[29] = Val::Stack(1 << 32);
            if env.os == Os::Windows {
                s.r[18] = Val::Teb;
            }
        }
        let mut saved: Vec<(u32, [Val; 32])> = vec![];
        let mut reachable = true;
        // Jump tables sit at the end of a function, inside its bounds. They are not code.
        let mut data = u64::MAX;
        for k in 0..n {
            if t.va(k as u32) >= data {
                break;
            }
            if joins[k] || !reachable {
                let had = reachable;
                let mut from = saved.iter().filter(|x| x.0 == k as u32);
                let mut hit = had;
                if !had && let Some(f) = from.next() {
                    s.r = f.1;
                    hit = true;
                }
                if hit {
                    for f in from {
                        for i in 0..32 {
                            if s.r[i] != f.1[i] {
                                s.doubt(i);
                                s.r[i] = if i == sp { f.1[i] } else { t.any() };
                            }
                        }
                    }
                } else {
                    // Reached some other way, such as a jump table: only the frame survives.
                    let frame = saved.last().map_or(s.r, |x| x.1);
                    for i in 0..32 {
                        let keep = matches!(frame[i], Val::Stack(_)) || i == 18 && env.arch == Arch::Arm64;
                        s.doubt(i);
                        s.r[i] = if keep { frame[i] } else { t.any() };
                    }
                }
                saved.retain(|x| x.0 != k as u32);
                s.v = [None; 32];
                s.xored = 0;
                s.flags = None;
                if !had {
                    s.bound = None;
                }
                t.pushes.clear();
            }
            if loops[k] != 0 {
                if t.heads.len() < 64 {
                    t.heads.push((k as u32, Box::new(s.clone())));
                }
                let body = &t.steps[k..=loops[k] as usize];
                let mask = if body.len() <= 512 { body.iter().fold(0, |m, s| m | s.writes) } else { !0 };
                for i in 0..32 {
                    if mask >> i & 1 == 1 && !matches!(s.r[i], Val::Stack(_)) {
                        s.doubt(i);
                        s.r[i] = t.any();
                    }
                    if mask >> (i + 32) & 1 == 1 {
                        s.v[i] = None;
                    }
                }
                s.flags = None;
            }
            if env.arch == Arch::Arm64 { super::arm64::step(&mut t, &mut s, k as u32, env) } else { super::x86::step(&mut t, &mut s, k as u32, env) }
            if let Some((_, What::Switch { table, .. })) = t.events.last()
                && table.at > t.va(k as u32)
            {
                data = data.min(table.at);
            }
            let st = t.steps[k];
            if matches!(st.flow, Flow::Jump | Flow::Cond)
                && let Some(j) = t.step_of_va(st.to)
                && j as usize > k
                && saved.len() < 256
            {
                saved.push((j, s.r));
            }
            if matches!(st.flow, Flow::Call | Flow::Jump | Flow::Ret) {
                t.marks.push(t.stores.len());
            }
            reachable = !matches!(st.flow, Flow::Jump | Flow::Ret | Flow::Invalid);
        }
        t.marks.push(t.stores.len());
        t
    }

    pub(super) fn push_arg(&mut self, v: Val, k: u32) {
        self.pushes.push((v, k));
    }

    /// Record a call and forget the registers it may change.
    pub(super) fn call(&mut self, s: &mut State, k: u32, env: &Env, to: Callee, guarded: bool) {
        let mut args = [None; 6];
        if env.arch == Arch::X86 {
            for (a, p) in args.iter_mut().zip(self.pushes.iter().rev()) {
                *a = Some(*p);
            }
        } else {
            let regs: &[usize] = match (env.arch, env.os) {
                (Arch::Arm64, _) => &[0, 1, 2, 3, 4, 5],
                (_, Os::Other) => &[7, 6, 2, 1, 8, 9],
                _ => &[1, 2, 8, 9],
            };
            for (a, &r) in args.iter_mut().zip(regs) {
                *a = Some((s.r[r], s.def[r]));
            }
            if env.arch == Arch::X64
                && env.os != Os::Other
                && let Val::Stack(sp) = s.r[4]
            {
                for (i, a) in args[4..].iter_mut().enumerate() {
                    let at = sp + 0x20 + 8 * i as i64;
                    let from = self.stores.len().saturating_sub(24);
                    *a = self.stores[from..].iter().rev().find(|w| w.addr == at).and_then(|w| if let Data::Val(v) = w.data { Some((v, w.step)) } else { None });
                }
            }
        }
        self.pushes.clear();
        self.emit(k, What::Call { to, guarded, args });
        let (ret, lost): (usize, u32) = match (env.arch, env.os) {
            (Arch::Arm64, _) => (0, 0x4003_FFFF),
            (Arch::X86, _) => (0, 0b0111),
            (_, Os::Other) => (0, 0b1111_1100_0111),
            _ => (0, 0b1111_0000_0111),
        };
        for i in 0..32 {
            if lost >> i & 1 == 1 {
                s.r[i] = self.any();
            }
        }
        s.r[ret] = Val::Ret(k);
        s.def[ret] = k;
        s.v = [None; 32];
        s.flags = None;
    }

    /// Note what a memory operand reveals, whether it is read or written.
    pub(super) fn touch(&mut self, k: u32, env: &Env, ea: Ea, write: bool) {
        let shared = |va: u64| match (env.os, va) {
            (Os::Other, _) => None,
            (_, 0x7FFE_0000..0x7FFE_1000) => Some(va as u32 & 0xFFF),
            (Os::WindowsKernel, 0xFFFF_F780_0000_0000..0xFFFF_F780_0000_1000 | 0xFFDF_0000..0xFFDF_1000) => Some(va as u32 & 0xFFF),
            _ => None,
        };
        match ea {
            Ea::Fixed(va) => match shared(va) {
                Some(o) => self.emit(k, What::Shared(o)),
                None => self.emit(k, What::Data(va)),
            },
            Ea::Seg(o) if env.os != Os::Other => self.emit(k, What::Teb { field: o, write }),
            Ea::Rel(Val::Teb, o @ 0..0x2000) => self.emit(k, What::Teb { field: o as u32, write }),
            Ea::Rel(Val::Peb, o @ 0..0x1000) => self.emit(k, What::Peb { field: o as u32, write }),
            _ => {}
        }
    }

    pub(super) fn load(&mut self, env: &Env, ea: Ea, size: usize, signed: bool) -> Val {
        let ptr = env.arch.ptr_size();
        let wide = ptr == 8;
        let teb = |o: u32| match (env.os, wide, o) {
            (Os::Windows, true, 0x30) | (Os::Windows, false, 0x18) => Some(Val::Teb),
            (Os::Windows, true, 0x60) | (Os::Windows, false, 0x30) => Some(Val::Peb),
            _ => None,
        };
        let known = match ea {
            Ea::Fixed(va) => Some(Val::Slot(va)),
            Ea::Stack(a) => self.read(a, size),
            Ea::Seg(o) if size == ptr => teb(o),
            Ea::Rel(Val::Teb, o @ 0..0x2000) if size == ptr => teb(o as u32),
            Ea::Rel(Val::Vtable(obj), d @ 0..0x2000) if size == ptr => Some(Val::Method { obj, disp: d as u32 }),
            Ea::Rel(v, 0) if size == ptr && v.ident() != 0 => Some(Val::Vtable(v.ident())),
            Ea::Table { at, scale, index } if scale as usize == size && size <= 4 => {
                let via = self.byte_map(index);
                Some(Val::Entry(self.intern(Table { at, size: size as u8, signed, shift: 0, base: 0, via })))
            }
            _ => None,
        };
        known.unwrap_or_else(|| self.any())
    }

    fn read(&self, addr: i64, n: usize) -> Option<Val> {
        let from = self.stores.len().saturating_sub(64);
        let w = self.stores[from..].iter().rev().find(|w| w.addr < addr + n as i64 && addr < w.addr + w.n as i64)?;
        match w.data {
            Data::Val(v) if w.addr == addr && w.n as usize >= n => Some(match v {
                Val::Const(c) if n < 8 => Val::Const(c & ((1 << (n * 8)) - 1)),
                v => v,
            }),
            _ => {
                let b = self.read_bytes(addr, n)?;
                Some(Val::Const(u64::from_le_bytes(b[..8].try_into().ok()?)))
            }
        }
    }

    fn read_bytes(&self, addr: i64, n: usize) -> Option<[u8; 32]> {
        let recent = &self.stores[self.stores.len().saturating_sub(64)..];
        let mut out = [0; 32];
        for (i, o) in out.iter_mut().enumerate().take(n) {
            let a = addr + i as i64;
            let w = recent.iter().rev().find(|w| (w.addr..w.addr + w.n as i64).contains(&a))?;
            *o = w.byte((a - w.addr) as usize)?;
        }
        Some(out)
    }

    pub(super) fn store(&mut self, ea: Ea, n: usize, step: u32, data: Data, xored: bool) {
        if let Ea::Stack(addr) = ea
            && self.stores.len() < 4096
        {
            self.stores.push(Store { addr, n: n.min(64) as u8, step, data, xored });
        }
    }

    pub(super) fn load_bytes(&self, env: &Env, ea: Ea, n: usize) -> Option<[u8; 32]> {
        match ea {
            Ea::Fixed(va) if n <= 32 => env.constant(va, n),
            Ea::Stack(a) if n <= 32 => self.read_bytes(a, n),
            _ => None,
        }
    }
}

impl Store {
    /// The `i`th byte written, if known without reading the file.
    pub fn byte(&self, i: usize) -> Option<u8> {
        match self.data {
            Data::Val(Val::Const(c)) if i < 8 => Some((c >> (i * 8)) as u8),
            Data::Val(Val::Const(_)) => Some(0),
            Data::Bytes(b) => b.get(i).copied(),
            _ => None,
        }
    }

    /// Resolve values that were copied from read-only data.
    pub fn resolve(mut self, env: &Env) -> Self {
        if let Data::Val(Val::Slot(va)) = self.data
            && let Some(b) = env.constant(va, self.n.min(32) as usize)
        {
            self.data = Data::Bytes(b);
        }
        self
    }
}

impl State {
    fn doubt(&mut self, r: usize) {
        if let Val::Const(c) = self.r[r] {
            self.hint[r] = c;
        }
    }
    pub(super) fn set(&mut self, r: usize, v: Val, k: u32) {
        self.r[r] = v;
        self.def[r] = k;
        self.xored &= !(1 << r);
    }
    pub(super) fn set_vec(&mut self, r: usize, v: Option<[u8; 32]>) {
        self.v[r] = v;
        self.xored &= !(1 << (r + 32));
    }
    pub(super) fn mark_xored(&mut self, r: usize) {
        self.xored |= 1 << r;
    }
    pub(super) fn is_xored(&self, r: usize) -> bool {
        self.xored >> r & 1 == 1
    }
    pub fn vec(&self, r: usize) -> Option<[u8; 32]> {
        self.v[r]
    }
    pub(super) fn compare(&mut self, step: u32, test: bool, a: Val, b: Val) {
        self.flags = Some(Flags { step, test, a, b });
    }
    pub(super) fn clear_flags(&mut self) {
        self.flags = None;
    }

    pub(super) fn branch(&mut self, t: &mut Trace, k: u32, cc: Cc) {
        let Some(on) = self.flags else { return };
        if !on.test
            && let Val::Const(n) = on.b
        {
            match cc {
                Cc::Above => self.bound = Some((k, n)),
                Cc::AboveEq if n > 0 => self.bound = Some((k, n - 1)),
                _ => {}
            }
        }
        if on.test && on.a == on.b && cc == Cc::Neg && matches!(on.a, Val::Cpu { leaf: 1, reg: 1 }) {
            t.emit(k, What::Hypervisor);
        }
        t.emit(k, What::Branch { cc, on });
    }

    /// Largest case number allowed by a recent range check.
    pub(super) fn cases(&self, k: u32) -> Option<(u32, u64)> {
        self.bound.filter(|b| k - b.0 <= 16).map(|b| (b.0, b.1.saturating_add(1)))
    }

    /// `a + b` where one side may be an address or a jump table entry.
    pub(super) fn sum(t: &mut Trace, a: Val, b: Val, wide: bool) -> Option<Val> {
        let m = |v: u64| if wide { v } else { v as u32 as u64 };
        Some(match (a, b) {
            (Val::Const(x), Val::Const(y)) => Val::Const(m(x.wrapping_add(y))),
            (Val::Stack(x), Val::Const(y)) | (Val::Const(y), Val::Stack(x)) => Val::Stack(x.wrapping_add(if wide { y as i64 } else { y as u32 as i32 as i64 })),
            (Val::Entry(i), Val::Const(base)) | (Val::Const(base), Val::Entry(i)) => Val::Dest(t.intern(Table { base, ..t.table(i) })),
            _ => return None,
        })
    }
}
