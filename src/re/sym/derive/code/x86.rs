//! The pass for x86 and x64.
use super::*;
use crate::re::sym::derive::{hash::clue, tables};
use iced_x86::{Decoder, DecoderOptions, FlowControl, Instruction, InstructionInfoFactory, InstructionInfoOptions, Mnemonic, OpAccess, OpKind, Register};

const RAX: usize = 0;
const RCX: usize = 1;
const RDX: usize = 2;
const RSP: usize = 4;

/// Number of the 64-bit register that `r` is part of.
fn index(r: Register) -> Option<usize> {
    r.is_gpr().then(|| r.full_register().number())
}

/// Whether `i` names its target directly.
fn near(i: &Instruction) -> bool {
    matches!(i.op0_kind(), OpKind::NearBranch16 | OpKind::NearBranch32 | OpKind::NearBranch64)
}

/// Registers a call may change. rsi and rdi survive only on Windows.
fn volatile(ctx: &Ctx, r: usize) -> bool {
    matches!(r, 0..=2) || (ctx.view.arch == Arch::X64 && (matches!(r, 8..=11) || (!ctx.view.pe && matches!(r, 6 | 7))))
}

pub fn batch(ctx: &Ctx, range: Range<u64>, b: &[u8], out: &mut Seen, calls: bool) {
    let bits = if ctx.view.arch == Arch::X64 { 64 } else { 32 };
    let mut dec = Decoder::with_ip(bits, b, range.start, DecoderOptions::NONE);
    let mut list: Vec<Instruction> = Vec::with_capacity(b.len() / 4);
    let mut start = ctx.starts.partition_point(|&s| s <= range.start);
    // Jump tables between functions, which are not code.
    let mut skip: Vec<Range<u64>> = vec![];
    let mut targets: Vec<u64> = vec![];
    let mut called: Vec<u64> = vec![];
    let mut i = Instruction::default();
    while dec.can_decode() {
        let ip = dec.ip();
        if let Some(r) = skip.iter().find(|r| r.contains(&ip)) {
            seek(&mut dec, &range, r.end);
            continue;
        }
        dec.decode_out(&mut i);
        while ctx.starts.get(start).is_some_and(|&s| s <= ip) {
            start += 1;
        }
        if let Some(&s) = ctx.starts.get(start).filter(|&&s| s < i.next_ip() && s < range.end) {
            seek(&mut dec, &range, s);
            continue;
        }
        if i.is_invalid() {
            seek(&mut dec, &range, ip + 1);
            continue;
        }
        list.push(i);
        match i.flow_control() {
            FlowControl::ConditionalBranch | FlowControl::UnconditionalBranch if near(&i) => targets.push(i.near_branch_target()),
            FlowControl::Call if near(&i) => called.push(i.near_branch_target()),
            FlowControl::IndirectBranch => {
                if let Some(t) = tables::switch(ctx, &list) {
                    let r = t.va..t.va + t.len() as u64;
                    if range.contains(&r.start) {
                        skip.push(r);
                    }
                    targets.extend(&t.targets);
                    out.tables.push(t);
                }
            }
            _ => {}
        }
    }
    out.far.extend(targets.iter().filter(|t| !range.contains(t)));
    targets.retain(|t| range.contains(t));
    targets.sort_unstable();
    called.sort_unstable();
    list.retain(|i| !skip.iter().any(|r| r.contains(&i.ip())));

    let ips: Vec<u64> = list.iter().map(|i| i.ip()).collect();
    let gap = |k: usize| list.get(k + 1).is_none_or(|n| n.ip() != list[k].next_ip());
    let ends = |k: usize| gap(k) || matches!(list[k].flow_control(), FlowControl::Return | FlowControl::UnconditionalBranch | FlowControl::IndirectBranch | FlowControl::Interrupt | FlowControl::Exception);
    let pads = |k: usize| matches!(list[k].mnemonic(), Mnemonic::Int3 | Mnemonic::Nop);
    let functions = split(ctx, &range, &ips, &called, ends, pads);

    let args: &[usize] = if bits == 32 {
        &[RCX, RDX]
    } else if ctx.view.pe {
        &[RCX, RDX, 8, 9]
    } else {
        &[7, 6, RDX, RCX, 8, 9]
    };
    let mut m = Walk { m: Machine::new(ctx, out, calls), info: InstructionInfoFactory::new(), args };
    for (k, &(from, sure)) in functions.iter().enumerate() {
        let to = functions.get(k + 1).map_or(list.len(), |f| f.0);
        m.function(&list[from..to], sure, &targets);
    }
}

fn seek(dec: &mut Decoder, range: &Range<u64>, ip: u64) {
    let at = (ip - range.start) as usize;
    if dec.set_position(at).is_err() {
        let _ = dec.set_position(dec.max_position());
    }
    dec.set_ip(ip);
}

struct Walk<'a, 'c> {
    m: Machine<'a, 'c>,
    info: InstructionInfoFactory,
    /// Registers that carry the first arguments.
    args: &'static [usize],
}

/// What a memory operand refers to.
enum Mem {
    At(u64),
    Slot(i32),
    Based(V, i64),
    /// Offset in the thread environment block.
    Thread(u64),
    Unknown,
}

impl Walk<'_, '_> {
    fn wide(&self) -> bool {
        self.m.ctx.view.arch == Arch::X64
    }

    /// Calls `f` for each general register that `i` writes.
    fn written(&mut self, i: &Instruction, mut f: impl FnMut(usize)) {
        use Mnemonic::*;
        match i.mnemonic() {
            Cmp | Test | Nop | Int3 | Movaps | Movups | Movdqa | Movdqu | Movss | Movsd | Prefetchnta => {
                // `movsd` is also a string instruction.
                if i.is_string_instruction() {
                    [1, 6, 7].into_iter().for_each(f);
                }
            }
            Mov | Lea | Movzx | Movsx | Movsxd | Add | Sub | And | Or | Xor | Inc | Dec | Shl | Shr | Sar | Not | Neg => {
                if i.op0_kind() == OpKind::Register
                    && let Some(r) = index(i.op0_register())
                {
                    f(r);
                }
            }
            _ if i.is_jcc_short_or_near() => {}
            _ => {
                for u in self.info.info_options(i, InstructionInfoOptions::NO_MEMORY_USAGE).used_registers() {
                    if matches!(u.access(), OpAccess::Write | OpAccess::CondWrite | OpAccess::ReadWrite | OpAccess::ReadCondWrite)
                        && let Some(r) = index(u.register())
                    {
                        f(r);
                    }
                }
            }
        }
    }

    fn function(&mut self, code: &[Instruction], sure: bool, targets: &[u64]) {
        let (Some(first), Some(last)) = (code.first(), code.last()) else { return };
        let (start, end) = (first.ip(), last.next_ip());
        let whole = span_starting(self.m.ctx.headers, start).is_none_or(|s| !s.piece);
        self.m.begin(start, end, sure, whole, self.args);
        let single = if whole { self.single(code, start..end) } else { 0 };
        let mut t = targets.partition_point(|&t| t < start);
        let mut next = start;
        let mut fresh = false;
        for i in code {
            while targets.get(t).is_some_and(|&t| t < i.ip()) {
                t += 1;
            }
            self.m.at = i.ip();
            if targets.get(t) == Some(&i.ip()) || i.ip() != next || fresh {
                self.m.forget();
            }
            next = i.next_ip();
            fresh = matches!(i.flow_control(), FlowControl::Return | FlowControl::UnconditionalBranch | FlowControl::IndirectBranch | FlowControl::Exception);
            self.step(i, start..end);
            if single != 0 && i.op_count() > 0 && i.op0_kind() == OpKind::Register {
                if let Some(r) = index(i.op0_register()).filter(|r| single >> r & 1 == 1)
                    && self.m.fixed[r].is_none()
                {
                    let v = self.m.regs[r];
                    let lasting = match v.val {
                        Val::Const(_) | Val::Arg(_) => true,
                        Val::Load(a) => self.m.ctx.known.contains_key(&a),
                        _ => false,
                    };
                    self.m.fixed[r] = lasting.then_some(v);
                }
            }
        }
        self.m.finish();
    }

    /// Preserved registers written once, not counting the epilogue that restores them, as bits.
    fn single(&mut self, code: &[Instruction], range: Range<u64>) -> u32 {
        let mut count = [0u8; 16];
        let mut epilogue = false;
        for i in code.iter().rev() {
            use Mnemonic::*;
            match i.flow_control() {
                FlowControl::Return => {
                    epilogue = true;
                    continue;
                }
                FlowControl::UnconditionalBranch | FlowControl::ConditionalBranch if near(i) => {
                    let t = i.near_branch_target();
                    let out = !range.contains(&t);
                    // Code split off into another place may change registers and come back.
                    if out && (i.is_jcc_short_or_near() || self.m.ctx.headers.span_at(t).is_some_and(|s| s.piece || s.start != t)) {
                        return 0;
                    }
                    epilogue = out;
                    continue;
                }
                FlowControl::IndirectBranch => {
                    epilogue = true;
                    continue;
                }
                _ => {}
            }
            let base = index(i.memory_base());
            let restores = i.mnemonic() == Pop || (i.mnemonic() == Mov && i.op0_kind() == OpKind::Register && i.op1_kind() == OpKind::Memory && matches!(base, Some(RSP | 5 | 11)));
            if epilogue && restores {
                continue;
            }
            epilogue &= matches!(i.mnemonic(), Leave | Movaps | Movups | Nop) || (matches!(i.mnemonic(), Add | Lea | Mov | Xor | Movzx) && i.op0_kind() == OpKind::Register && matches!(index(i.op0_register()), Some(RAX | RSP | 11)));
            self.written(i, |r| count[r] = count[r].saturating_add(1));
        }
        let mut bits = 0;
        for r in (0..16).filter(|&r| r != RSP && !volatile(self.m.ctx, r) && count[r] == 1) {
            bits |= 1 << r;
        }
        bits
    }

    fn mem(&self, i: &Instruction) -> Mem {
        if i.is_ip_rel_memory_operand() {
            return Mem::At(i.ip_rel_memory_address());
        }
        if i.memory_index() != Register::None {
            return Mem::Unknown;
        }
        let mask = if self.wide() { u64::MAX } else { u32::MAX as u64 };
        let disp = i.memory_displacement64();
        let base = match index(i.memory_base()) {
            None => V { val: Val::Const(0), since: i.ip() },
            Some(RSP) => return Mem::Slot(self.m.sp.wrapping_add(disp as i32)),
            Some(r) => self.m.regs[r],
        };
        let thread = if self.wide() { Register::GS } else { Register::FS };
        match base.val {
            Val::Const(c) if i.memory_segment() == thread && self.m.ctx.view.pe => Mem::Thread(c.wrapping_add(disp) & mask),
            Val::Const(c) if !matches!(i.memory_segment(), Register::FS | Register::GS) => Mem::At(c.wrapping_add(disp) & mask),
            Val::Stack(s) => Mem::Slot(s.wrapping_add(disp as i32)),
            _ => Mem::Based(base, if self.wide() { disp as i64 } else { disp as i32 as i64 }),
        }
    }

    fn read(&mut self, i: &Instruction) -> V {
        let p = self.m.ctx.view.ptr as u64;
        match self.mem(i) {
            Mem::At(a) => self.m.load(a),
            Mem::Slot(s) => self.m.slot(s),
            Mem::Thread(o) => {
                let (val, note) = match o / (p / 4).max(1) {
                    0x18 => (Val::Teb, "Thread environment block (TEB)"),
                    0x30 => (Val::Peb, "Process environment block (PEB)"),
                    _ => return V::default(),
                };
                self.m.out.notes.push((i.ip(), note));
                self.m.v(val)
            }
            Mem::Based(b, d) => {
                let (val, note) = match (b.val, (d as u64).wrapping_mul(4) / p) {
                    (Val::Teb, 0x30) => (Val::Peb, "Process environment block (PEB)"),
                    (Val::Peb, 0xC) => (Val::Ldr, "PEB.Ldr: the loader's list of modules"),
                    (Val::Ldr, 0xC..=0x1C) if p == 4 => (Val::Unknown, "Walks the list of loaded modules"),
                    (Val::Ldr, _) if p == 8 && matches!(d, 0x10 | 0x20 | 0x30) => (Val::Unknown, "Walks the list of loaded modules"),
                    _ => return V::default(),
                };
                self.m.out.notes.push((i.ip(), note));
                V { val, since: b.since }
            }
            Mem::Unknown => V::default(),
        }
    }

    /// Value of operand `k`, if it is all of a register, a constant or memory.
    fn operand(&mut self, i: &Instruction, k: u32) -> V {
        match i.op_kind(k) {
            OpKind::Register => {
                let r = i.op_register(k);
                match index(r) {
                    Some(RSP) => self.m.v(Val::Stack(self.m.sp)),
                    Some(n) if r.size() >= 4 => self.m.regs[n],
                    _ => V::default(),
                }
            }
            OpKind::Memory => self.read(i),
            OpKind::Immediate8 | OpKind::Immediate16 | OpKind::Immediate32 | OpKind::Immediate64 | OpKind::Immediate8to32 | OpKind::Immediate8to64 | OpKind::Immediate32to64 => {
                let v = i.immediate(k);
                self.m.v(Val::Const(if self.wide() { v } else { v as u32 as u64 }))
            }
            _ => V::default(),
        }
    }

    /// Put `v` in the register operand 0 names.
    fn set(&mut self, i: &Instruction, v: V) {
        let r = i.op0_register();
        let Some(n) = index(r) else { return };
        self.m.regs[n] = match (r.size(), v.val) {
            (8, _) => v,
            // Upper half cleared.
            (4, Val::Const(c)) => V { val: Val::Const(c as u32 as u64), ..v },
            (4, _) if !self.wide() || v.val == Val::Unknown => v,
            (4, Val::Load(_) | Val::Ret(..)) => v,
            _ => V::default(),
        };
    }

    fn unknown_stack(&mut self) {
        self.m.slots.clear();
        self.m.sp = 0;
        self.m.regs.iter_mut().filter(|r| matches!(r.val, Val::Stack(_))).for_each(|r| *r = V::default());
    }

    fn look_at_constants(&mut self, i: &Instruction) {
        use Mnemonic::*;
        let n = i.op_count();
        if n == 0 || near(i) {
            return;
        }
        let k = n - 1;
        let big = match i.op_kind(k) {
            OpKind::Immediate32 | OpKind::Immediate32to64 => true,
            OpKind::Immediate64 => i.immediate(k) <= u32::MAX as u64,
            OpKind::Immediate8 | OpKind::Immediate8to32 | OpKind::Immediate8to64 => false,
            _ => return,
        };
        let v = i.immediate(k) as u32;
        let op = match i.mnemonic() {
            Ror => "ror",
            Rol => "rol",
            Shl => "shl",
            Imul => "mul",
            Xor => "xor",
            Mov => "mov",
            And => "and",
            _ => "",
        };
        self.m.out.clues |= clue::of(op, v);
        // On x86 an address looks like any other constant.
        if big && matches!(i.mnemonic(), Push | Mov | Cmp) && self.m.ctx.view.part(v as u64).is_none_or(|_| self.m.ctx.view.image.is_none()) {
            self.m.constant(v);
        }
    }

    fn step(&mut self, i: &Instruction, range: Range<u64>) {
        use Mnemonic::*;
        let p = self.m.ctx.view.ptr as i32;
        self.look_at_constants(i);
        if i.is_ip_rel_memory_operand() {
            self.m.refers(i.ip_rel_memory_address());
        }
        let reg0 = i.op_count() > 0 && i.op0_kind() == OpKind::Register;
        let rsp0 = reg0 && index(i.op0_register()) == Some(RSP);
        match i.mnemonic() {
            Push => {
                let v = self.operand(i, 0);
                self.sees(v);
                self.m.sp = self.m.sp.wrapping_sub(p);
                let sp = self.m.sp;
                self.m.put(sp, p as u8, v);
            }
            Pop => {
                let v = self.m.slot(self.m.sp);
                self.m.sp = self.m.sp.wrapping_add(p);
                let sp = self.m.sp;
                self.m.slots.retain(|s| s.0 >= sp);
                if rsp0 {
                    self.unknown_stack();
                } else if reg0 {
                    self.set(i, v);
                }
            }
            Mov if rsp0 => self.unknown_stack(),
            Mov if reg0 => {
                let v = self.operand(i, 1);
                self.sees(v);
                self.set(i, v);
            }
            Mov => {
                let v = if i.op1_kind() == OpKind::Register && i.op1_register().size() < 4 { V::default() } else { self.operand(i, 1) };
                self.sees(v);
                let size = i.memory_size().size().min(8) as u8;
                match self.mem(i) {
                    Mem::Slot(s) => self.m.put(s, size, v),
                    Mem::At(a) if size as i32 == p => self.m.stored(Some(a), V::default(), 0, v),
                    Mem::Based(b, d) if size as i32 == p => self.m.stored(None, b, d, v),
                    _ => {}
                }
            }
            Lea if !rsp0 => {
                let v = match self.mem(i) {
                    Mem::At(a) => {
                        let since = index(i.memory_base()).filter(|_| !i.is_ip_rel_memory_operand()).map_or(i.ip(), |r| self.m.regs[r].since);
                        V { val: Val::Const(a), since }
                    }
                    Mem::Slot(s) => self.m.v(Val::Stack(s)),
                    _ => V::default(),
                };
                self.sees(v);
                self.set(i, v);
            }
            Add | Sub if rsp0 => match i.op1_kind() {
                OpKind::Register | OpKind::Memory => self.unknown_stack(),
                _ => {
                    let n = i.immediate(1) as i32;
                    self.m.sp = if i.mnemonic() == Add { self.m.sp.wrapping_add(n) } else { self.m.sp.wrapping_sub(n) };
                    let sp = self.m.sp;
                    self.m.slots.retain(|s| s.0 >= sp);
                }
            },
            Xor | Sub if reg0 && i.op1_kind() == OpKind::Register && i.op1_register() == i.op0_register() => {
                let v = self.m.v(Val::Const(0));
                self.set(i, v);
            }
            Add | Sub | Or | And | Inc | Dec if reg0 => {
                let a = self.operand(i, 0);
                let b = if i.op_count() > 1 { self.operand(i, 1) } else { self.m.v(Val::Const(1)) };
                let v = match (a.val, b.val) {
                    (Val::Const(x), Val::Const(y)) => {
                        let r = match i.mnemonic() {
                            Add | Inc => x.wrapping_add(y),
                            Sub | Dec => x.wrapping_sub(y),
                            Or => x | y,
                            _ => x & y,
                        };
                        V { val: Val::Const(r), since: a.since.min(b.since) }
                    }
                    (_, Val::Const(u64::MAX)) if i.mnemonic() == Or => b,
                    (_, Val::Const(0)) if i.mnemonic() == And => b,
                    _ => V::default(),
                };
                self.set(i, v);
            }
            Test if i.op1_kind() == OpKind::Immediate8 && i.immediate8() == 1 => {
                // `delete` or not: the hidden argument of a deleting destructor.
                let flag = if reg0 { index(i.op0_register()).is_some_and(|r| self.m.regs[r].val == Val::Arg(1)) } else { !self.wide() };
                self.m.f.tests_flag |= flag;
            }
            Cmp | Test | Nop | Int3 => {}
            _ => match i.flow_control() {
                FlowControl::Call | FlowControl::IndirectCall => self.calls(i, false),
                FlowControl::UnconditionalBranch if near(i) => {
                    if !range.contains(&i.near_branch_target()) {
                        self.calls(i, true);
                    }
                }
                FlowControl::IndirectBranch => self.calls(i, true),
                FlowControl::Return => {
                    let v = self.m.regs[RAX];
                    self.m.returned(v);
                }
                _ => {
                    let mut out = [0usize; 16];
                    let mut n = 0;
                    self.written(i, |r| {
                        out[n % 16] = r;
                        n += 1;
                    });
                    for &r in &out[..n.min(16)] {
                        if r == RSP {
                            self.unknown_stack();
                        } else {
                            self.m.regs[r] = V::default();
                        }
                    }
                }
            },
        }
    }

    fn sees(&mut self, v: V) {
        if let Val::Const(c) = v.val
            && c > 0xFFFF
        {
            self.m.refers(c);
        }
    }

    fn calls(&mut self, i: &Instruction, tail: bool) {
        let (mut to, mut api) = (None, None);
        if near(i) {
            let t = i.near_branch_target();
            if t == i.next_ip() && !tail {
                // `call` to the next instruction followed by `pop` reads the current address.
                self.m.sp = self.m.sp.wrapping_sub(self.m.ctx.view.ptr as i32);
                let v = self.m.v(Val::Const(t));
                let sp = self.m.sp;
                self.m.put(sp, self.m.ctx.view.ptr as u8, v);
                return;
            }
            to = Some(t);
            api = self.m.api(t);
        } else {
            match self.operand(i, 0).val {
                Val::Load(slot) => api = self.m.ctx.known.get(&slot).copied(),
                Val::Const(t) if self.m.ctx.view.image.is_some() && self.m.ctx.view.is_code(t) => {
                    to = Some(t);
                    api = self.m.api(t);
                }
                _ => {}
            }
        }
        let wide = self.wide();
        // A jump finds the stack as the caller left it, below a return address.
        let below = if tail { self.m.ctx.view.ptr as i32 } else { 0 };
        let hashed = if to.is_none() && api.is_none() {
            let h = if wide { self.m.regs[10] } else { self.m.slot(self.m.sp + below) };
            h.constant().and_then(|c| self.m.ctx.hashes.block(c as u32))
        } else {
            None
        };
        let skip = (hashed.is_some() && !wide) as i32;
        let sig = match (api, hashed) {
            (Some(a), _) => self.m.ctx.apis[a as usize].sig,
            (_, Some(n)) => api::sig(n),
            _ => None,
        };
        let regs = self.args;
        let arg = |m: &Machine, k: usize| -> V {
            if !wide {
                let k = sig.map_or(k, |s| if k < s.params.len() { s.slot(k) } else { k });
                m.slot(m.sp.wrapping_add(below + (skip + k as i32) * 4))
            } else if let Some(&r) = regs.get(k) {
                m.regs[r]
            } else {
                let shadow = if m.ctx.view.pe { 4 } else { 0 };
                m.slot(m.sp.wrapping_add(below + (shadow + (k - regs.len()) as i32) * 8))
            }
        };
        if let (Some(name), Some(s)) = (hashed, sig) {
            self.m.site(Callee::Hashed(name), s, arg);
        }
        let result = self.m.call(to, api, tail, arg);
        if tail {
            let v = V::default();
            self.m.returned(v);
            return;
        }
        for r in 0..16 {
            if volatile(self.m.ctx, r) {
                self.m.regs[r] = V::default();
            }
        }
        self.m.regs[RAX] = result;
        match sig {
            Some(s) if !wide => {
                let n = (skip + s.slot(s.params.len()) as i32) * 4;
                let sp = self.m.sp.wrapping_add(n);
                self.m.slots.retain(|x| x.0 >= sp);
                if !s.cdecl {
                    self.m.sp = sp;
                }
            }
            _ => self.m.slots.clear(),
        }
    }
}
