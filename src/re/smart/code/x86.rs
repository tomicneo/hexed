//! x86 and x64 semantics for the walk: only what the detectors need.
use super::{
    looping::{Micro, Src},
    trace::{Callee, Cc, Data, Ea, Env, Os, State, Step, Trace, Val, What},
};
use crate::re::{
    disasm::{Flow, bitness},
    image::Arch,
};
use iced_x86::{ConditionCode, Decoder, DecoderOptions, FlowControl, Instruction, Mnemonic as M, OpKind, Register};

pub fn decode(t: &mut Trace, env: &Env, code: &[u8]) {
    let mut d = Decoder::with_ip(bitness(env.arch), code, t.va, DecoderOptions::NONE);
    let mut i = Instruction::default();
    while d.can_decode() {
        let at = d.position();
        d.decode_out(&mut i);
        let (mut len, mut flow) = (i.len(), flow_of(&i));
        if i.is_invalid() && at + 15 > code.len() && !t.steps.is_empty() {
            // The window ends inside an instruction.
            break;
        }
        if i.is_invalid() {
            (len, flow) = (1, Flow::Invalid);
            let _ = d.set_position(at + 1);
            d.set_ip(t.va.wrapping_add(at as u64 + 1));
        }
        let near = matches!(i.op0_kind(), OpKind::NearBranch16 | OpKind::NearBranch32 | OpKind::NearBranch64);
        t.steps.push(Step { at: at as u32, len: len as u8, flow, to: if near { i.near_branch_target() } else { 0 }, writes: writes(&i) });
        t.x86.push(i);
    }
}

fn flow_of(i: &Instruction) -> Flow {
    match i.flow_control() {
        FlowControl::UnconditionalBranch | FlowControl::IndirectBranch => Flow::Jump,
        FlowControl::ConditionalBranch => Flow::Cond,
        FlowControl::Call | FlowControl::IndirectCall => Flow::Call,
        FlowControl::Return => Flow::Ret,
        // `int 29h` does not come back.
        FlowControl::Interrupt if i.mnemonic() == M::Int && i.immediate8() == 0x29 => Flow::Ret,
        FlowControl::Exception => Flow::Invalid,
        _ => Flow::Next,
    }
}

/// Instructions that compilers do not emit in ordinary code, but that data decodes to.
pub fn odd(i: &Instruction, user: bool) -> bool {
    let always = matches!(
        i.mnemonic(),
        M::Insb | M::Insd | M::Insw | M::Outsb | M::Outsd | M::Outsw | M::Arpl | M::Bound | M::Les | M::Lds | M::Aaa | M::Aad | M::Aam | M::Aas | M::Daa | M::Das | M::Into | M::Salc | M::Enter | M::Xlatb | M::Loopne
            | M::Loope | M::Retf | M::Cmc | M::Lahf | M::Sahf | M::Fcmove | M::Fisttp | M::Fbld | M::Fbstp | M::Ficom | M::Ficomp | M::Fiadd | M::Fisubr | M::Fidivr | M::Fldenv | M::Fnstenv | M::Std | M::Stc
    );
    let far = i.is_jmp_far() || i.is_call_far() || matches!(i.op0_kind(), OpKind::FarBranch16 | OpKind::FarBranch32);
    let segment = i.op_count() == 1 && i.op0_kind() == OpKind::Register && i.op0_register().is_segment_register();
    let privileged = matches!(i.mnemonic(), M::In | M::Out | M::Hlt | M::Cli | M::Sti | M::Iretd | M::Iret | M::Iretq);
    // A segment override that does nothing in flat memory.
    let useless = matches!(i.segment_prefix(), Register::ES | Register::SS | Register::CS | Register::DS) && has_mem(i);
    always || far || segment || useless || user && privileged
}

/// Index of the full general register, 0..16.
fn gpr(r: Register) -> Option<usize> {
    let f = r.full_register();
    f.is_gpr64().then(|| f.number())
}

fn vec(r: Register) -> Option<usize> {
    r.is_vector_register().then(|| r.number()).filter(|&n| n < 32)
}

fn is_high(r: Register) -> bool {
    matches!(r, Register::AH | Register::BH | Register::CH | Register::DH)
}

fn reg0(i: &Instruction) -> Option<Register> {
    (i.op_count() > 0 && i.op0_kind() == OpKind::Register).then(|| i.op0_register())
}

fn writes(i: &Instruction) -> u64 {
    let own = match i.mnemonic() {
        M::Cmp | M::Test | M::Push | M::Bt | M::Jmp | M::Call | M::Comiss | M::Ucomiss | M::Comisd | M::Ucomisd | M::Ptest => 0,
        _ => match reg0(i) {
            Some(r) => gpr(r).map_or(0, |n| 1 << n) | vec(r).map_or(0, |n| 1 << (n + 32)),
            None => 0,
        },
    };
    own | match i.mnemonic() {
        M::Call => 0xFFFF_0000_0000 | 0b1111_0000_0111,
        M::Mul | M::Div | M::Idiv | M::Rdtsc | M::Cdq | M::Cqo | M::Rdmsr | M::Xgetbv => 0b101,
        M::Imul if i.op_count() == 1 => 0b101,
        M::Cwde | M::Cdqe | M::Lahf => 1,
        M::Cpuid => 0b1111,
        M::Rdtscp => 0b111,
        M::Loop | M::Loope | M::Loopne => 0b10,
        M::Lodsb | M::Lodsd | M::Lodsq | M::Lodsw => 1 | 1 << 6,
        M::Stosb | M::Stosd | M::Stosq | M::Stosw => 1 << 7 | 0b10,
        M::Movsb | M::Movsw | M::Movsq => 1 << 7 | 1 << 6 | 0b10,
        M::Movsd if i.is_string_instruction() => 1 << 7 | 1 << 6 | 0b10,
        M::Scasb | M::Scasw | M::Scasd | M::Scasq | M::Cmpsb | M::Cmpsw | M::Cmpsq => 1 << 7 | 1 << 6 | 0b10,
        M::Cmpxchg => 1,
        M::Cmpxchg8b | M::Cmpxchg16b => 0b101,
        M::Xchg | M::Xadd if i.op_count() == 2 && i.op1_kind() == OpKind::Register => gpr(i.op1_register()).map_or(0, |n| 1 << n),
        M::Syscall => 1 | 1 << 1 | 1 << 11,
        _ => 0,
    }
}

fn has_mem(i: &Instruction) -> bool {
    (0..i.op_count()).any(|n| i.op_kind(n) == OpKind::Memory)
}

fn ea(i: &Instruction, s: &State, wide: bool) -> Ea {
    if !has_mem(i) {
        return Ea::None;
    }
    let m = |v: u64| if wide { v } else { v as u32 as u64 };
    let sx = |v: u64| if wide { v as i64 } else { v as u32 as i32 as i64 };
    let disp = i.memory_displacement64();
    if i.is_ip_rel_memory_operand() {
        return Ea::Fixed(disp);
    }
    let val = |r: Register| if r == Register::None { Some(Val::Const(0)) } else { gpr(r).map(|n| s.r[n]) };
    let (Some(b), Some(x)) = (val(i.memory_base()), val(i.memory_index())) else { return Ea::None };
    let scale = i.memory_index_scale() as u8;
    if matches!(i.memory_segment(), Register::FS | Register::GS) {
        return match (b.constant(), x) {
            (Some(b), Val::Const(0)) => Ea::Seg(b.wrapping_add(disp) as u32),
            _ => Ea::None,
        };
    }
    match (b, x) {
        (Val::Const(b), Val::Const(x)) => Ea::Fixed(m(b.wrapping_add(x.wrapping_mul(scale as u64)).wrapping_add(disp))),
        (Val::Stack(b), Val::Const(x)) => Ea::Stack(b.wrapping_add(sx(x)).wrapping_add(sx(disp))),
        (Val::Const(b), index) => Ea::Table { at: m(b.wrapping_add(disp)), scale, index },
        (index, Val::Const(x)) if x != 0 && scale == 1 => Ea::Table { at: m(x.wrapping_add(disp)), scale, index },
        // `[eax + 401000h]` indexes a byte table; no structure is that large.
        (index, Val::Const(0)) if !wide && (0x1_0000..0x8000_0000).contains(&(disp as u32)) => Ea::Table { at: m(disp), scale: 1, index },
        (v, Val::Const(x)) => Ea::Rel(v, sx(x.wrapping_mul(scale as u64)).wrapping_add(sx(disp))),
        _ => Ea::None,
    }
}

fn is_imm(k: OpKind) -> bool {
    matches!(
        k,
        OpKind::Immediate8
            | OpKind::Immediate16
            | OpKind::Immediate32
            | OpKind::Immediate64
            | OpKind::Immediate8to16
            | OpKind::Immediate8to32
            | OpKind::Immediate8to64
            | OpKind::Immediate32to64
    )
}

fn mask(v: u64, size: usize) -> u64 {
    if size >= 8 { v } else { v & ((1 << (size * 8)) - 1) }
}

/// Bytes the first operand occupies.
fn width(i: &Instruction, n: u32) -> usize {
    match i.op_kind(n) {
        OpKind::Register => i.op_register(n).size(),
        _ => i.memory_size().size(),
    }
}

fn cc(c: ConditionCode) -> Cc {
    use ConditionCode as C;
    match c {
        C::e => Cc::Eq,
        C::ne => Cc::Ne,
        C::a => Cc::Above,
        C::ae => Cc::AboveEq,
        C::b => Cc::Below,
        C::be => Cc::BelowEq,
        C::l => Cc::Less,
        C::le => Cc::LessEq,
        C::g => Cc::Greater,
        C::ge => Cc::GreaterEq,
        C::s => Cc::Neg,
        C::ns => Cc::Pos,
        _ => Cc::Other,
    }
}

pub fn step(t: &mut Trace, s: &mut State, k: u32, env: &Env) {
    let i = t.x86[k as usize];
    if i.is_invalid() {
        return;
    }
    let wide = env.arch == Arch::X64;
    let ptr = env.arch.ptr_size();
    table_base(t, s, k, &i, env);
    let e = ea(&i, s, wide);
    if !matches!(i.mnemonic(), M::Nop | M::Endbr64 | M::Endbr32) {
        t.touch(k, env, e, i.op0_kind() == OpKind::Memory && i.mnemonic() == M::Mov);
    }
    let kind = |n: u32| if n < i.op_count() { Some(i.op_kind(n)) } else { None };
    // Value of an operand that is read.
    let get = |t: &mut Trace, s: &State, n: u32| -> Val {
        match kind(n) {
            Some(OpKind::Register) => {
                let r = i.op_register(n);
                match gpr(r) {
                    Some(g) if is_high(r) => match s.r[g] {
                        Val::Const(c) => Val::Const(c >> 8 & 0xFF),
                        _ => t.any(),
                    },
                    Some(g) => match s.r[g] {
                        Val::Const(c) => Val::Const(mask(c, r.size())),
                        v => v,
                    },
                    None => t.any(),
                }
            }
            Some(OpKind::Memory) => t.load(env, e, i.memory_size().size(), i.memory_size().is_signed()),
            Some(o) if is_imm(o) => Val::Const(mask(i.immediate(n), if n == 0 { ptr } else { width(&i, 0).clamp(1, 8) })),
            _ => t.any(),
        }
    };
    // Write a register or the stack.
    let put = |t: &mut Trace, s: &mut State, v: Val, xored: bool| match kind(0) {
        Some(OpKind::Register) => {
            let r = i.op0_register();
            if let Some(g) = gpr(r) {
                let v = match (r.size(), v, s.r[g]) {
                    (4 | 8, v, _) => v,
                    (n, Val::Const(new), Val::Const(old)) if !is_high(r) => Val::Const(old & !mask(!0, n) | mask(new, n)),
                    // The low part is all that later byte stores will use.
                    (2, Val::Const(new), _) => Val::Const(new),
                    (1, Val::Const(new), _) if !is_high(r) => Val::Const(new),
                    (_, Val::Const(_), _) => t.any(),
                    (_, v, _) => v,
                };
                s.set(g, v, k);
                if xored {
                    s.mark_xored(g);
                }
            }
        }
        Some(OpKind::Memory) => t.store(e, i.memory_size().size(), k, Data::Val(v), xored),
        _ => {}
    };
    for n in 0..i.op_count() {
        if is_imm(i.op_kind(n)) && i.immediate(n) as u32 >= 0x10_0000 && !matches!(i.op_kind(n), OpKind::Immediate8to32 | OpKind::Immediate8to64) {
            t.emit(k, What::Imm(mask(i.immediate(n), width(&i, 0).max(4))));
        }
    }

    match i.mnemonic() {
        M::Mov | M::Movzx | M::Movsx | M::Movsxd => {
            let v = get(t, s, 1);
            let v = match (i.mnemonic(), v) {
                (M::Movsx | M::Movsxd, Val::Const(c)) => {
                    let n = 64 - 8 * width(&i, 1).clamp(1, 8) as u32;
                    Val::Const(mask(((c << n) as i64 >> n) as u64, width(&i, 0)))
                }
                (_, v) => v,
            };
            let x = kind(1) == Some(OpKind::Register) && gpr(i.op1_register()).is_some_and(|g| s.is_xored(g));
            put(t, s, v, x);
        }
        M::Lea => {
            let v = match e {
                Ea::Fixed(a) => Val::Const(a),
                Ea::Stack(a) => Val::Stack(a),
                Ea::Rel(v, 0) => v,
                Ea::Table { at, scale: 1, index } => State::sum(t, index, Val::Const(at), wide).unwrap_or_else(|| t.any()),
                _ => t.any(),
            };
            put(t, s, v, false);
        }
        M::Push => {
            let v = get(t, s, 0);
            if let Val::Stack(sp) = s.r[4] {
                s.r[4] = Val::Stack(sp - ptr as i64);
                t.store(Ea::Stack(sp - ptr as i64), ptr, k, Data::Val(v), false);
            }
            t.push_arg(v, k);
        }
        M::Pop => {
            let v = if let Val::Stack(sp) = s.r[4] {
                s.r[4] = Val::Stack(sp + ptr as i64);
                t.load(env, Ea::Stack(sp), ptr, false)
            } else {
                t.any()
            };
            put(t, s, v, false);
        }
        M::Leave => {
            if let Val::Stack(bp) = s.r[5] {
                s.r[4] = Val::Stack(bp + ptr as i64);
            }
            s.r[5] = t.any();
        }
        M::Add | M::Sub | M::And | M::Or | M::Xor | M::Shl | M::Shr | M::Ror | M::Rol | M::Inc | M::Dec | M::Not | M::Neg => {
            let same = i.op_count() == 2 && kind(0) == Some(OpKind::Register) && kind(1) == Some(OpKind::Register) && i.op0_register() == i.op1_register();
            let n = width(&i, 0).clamp(1, 8);
            let a = get(t, s, 0);
            let b = if i.op_count() > 1 { get(t, s, 1) } else { Val::Const(1) };
            let m = i.mnemonic();
            let bits = n as u32 * 8;
            if m == M::Shr && matches!((a, b), (Val::Cpu { leaf: 1, reg: 1 }, Val::Const(31))) || m == M::And && matches!((a, b), (Val::Cpu { leaf: 1, reg: 1 }, Val::Const(0x8000_0000))) {
                t.emit(k, What::Hypervisor);
            }
            let v = match (a, b) {
                _ if same && matches!(m, M::Xor | M::Sub) => Val::Const(0),
                (Val::Stack(_), Val::Const(_)) if m == M::And => a,
                (Val::Const(x), Val::Const(y)) => Val::Const(mask(
                    match m {
                        M::Add | M::Inc => x.wrapping_add(y),
                        M::Sub | M::Dec => x.wrapping_sub(y),
                        M::And => x & y,
                        M::Or => x | y,
                        M::Xor => x ^ y,
                        M::Shl => x.checked_shl(y as u32 & 63).unwrap_or(0),
                        M::Shr => x >> (y & 63),
                        M::Ror | M::Rol => {
                            let y = y as u32 % bits;
                            let y = if m == M::Ror { y } else { (bits - y) % bits };
                            if y == 0 { x } else { x >> y | x << (bits - y) }
                        }
                        M::Not => !x,
                        _ => x.wrapping_neg(),
                    },
                    n,
                )),
                (_, Val::Const(y)) if matches!(m, M::Sub | M::Dec) => State::sum(t, a, Val::Const(y.wrapping_neg()), wide).unwrap_or_else(|| t.any()),
                _ if matches!(m, M::Add | M::Inc) => State::sum(t, a, b, wide).unwrap_or_else(|| t.any()),
                // Testing a value with itself leaves it alone.
                _ if same && matches!(m, M::And | M::Or) => a,
                _ => t.any(),
            };
            put(t, s, v, m == M::Xor && !same && matches!(v, Val::Const(_)));
            match m {
                M::Sub => s.compare(k, false, a, b),
                M::And if same => s.compare(k, true, a, a),
                M::And => s.compare(k, true, a, b),
                M::Or if same => s.compare(k, true, a, a),
                M::Dec | M::Add | M::Inc | M::Or | M::Xor => s.compare(k, true, v, v),
                _ => s.clear_flags(),
            }
        }
        M::Cmp | M::Test => {
            let (a, b) = (get(t, s, 0), get(t, s, 1));
            if i.mnemonic() == M::Test && a == (Val::Cpu { leaf: 1, reg: 1 }) && b == Val::Const(0x8000_0000) {
                t.emit(k, What::Hypervisor);
            }
            s.compare(k, i.mnemonic() == M::Test, a, b);
        }
        M::Bt => {
            if get(t, s, 0) == (Val::Cpu { leaf: 1, reg: 1 }) && get(t, s, 1) == Val::Const(31) {
                t.emit(k, What::Hypervisor);
            }
            s.clear_flags();
        }
        M::Cpuid => {
            let leaf = s.r[0].constant().map(|v| v as u32);
            t.emit(k, What::Cpuid(leaf));
            for (n, reg) in [(0, 0), (1, 1), (2, 2), (3, 3)] {
                let v = leaf.map_or_else(|| t.any(), |leaf| Val::Cpu { leaf, reg });
                s.set(n, v, k);
            }
        }
        M::Rdtsc | M::Rdtscp => {
            t.emit(k, What::Clock);
            clobber(t, s, &i, k);
        }
        M::Int | M::Int1 | M::Int3 => {
            let n = match i.mnemonic() {
                M::Int => i.immediate8(),
                M::Int1 => 1,
                _ => 3,
            };
            if n != 3 {
                t.emit(k, What::Interrupt(n, s.r[if n == 0x29 { 1 } else { 0 }]));
            }
            if n == 0x2E {
                clobber(t, s, &i, k);
            }
        }
        M::Syscall | M::Sysenter => {
            t.emit(k, What::Syscall(s.r[0].constant()));
            clobber(t, s, &i, k);
            s.set(0, Val::Ret(k), k);
        }
        M::Call => {
            let ret = if let Val::Stack(sp) = s.r[4] { Some(sp) } else { None };
            let (to, slot) = match (kind(0), e) {
                (Some(OpKind::Register), _) => match gpr(i.op0_register()).map(|g| s.r[g]) {
                    Some(Val::Slot(a)) => (Callee::Slot(a), 0),
                    Some(Val::Const(a)) => (Callee::Direct(a), 0),
                    Some(Val::Method { obj, disp }) => (Callee::Method { obj, disp }, 0),
                    _ => (Callee::Unknown, 0),
                },
                (Some(OpKind::Memory), Ea::Fixed(a)) => (Callee::Slot(a), a),
                (Some(OpKind::Memory), Ea::Rel(Val::Vtable(obj), d @ 0..0x2000)) => (Callee::Method { obj, disp: d as u32 }, 0),
                (Some(OpKind::Memory), _) => (Callee::Unknown, 0),
                _ => (Callee::Direct(t.steps[k as usize].to), 0),
            };
            if slot != 0 && env.guard_check.contains(&slot) {
                // Validates the target and returns; every register survives.
                return;
            }
            let guard = slot != 0 && env.guard_dispatch.contains(&slot) || matches!(to, Callee::Direct(a) if is_dispatch(env, a, 2));
            let to = match s.r[0] {
                _ if !guard => to,
                Val::Slot(a) => Callee::Slot(a),
                Val::Const(a) => Callee::Direct(a),
                Val::Method { obj, disp } => Callee::Method { obj, disp },
                _ => Callee::Unknown,
            };
            t.call(s, k, env, to, guard);
            if let Some(sp) = ret {
                s.r[4] = Val::Stack(sp);
            }
        }
        M::Jmp => {
            let v = match (kind(0), e) {
                (Some(OpKind::Register), _) => gpr(i.op0_register()).map(|g| s.r[g]),
                (Some(OpKind::Memory), Ea::Table { at, scale, index }) if scale as usize == ptr => {
                    let via = t.byte_map(index);
                    Some(Val::Dest(t.intern(super::trace::Table { at, size: ptr as u8, signed: false, shift: 0, base: 0, via })))
                }
                (Some(OpKind::Memory), Ea::Fixed(a)) => Some(Val::Slot(a)),
                _ => None,
            };
            match v {
                Some(Val::Dest(i)) => t.emit(k, What::Switch { table: t.table(i), cases: s.cases(k) }),
                Some(Val::Slot(a)) if env.guard_dispatch.contains(&a) => match s.r[0] {
                    Val::Slot(a) => t.emit(k, What::TailSlot(a)),
                    Val::Method { obj, disp } => t.emit(k, What::Call { to: Callee::Method { obj, disp }, guarded: true, args: [None; 6] }),
                    _ => {}
                },
                Some(Val::Slot(a)) => t.emit(k, What::TailSlot(a)),
                _ => {}
            }
        }
        M::Xchg => {
            let (a, b) = (get(t, s, 0), get(t, s, 1));
            put(t, s, b, false);
            if kind(1) == Some(OpKind::Register)
                && let Some(g) = gpr(i.op1_register())
            {
                s.set(g, a, k);
            }
        }
        _ if i.flow_control() == FlowControl::ConditionalBranch => s.branch(t, k, cc(i.condition_code())),
        _ => vector(t, s, &i, k, env, e),
    }
}

/// Compilers load the base of a jump table long before the jump, out of sight behind a join.
/// Restore it when this load feeds a computed jump; the table's entries prove or refute it later.
fn table_base(t: &Trace, s: &mut State, k: u32, i: &Instruction, env: &Env) {
    let scale = i.memory_index_scale();
    let loads = matches!(i.mnemonic(), M::Mov | M::Movsxd | M::Movzx) && i.op_count() == 2 && i.op1_kind() == OpKind::Memory && (scale == 4 || i.mnemonic() == M::Movzx);
    let Some(b) = gpr(i.memory_base()).filter(|b| loads && env.arch == Arch::X64 && i.memory_index() != Register::None && matches!(s.r[*b], Val::Any(_))) else { return };
    let next = k as usize + 1..(k as usize + 6).min(t.x86.len());
    if !t.x86[next].iter().any(|n| n.mnemonic() == M::Jmp && n.op0_kind() == OpKind::Register) {
        return;
    }
    let disp = i.memory_displacement64();
    let base = env.image.map_or(0, |m| m.base);
    if disp >= 0x1000 && env.os != Os::Other && env.offset(base.wrapping_add(disp)).is_some() {
        s.r[b] = Val::Const(base);
    } else if disp == 0 && s.hint[b] != 0 {
        s.r[b] = Val::Const(s.hint[b]);
    }
}

/// `call __guard_dispatch_icall` through a stub that is just `jmp rax`.
fn is_dispatch(env: &Env, va: u64, hops: u32) -> bool {
    if env.arch != Arch::X64 || env.os == Os::Other {
        return false;
    }
    let Some(off) = env.offset(va) else { return false };
    let b = env.snap.slice(off..off + 8);
    match &*b {
        [0xE9, a, b, c, d, ..] if hops > 0 => is_dispatch(env, (va + 5).wrapping_add(i32::from_le_bytes([*a, *b, *c, *d]) as u64), hops - 1),
        [0xFF, 0xE0, ..] => true,
        [0xFF, 0x25, a, b, c, d, ..] => env.guard_dispatch.contains(&(va + 6).wrapping_add(i32::from_le_bytes([*a, *b, *c, *d]) as u64)),
        _ => false,
    }
}

fn clobber(t: &mut Trace, s: &mut State, i: &Instruction, k: u32) {
    let w = writes(i);
    for r in 0..16 {
        if w >> r & 1 == 1 && !(r == 4 && matches!(s.r[4], Val::Stack(_))) {
            let v = t.any();
            s.set(r, v, k);
        }
    }
    for r in 0..32 {
        if w >> (r + 32) & 1 == 1 {
            s.set_vec(r, None);
        }
    }
}

fn vector(t: &mut Trace, s: &mut State, i: &Instruction, k: u32, env: &Env, e: Ea) {
    let get = |s: &State, t: &Trace, n: u32| -> Option<[u8; 32]> {
        match i.op_kind(n) {
            OpKind::Register => {
                let r = i.op_register(n);
                vec(r).and_then(|v| s.vec(v)).or_else(|| {
                    let mut b = [0; 32];
                    b[..8].copy_from_slice(&mask(s.r[gpr(r)?].constant()?, r.size()).to_le_bytes());
                    Some(b)
                })
            }
            OpKind::Memory => t.load_bytes(env, e, i.memory_size().size()),
            _ => None,
        }
    };
    let (v, xored) = match i.mnemonic() {
        M::Movups | M::Movaps | M::Movupd | M::Movapd | M::Movdqa | M::Movdqu | M::Lddqu | M::Movd | M::Movq | M::Vmovups | M::Vmovaps | M::Vmovupd | M::Vmovapd | M::Vmovdqa
        | M::Vmovdqu | M::Vmovd | M::Vmovq | M::Movsd | M::Movss | M::Vmovsd | M::Vmovss
            if i.op_count() == 2 && !i.is_string_instruction() =>
        {
            let from = if i.op1_kind() == OpKind::Register { vec(i.op1_register()).map(|v| v + 32).or_else(|| gpr(i.op1_register())) } else { None };
            (get(s, t, 1), from.is_some_and(|r| s.is_xored(r)))
        }
        M::Pxor | M::Xorps | M::Xorpd | M::Vpxor | M::Vxorps | M::Vxorpd => {
            let n = i.op_count();
            let (a, b) = (n - 2, n - 1);
            if i.op_kind(b) == OpKind::Register && i.op_kind(a) == OpKind::Register && i.op_register(a) == i.op_register(b) {
                (Some([0; 32]), false)
            } else {
                let v = get(s, t, a).zip(get(s, t, b)).map(|(a, b)| std::array::from_fn(|j| a[j] ^ b[j]));
                (v, v.is_some())
            }
        }
        _ => {
            if i.op_count() > 0 && i.op0_kind() == OpKind::Memory && !matches!(i.mnemonic(), M::Prefetchnta | M::Prefetcht0 | M::Prefetchw | M::Nop) {
                t.store(e, i.memory_size().size().max(1), k, Data::Unknown, false);
            }
            if i.op_count() > 0 && i.op0_kind() == OpKind::Memory || !matches!(i.mnemonic(), M::Bt | M::Nop) {
                s.clear_flags();
            }
            return clobber(t, s, i, k);
        }
    };
    match i.op0_kind() {
        OpKind::Register => match vec(i.op0_register()) {
            Some(r) => {
                s.set_vec(r, v);
                if xored {
                    s.mark_xored(r + 32);
                }
            }
            None => clobber(t, s, i, k),
        },
        OpKind::Memory => t.store(e, i.memory_size().size(), k, v.map_or(Data::Unknown, Data::Bytes), xored),
        _ => {}
    }
}

/// Register number for loop analysis: general 0..32, vector 32..64.
fn any_reg(r: Register) -> Option<u8> {
    gpr(r).or_else(|| vec(r).map(|v| v + 32)).map(|n| n as u8)
}

pub fn micro(i: &Instruction) -> Micro {
    let mem = || {
        let r = |r: Register| if r == Register::None { None } else { any_reg(r) };
        super::looping::Mem { base: r(i.memory_base()), index: r(i.memory_index()), disp: i.memory_displacement64() as i64, size: i.memory_size().size() as u8, scale: i.memory_index_scale() as u8 }
    };
    let n = i.op_count();
    let reg = |k: u32| if k < n && i.op_kind(k) == OpKind::Register { any_reg(i.op_register(k)) } else { None };
    let is_mem = |k: u32| k < n && i.op_kind(k) == OpKind::Memory;
    let src = |k: u32| if let Some(r) = reg(k) { Some(Src::Reg(r)) } else if k < n && is_imm(i.op_kind(k)) { Some(Src::Imm(i.immediate(k))) } else { None };
    use Micro::*;
    let m = match i.mnemonic() {
        M::Mov | M::Movzx | M::Movsx | M::Movsxd | M::Movups | M::Movaps | M::Movdqa | M::Movdqu | M::Lddqu | M::Movd | M::Movq | M::Vmovups | M::Vmovdqu | M::Vmovdqa | M::Vmovaps => {
            if is_mem(1) {
                reg(0).map(|dst| Load { dst, mem: mem() })
            } else if is_mem(0) {
                reg(1).map(|src| Store { src, mem: mem() })
            } else {
                reg(0).zip(reg(1)).map(|(dst, src)| Move { dst, src })
            }
        }
        M::Lodsb | M::Lodsd => Some(Load { dst: 0, mem: super::looping::Mem { base: Some(6), index: None, disp: 0, size: if i.mnemonic() == M::Lodsb { 1 } else { 4 }, scale: 1 } }),
        M::Stosb | M::Stosd => Some(Store { src: 0, mem: super::looping::Mem { base: Some(7), index: None, disp: 0, size: if i.mnemonic() == M::Stosb { 1 } else { 4 }, scale: 1 } }),
        M::Xor | M::Pxor | M::Xorps | M::Xorpd if n == 2 => {
            if is_mem(0) {
                src(1).map(|key| XorMem { mem: mem(), key })
            } else if is_mem(1) {
                reg(0).map(|dst| XorLoad { dst, a: dst, mem: mem() })
            } else if reg(0) == reg(1) {
                None
            } else {
                reg(0).zip(src(1)).map(|(dst, b)| Xor { dst, a: dst, b })
            }
        }
        M::Vpxor | M::Vxorps | M::Vxorpd if n == 3 => {
            if is_mem(2) {
                reg(0).zip(reg(1)).map(|(dst, a)| XorLoad { dst, a, mem: mem() })
            } else if reg(1) == reg(2) {
                None
            } else {
                reg(0).zip(reg(1)).zip(reg(2)).map(|((dst, a), b)| Xor { dst, a, b: Src::Reg(b) })
            }
        }
        M::Inc => reg(0).map(|reg| Bump { reg, by: 1 }),
        M::Dec => reg(0).map(|reg| Bump { reg, by: -1 }),
        M::Add | M::Sub if reg(0).is_some() && n == 2 && is_imm(i.op_kind(1)) => {
            let by = if width(i, 0) == 4 { i.immediate(1) as i32 as i64 } else { i.immediate(1) as i64 };
            reg(0).map(|reg| Bump { reg, by: if i.mnemonic() == M::Add { by } else { by.wrapping_neg() } })
        }
        M::Lea if i.memory_index() == Register::None && any_reg(i.memory_base()).is_some() && any_reg(i.memory_base()) == reg(0) => {
            reg(0).map(|reg| Bump { reg, by: i.memory_displacement64() as i64 })
        }
        M::Cmp => reg(0).zip(src(1)).map(|(a, b)| Compare { a, b }),
        M::And if reg(0).is_some() && n == 2 && is_imm(i.op_kind(1)) => reg(0).map(|reg| And { reg, mask: i.immediate(1) }),
        _ => None,
    };
    m.unwrap_or(Other)
}
