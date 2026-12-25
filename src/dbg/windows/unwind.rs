//! Call stacks: exact on x64 through the unwind tables in the program's own memory, worked out
//! from the code itself on x86 and in generated code.
use super::{
    cpu::{BP, Cpu, SP},
    memory::Remote,
};
use crate::dbg::{Frame, Memory, Module};
use iced_x86::{Decoder, DecoderOptions, FlowControl, Instruction, Mnemonic, OpKind, Register};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    rc::Rc,
};
use windows_sys::Win32::System::Memory::*;

const MAX_FRAMES: usize = 512;
/// Instructions looked at for one stack, so that hostile code cannot hold us up.
const BUDGET: usize = 60_000;
/// Registers that an x64 function hands back as it found them: rbx, rsp, rbp, rsi, rdi, r12 to r15.
const KEPT: u16 = 0xF0F8;
/// And an x86 one: ebx, esp, ebp, esi, edi.
const SAVED32: u16 = 0xF8;

/// `RUNTIME_FUNCTION`: begin, end and unwind info, relative to the module.
type Function = [u32; 3];

#[derive(Default)]
pub struct Unwinder {
    tables: HashMap<u64, Rc<Vec<Function>>>,
    /// Bytes of arguments that a 32-bit function removes, by its address.
    pops: HashMap<u64, u64>,
}

struct Walk<'a> {
    remote: &'a Remote,
    modules: &'a [Module],
    pages: RefCell<HashMap<u64, Option<Box<[u8; 0x1000]>>>>,
    budget: Cell<usize>,
    size: u64,
}

struct State {
    ip: u64,
    gpr: [u64; 16],
    /// One bit for each of `gpr` that is what it was, not a guess.
    sure: u16,
}

impl Unwinder {
    /// Modules have come or gone.
    pub fn forget(&mut self) {
        self.tables.clear();
        self.pops.clear();
    }

    /// The innermost frame is always there; the rest as far as the stack makes sense.
    pub fn walk(&mut self, remote: &Remote, modules: &[Module], cpu: &Cpu) -> Vec<Frame> {
        let size = cpu.arch().ptr_size() as u64;
        let w = Walk { remote, modules, pages: Default::default(), budget: Cell::new(BUDGET), size };
        let mut s = State { ip: cpu.ip(), gpr: std::array::from_fn(|i| if size == 8 || i < 8 { cpu.gpr(i) } else { 0 }), sure: if size == 8 { u16::MAX } else { 0xFF } };
        let mut out: Vec<Frame> = vec![];
        // Whether `ip` is where the frame really is, not where a call will come back to.
        let mut exact = true;
        while out.len() < MAX_FRAMES {
            let (ip, sp, regs, sure) = (s.ip, s.gpr[SP], s.gpr, s.sure);
            let interrupted = if size == 8 { self.step64(&w, &mut s, exact) } else { self.step_by_code(&w, &mut s, exact).then_some(false) };
            // Unless Windows switched stacks for an exception, callers are always further up.
            let sane = s.ip != 0 && w.executable(s.ip) && (interrupted == Some(true) && s.gpr[SP] != sp || s.gpr[SP] > sp);
            let ret = if interrupted.is_some() && sane { s.ip } else { 0 };
            out.push(Frame { ip, sp, ret, regs, sure });
            if ret == 0 {
                break;
            }
            exact = interrupted == Some(true);
        }
        if let Some(l) = out.last_mut() {
            l.ret = 0;
        }
        out
    }

    fn table(&mut self, w: &Walk, m: &Module) -> Rc<Vec<Function>> {
        self.tables
            .entry(m.base)
            .or_insert_with(|| {
                let read = || {
                    let pe = m.base + w.remote.u32(m.base + 0x3C)? as u64;
                    if w.remote.u16(pe + 24)? != 0x20B {
                        return None;
                    }
                    let (rva, len) = (w.remote.u32(pe + 24 + 112 + 24)? as u64, w.remote.u32(pe + 24 + 112 + 28)? as u64);
                    let mut b = vec![0; len.min(m.size).min(64 << 20) as usize / 12 * 12];
                    let n = w.remote.read(m.base + rva, &mut b);
                    let field = |c: &[u8], i: usize| u32::from_le_bytes(c[i..i + 4].try_into().unwrap());
                    Some(b[..n].chunks_exact(12).map(|c| [field(c, 0), field(c, 4), field(c, 8)]).take_while(|f| f[0] != 0).collect())
                };
                Rc::new(read().unwrap_or_default())
            })
            .clone()
    }

    /// Undo one x64 function. `Some(true)` if the caller was interrupted rather than made a call.
    fn step64(&mut self, w: &Walk, s: &mut State, exact: bool) -> Option<bool> {
        let Some(m) = w.module(s.ip) else {
            // Generated code, or a jump into nowhere.
            return self.step_by_code(w, s, exact).then_some(false);
        };
        let table = self.table(w, m);
        let rva = (s.ip - m.base) as u32;
        // A call can be the last instruction of its function.
        let at = if exact { rva } else { rva.wrapping_sub(1) };
        let i = table.partition_point(|f| f[0] <= at).checked_sub(1).filter(|&i| at < table[i][1]);
        let Some(mut f) = i.map(|i| table[i]) else {
            // Functions that touch neither the stack nor saved registers have no entry. This one made
            // a call, so it is none of those.
            s.sure &= if exact { KEPT } else { 1 << SP };
            return w.ret(s).then_some(false);
        };
        s.sure &= KEPT;
        let begin = f[0];
        if exact && w.epilogue(s, m.base + begin as u64, m.base + f[1] as u64) {
            return Some(false);
        }
        let mut offset = Some(rva - begin);
        for _ in 0..32 {
            let mut info = m.base + (f[2] & !1) as u64;
            if f[2] & 1 != 0 {
                let e: [u8; 12] = w.array(info)?;
                f = std::array::from_fn(|i| u32::from_le_bytes(e[i * 4..i * 4 + 4].try_into().unwrap()));
                info = m.base + (f[2] & !1) as u64;
            }
            let head: [u8; 4] = w.array(info)?;
            let (version, flags, count, pointer, scaled) = (head[0] & 7, head[0] >> 3, head[2] as usize, (head[3] & 15) as usize, (head[3] >> 4) as u64 * 16);
            let mut raw = vec![0u8; count * 2];
            w.read(info + 4, &mut raw).then_some(())?;
            let slot = |i: usize| raw.get(i * 2..i * 2 + 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]) as u64);
            let done = |at: u8| offset.is_none_or(|o| at as u32 <= o);
            // Where the function's fixed frame begins, which saved registers are relative to.
            let set = pointer != 0 && {
                let mut i = 0;
                let mut found = false;
                while i < count {
                    let (at, op) = (raw[i * 2], raw[i * 2 + 1]);
                    found |= op & 15 == 3 && done(at);
                    i += slots(op, version);
                }
                found
            };
            let frame = if set { s.gpr[pointer].wrapping_sub(scaled) } else { s.gpr[SP] };
            let mut i = 0;
            while i < count {
                let (at, op) = (raw[i * 2], raw[i * 2 + 1]);
                let (kind, arg) = (op & 15, (op >> 4) as usize);
                if done(at) {
                    match kind {
                        0 => {
                            s.gpr[arg] = w.pointer(s.gpr[SP])?;
                            s.gpr[SP] = s.gpr[SP].wrapping_add(8);
                        }
                        1 if arg == 0 => s.gpr[SP] = s.gpr[SP].wrapping_add(slot(i + 1) * 8),
                        1 => s.gpr[SP] = s.gpr[SP].wrapping_add(slot(i + 1) | slot(i + 2) << 16),
                        2 => s.gpr[SP] = s.gpr[SP].wrapping_add(arg as u64 * 8 + 8),
                        3 => s.gpr[SP] = s.gpr[pointer].wrapping_sub(scaled),
                        4 => s.gpr[arg] = w.pointer(frame.wrapping_add(slot(i + 1) * 8))?,
                        5 => s.gpr[arg] = w.pointer(frame.wrapping_add(slot(i + 1) | slot(i + 2) << 16))?,
                        10 => {
                            let sp = s.gpr[SP].wrapping_add(arg as u64 * 8);
                            s.ip = w.pointer(sp)?;
                            s.gpr[SP] = w.pointer(sp.wrapping_add(24))?;
                            return Some(true);
                        }
                        _ => {}
                    }
                }
                i += slots(op, version);
            }
            if flags & 4 == 0 {
                return w.ret(s).then_some(false);
            }
            let parent: [u8; 12] = w.array(info + 4 + (count as u64).div_ceil(2) * 4)?;
            f = std::array::from_fn(|i| u32::from_le_bytes(parent[i * 4..i * 4 + 4].try_into().unwrap()));
            offset = None;
        }
        None
    }

    /// Undo one function by following its code to the `ret`, or else by its frame pointer, or
    /// else by looking for a return address on the stack.
    fn step_by_code(&mut self, w: &Walk, s: &mut State, exact: bool) -> bool {
        let (sp, bp) = (s.gpr[SP], s.gpr[BP]);
        if !w.executable(s.ip) {
            // Called a bad pointer: the return address is on top, and nothing ran since.
            s.sure &= if w.size == 8 { KEPT } else { SAVED32 };
            return w.returns(sp) && w.ret(s);
        }
        // Other registers may have been put away anywhere.
        let was = std::mem::replace(&mut s.sure, 1 << SP);
        if let Some((slot, bp, pops)) = self.follow(w, s) {
            s.gpr[SP] = slot;
            s.gpr[BP] = bp.unwrap_or(0);
            s.sure |= if bp.is_some() { was & 1 << BP } else { 0 };
            return w.ret(s) && {
                s.gpr[SP] += pops;
                true
            };
        }
        if bp >= sp && w.returns(bp.wrapping_add(w.size)) {
            s.gpr[BP] = w.pointer(bp).unwrap_or(0);
            s.sure |= was & 1 << BP;
            s.gpr[SP] = bp + w.size;
            return w.ret(s);
        }
        let near = if exact { 256 } else { 64 };
        for slot in (0..near).map(|i| sp.wrapping_add(i * w.size)) {
            if w.returns(slot) {
                s.gpr[SP] = slot;
                return w.ret(s);
            }
        }
        false
    }

    /// Where the return address is, the caller's frame pointer, and what `ret` removes on top.
    fn follow(&mut self, w: &Walk, s: &State) -> Option<(u64, Option<u64>, u64)> {
        // The last part is what frame pointers the code itself would save, and where.
        let mut paths = vec![(s.ip, Some(s.gpr[SP]), Some(s.gpr[BP]), vec![])];
        let saved = |stack: &[(u64, Option<u64>)], at: u64| stack.iter().rev().find(|e| e.0 == at).map_or_else(|| w.pointer(at), |e| e.1);
        let mut seen = HashSet::new();
        let sp_name = |r: Register| r.full_register() == Register::RSP;
        let bp_name = |r: Register| r.full_register() == Register::RBP;
        let mut left = 3000;
        while let Some((mut ip, mut sp, mut bp, mut stack)) = paths.pop() {
            while left > 0 && seen.insert(ip) {
                left -= 1;
                let Some(i) = w.decode(ip) else { break };
                ip = i.next_ip();
                let moved = |v: Option<u64>, by: i64| v.map(|v| v.wrapping_add(by as u64));
                let first = if i.op_count() > 0 && i.op0_kind() == OpKind::Register { i.op0_register() } else { Register::None };
                match i.flow_control() {
                    FlowControl::Return => {
                        if let Some(slot) = sp.filter(|v| w.returns(*v)) {
                            let pops = if i.op_count() == 1 { i.immediate16() as u64 } else { 0 };
                            return Some((slot, bp, pops));
                        }
                        break;
                    }
                    FlowControl::UnconditionalBranch => ip = i.near_branch_target(),
                    FlowControl::IndirectBranch => {
                        // A call in tail position, unless it is a jump table.
                        let table = i.op0_kind() == OpKind::Memory && i.memory_index() != Register::None;
                        if let Some(slot) = sp.filter(|v| !table && w.returns(*v)) {
                            let pops = if w.size == 4 { self.pops(w, &i) } else { 0 };
                            return Some((slot, bp, pops));
                        }
                        break;
                    }
                    FlowControl::ConditionalBranch if paths.len() < 200 => paths.push((i.near_branch_target(), sp, bp, stack.clone())),
                    FlowControl::Call | FlowControl::IndirectCall => {
                        if w.size == 4 {
                            sp = moved(sp, self.pops(w, &i) as i64);
                        }
                    }
                    FlowControl::Interrupt | FlowControl::Exception => break,
                    _ => match i.mnemonic() {
                        Mnemonic::Leave => {
                            sp = moved(bp, w.size as i64);
                            bp = bp.and_then(|b| saved(&stack, b));
                        }
                        Mnemonic::Pop if bp_name(first) => {
                            bp = sp.and_then(|v| saved(&stack, v));
                            sp = moved(sp, w.size as i64);
                        }
                        Mnemonic::Mov if sp_name(first) => sp = bp.filter(|_| bp_name(i.op1_register())),
                        Mnemonic::Mov if bp_name(first) => bp = sp.filter(|_| sp_name(i.op1_register())),
                        Mnemonic::Lea if sp_name(first) || bp_name(first) => {
                            let base = i.memory_base();
                            let from = if sp_name(base) { sp } else if bp_name(base) { bp } else { None };
                            let v = moved(from.filter(|_| i.memory_index() == Register::None), i.memory_displacement64() as i64);
                            let v = v.map(|v| if w.size == 4 { v & 0xFFFF_FFFF } else { v });
                            if sp_name(first) { sp = v } else { bp = v }
                        }
                        Mnemonic::Add | Mnemonic::Sub if sp_name(first) => {
                            let by = matches!(i.op1_kind(), OpKind::Immediate8to32 | OpKind::Immediate8to64 | OpKind::Immediate32 | OpKind::Immediate32to64)
                                .then(|| if w.size == 4 { i.immediate(1) as i32 as i64 } else { i.immediate(1) as i64 });
                            sp = by.and_then(|by| moved(sp, if i.mnemonic() == Mnemonic::Add { by } else { -by }));
                        }
                        Mnemonic::Cmp | Mnemonic::Test => {}
                        Mnemonic::Push => {
                            sp = moved(sp, i.stack_pointer_increment() as i64);
                            if let Some(at) = sp.filter(|_| stack.len() < 64) {
                                stack.push((at, bp.filter(|_| bp_name(first))));
                            }
                        }
                        _ => {
                            sp = if sp_name(first) { None } else { moved(sp, i.stack_pointer_increment() as i64) };
                            if bp_name(first) {
                                bp = None;
                            }
                        }
                    },
                }
            }
        }
        None
    }

    /// Bytes of arguments that a call or jump to a 32-bit function removes from the stack.
    fn pops(&mut self, w: &Walk, call: &Instruction) -> u64 {
        let absolute = |i: &Instruction| (i.op0_kind() == OpKind::Memory && i.memory_base() == Register::None && i.memory_index() == Register::None).then(|| i.memory_displacement64());
        let goal = |i: &Instruction| if i.op0_kind() == OpKind::NearBranch32 { Some(i.near_branch_target()) } else { absolute(i).and_then(|a| w.pointer(a)) };
        let Some(start) = goal(call) else { return 0 };
        if let Some(n) = self.pops.get(&start) {
            return *n;
        }
        let mut paths = vec![start];
        let mut seen = HashSet::new();
        let mut found = 0;
        'all: while let Some(mut ip) = paths.pop() {
            while seen.len() < 1500 && seen.insert(ip) {
                let Some(i) = w.decode(ip) else { break };
                ip = i.next_ip();
                match i.flow_control() {
                    FlowControl::Return => {
                        found = if i.op_count() == 1 { i.immediate16() as u64 } else { 0 };
                        break 'all;
                    }
                    FlowControl::ConditionalBranch if paths.len() < 200 => paths.push(i.near_branch_target()),
                    FlowControl::UnconditionalBranch | FlowControl::IndirectBranch => match goal(&i) {
                        Some(t) => ip = t,
                        None => break,
                    },
                    FlowControl::Interrupt | FlowControl::Exception => break,
                    _ => {}
                }
            }
        }
        self.pops.insert(start, found);
        found
    }
}

/// How many 16-bit slots an unwind code takes.
fn slots(op: u8, version: u8) -> usize {
    match (op & 15, op >> 4) {
        (1, 0) => 2,
        (1, _) => 3,
        (4, _) => 2,
        (5, _) => 3,
        // Describes epilogues in version 2.
        (6, _) if version >= 2 => 1,
        (6, _) => 2,
        (7, _) => 3,
        (8, _) => 2,
        (9, _) => 3,
        _ => 1,
    }
}

impl Walk<'_> {
    fn module(&self, va: u64) -> Option<&Module> {
        self.modules.iter().find(|m| va >= m.base && va - m.base < m.size)
    }

    /// Reads go through a page cache that lives as long as the walk.
    fn read(&self, va: u64, out: &mut [u8]) -> bool {
        let mut pages = self.pages.borrow_mut();
        let mut done = 0;
        while done < out.len() {
            let Some(at) = va.checked_add(done as u64) else { return false };
            let page = pages.entry(at & !0xFFF).or_insert_with(|| {
                let mut b = Box::new([0; 0x1000]);
                (self.remote.read(at & !0xFFF, &mut b[..]) == 0x1000).then_some(b)
            });
            let Some(page) = page else { return false };
            let from = (at & 0xFFF) as usize;
            let n = (out.len() - done).min(0x1000 - from);
            out[done..done + n].copy_from_slice(&page[from..from + n]);
            done += n;
        }
        true
    }

    fn array<const N: usize>(&self, va: u64) -> Option<[u8; N]> {
        let mut b = [0; N];
        self.read(va, &mut b).then_some(b)
    }

    fn pointer(&self, va: u64) -> Option<u64> {
        if self.size == 8 { self.array(va).map(u64::from_le_bytes) } else { self.array(va).map(|b| u32::from_le_bytes(b) as u64) }
    }

    fn decode(&self, ip: u64) -> Option<Instruction> {
        self.budget.set(self.budget.get().checked_sub(1)?);
        let mut code = [0; 15];
        // The last instruction before unmapped memory may be shorter than the longest one.
        let page = 0x1000 - (ip & 0xFFF) as usize;
        let n = if self.read(ip, &mut code) { 15 } else { page.min(15) };
        if n < 15 && !self.read(ip, &mut code[..n]) {
            return None;
        }
        let i = Decoder::with_ip(self.size as u32 * 8, &code[..n], ip, DecoderOptions::NONE).decode();
        (!i.is_invalid()).then_some(i)
    }

    fn executable(&self, va: u64) -> bool {
        let m = self.remote.query(va);
        m.is_some_and(|m| m.State == MEM_COMMIT && m.Protect & (PAGE_EXECUTE | PAGE_EXECUTE_READ | PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY) != 0)
    }

    /// Whether `slot` holds an address right after a call.
    fn returns(&self, slot: u64) -> bool {
        let Some(to) = self.pointer(slot).filter(|t| *t > 0xFFFF) else { return false };
        let mut b = [0; 7];
        if !self.read(to - 7, &mut b) {
            return false;
        }
        // call rel32, or FF /2 with a register, or memory with every length of address.
        let indirect = |len: usize| b[7 - len] == 0xFF && b[8 - len] >> 3 & 7 == 2 && {
            let i = Decoder::with_ip(self.size as u32 * 8, &b[7 - len..], 0, DecoderOptions::NONE).decode();
            !i.is_invalid() && i.len() == len
        };
        (b[2] == 0xE8 || [2, 3, 4, 6, 7].into_iter().any(indirect)) && self.executable(to)
    }

    fn ret(&self, s: &mut State) -> bool {
        let Some(ip) = self.pointer(s.gpr[SP]) else { return false };
        s.ip = ip;
        s.gpr[SP] = s.gpr[SP].wrapping_add(self.size);
        true
    }

    /// x64 epilogues have a fixed form: if we are in one, finish it.
    fn epilogue(&self, s: &mut State, begin: u64, end: u64) -> bool {
        let mut gpr = s.gpr;
        let mut ip = s.ip;
        let number = |r: Register| r.is_gpr64().then(|| r.number());
        for n in 0..20 {
            let Some(i) = self.decode(ip) else { return false };
            ip = i.next_ip();
            let first = if i.op_count() > 0 && i.op0_kind() == OpKind::Register { i.op0_register() } else { Register::None };
            match i.mnemonic() {
                Mnemonic::Add if n == 0 && first == Register::RSP && i.op1_kind() != OpKind::Register && i.op1_kind() != OpKind::Memory => {
                    gpr[SP] = gpr[SP].wrapping_add(i.immediate(1));
                }
                Mnemonic::Lea if n == 0 && first == Register::RSP && i.memory_index() == Register::None => {
                    let Some(base) = number(i.memory_base()) else { return false };
                    gpr[SP] = gpr[base].wrapping_add(i.memory_displacement64());
                }
                Mnemonic::Pop => {
                    let (Some(r), Some(v)) = (number(first), self.pointer(gpr[SP])) else { return false };
                    gpr[SP] = gpr[SP].wrapping_add(8);
                    gpr[r] = v;
                }
                Mnemonic::Ret => {}
                Mnemonic::Jmp if i.is_jmp_short_or_near() && (begin..end).contains(&i.near_branch_target()) => return false,
                // Compilers mark jumps out of a function through a register with REX.W.
                Mnemonic::Jmp if i.op0_kind() == OpKind::Register && self.array::<1>(ip - i.len() as u64).is_none_or(|b| b[0] & 0xF8 != 0x48) => return false,
                Mnemonic::Jmp => {}
                _ => return false,
            }
            if matches!(i.mnemonic(), Mnemonic::Ret | Mnemonic::Jmp) {
                s.gpr = gpr;
                return self.ret(s);
            }
        }
        false
    }
}
