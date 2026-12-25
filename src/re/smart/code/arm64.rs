//! A64 semantics for the walk, decoded straight from the instruction words.
use super::{
    looping::{Mem, Micro, Src},
    trace::{Callee, Cc, Data, Ea, Env, State, Step, Trace, Val, What},
};
use crate::re::disasm::Flow;

fn sext(v: u32, bits: u32) -> i64 {
    (((v << (32 - bits)) as i32) >> (32 - bits)) as i64
}

/// Control flow of one word, and where it goes if that is fixed.
pub fn flow(w: u32, pc: u64) -> (Flow, u64) {
    let rel = |v: i64| pc.wrapping_add((v * 4) as u64);
    if w >> 26 == 0b000101 {
        (Flow::Jump, rel(sext(w, 26)))
    } else if w >> 26 == 0b100101 {
        (Flow::Call, rel(sext(w, 26)))
    } else if w & 0xFF00_0010 == 0x5400_0000 || w & 0x7E00_0000 == 0x3400_0000 {
        (Flow::Cond, rel(sext(w >> 5, 19)))
    } else if w & 0x7E00_0000 == 0x3600_0000 {
        (Flow::Cond, rel(sext(w >> 5, 14)))
    } else if w & 0xFE1F_0000 == 0xD61F_0000 {
        // br, blr, ret and their authenticated forms
        match w >> 21 & 3 {
            0 => (Flow::Jump, 0),
            1 => (Flow::Call, 0),
            _ => (Flow::Ret, 0),
        }
    } else if w & 0xFFE0_001F == 0xD420_0000 {
        (Flow::Ret, 0) // brk
    } else if w & 0xFFFF_0000 == 0 {
        (Flow::Invalid, 0) // udf
    } else {
        (Flow::Next, 0)
    }
}

pub fn decode(t: &mut Trace, code: &[u8]) {
    for (n, w) in code.chunks_exact(4).enumerate() {
        let w = u32::from_le_bytes([w[0], w[1], w[2], w[3]]);
        let (flow, to) = flow(w, t.va.wrapping_add(n as u64 * 4));
        t.steps.push(Step { at: n as u32 * 4, len: 4, flow, to, writes: writes(w) });
        t.words.push(w);
    }
}

fn is_branch(w: u32) -> bool {
    w >> 26 & 7 == 0b101
}

fn is_mem(w: u32) -> bool {
    w >> 27 & 1 == 1 && w >> 25 & 1 == 0
}

/// A decoded load or store.
struct Access {
    load: bool,
    signed: bool,
    vec: bool,
    size: usize,
    rt: usize,
    rt2: Option<usize>,
    rn: usize,
    index: Option<(usize, bool)>,
    off: i64,
    /// Base register changes by this much.
    back: i64,
}

fn access(w: u32) -> Option<Access> {
    let (rt, rn) = ((w & 31) as usize, (w >> 5 & 31) as usize);
    let vec = w >> 26 & 1 == 1;
    let base = Access { load: false, signed: false, vec, size: 0, rt, rt2: None, rn, index: None, off: 0, back: 0 };
    if w & 0x3A00_0000 == 0x2800_0000 {
        // ldp, stp
        let opc = w >> 30;
        let size = if vec { 4 << opc } else if opc == 2 { 8 } else { 4 };
        let imm = sext(w >> 15, 7) * size as i64;
        let mode = w >> 23 & 3;
        return Some(Access {
            load: w >> 22 & 1 == 1,
            signed: opc == 1 && !vec,
            size,
            rt2: Some((w >> 10 & 31) as usize),
            off: if mode == 1 { 0 } else { imm },
            back: if mode == 1 || mode == 3 { imm } else { 0 },
            ..base
        });
    }
    if w & 0x3A00_0000 != 0x3800_0000 {
        return None;
    }
    let opc = w >> 22 & 3;
    let mut size = 1usize << (w >> 30);
    if vec && opc >= 2 {
        if w >> 30 != 0 {
            return None;
        }
        size = 16;
    }
    let (load, signed) = if vec { (opc & 1 == 1, false) } else { (opc != 0, opc >= 2) };
    let base = Access { load, signed, size, ..base };
    if !vec && size == 8 && opc == 2 {
        return None; // prfm
    }
    if w >> 24 & 1 == 1 {
        return Some(Access { off: (w >> 10 & 0xFFF) as i64 * size as i64, ..base });
    }
    if w >> 21 & 1 == 1 {
        return (w >> 10 & 3 == 2).then(|| Access { index: Some(((w >> 16 & 31) as usize, w >> 12 & 1 == 1)), ..base });
    }
    let imm = sext(w >> 12, 9);
    Some(match w >> 10 & 3 {
        1 => Access { back: imm, ..base },
        3 => Access { off: imm, back: imm, ..base },
        _ => Access { off: imm, ..base },
    })
}

fn writes(w: u32) -> u64 {
    let rd = 1u64 << (w & 31);
    if w >> 26 == 0b100101 || w & 0xFE3F_0000 == 0xD63F_0000 {
        return 0xFFFF_00FF_4003_FFFF;
    }
    if is_branch(w) {
        // mrs, sysl
        return if w & 0xFFF0_0000 == 0xD530_0000 { rd & !(1 << 31) } else { 0 };
    }
    if is_mem(w) {
        let Some(a) = access(w) else {
            // Exclusives, atomics, literals, structure loads: assume the worst for `rt`.
            return rd & !(1 << 31) | rd << 32 | (1u64 << (w >> 16 & 31) & !(1 << 31));
        };
        let mut m = 0;
        if a.load {
            let s = a.vec as u32 * 32;
            m |= 1u64 << (a.rt as u32 + s) | a.rt2.map_or(0, |r| 1 << (r as u32 + s));
            if !a.vec {
                m &= !(1 << 31);
            }
        }
        return m | if a.back != 0 { 1 << a.rn } else { 0 };
    }
    if w >> 25 & 7 == 0b111 {
        // SIMD data processing may also write a general register.
        return rd << 32 | rd & !(1 << 31);
    }
    // Immediate add/sub is the only form here that writes sp.
    if w & 31 == 31 && w & 0x3F80_0000 != 0x1100_0000 { 0 } else { rd }
}

fn cc(c: u32) -> Cc {
    [
        Cc::Eq,
        Cc::Ne,
        Cc::AboveEq,
        Cc::Below,
        Cc::Neg,
        Cc::Pos,
        Cc::Other,
        Cc::Other,
        Cc::Above,
        Cc::BelowEq,
        Cc::GreaterEq,
        Cc::Less,
        Cc::Greater,
        Cc::LessEq,
        Cc::Other,
        Cc::Other,
    ][c as usize & 15]
}

fn mask(v: u64, wide: bool) -> u64 {
    if wide { v } else { v as u32 as u64 }
}

pub fn step(t: &mut Trace, s: &mut State, k: u32, env: &Env) {
    let w = t.words[k as usize];
    let pc = t.va(k);
    let (rd, rn, rm) = ((w & 31) as usize, (w >> 5 & 31) as usize, (w >> 16 & 31) as usize);
    let wide = w >> 31 == 1;
    // Register 31 reads as zero in most data processing.
    let z = |s: &State, r: usize| if r == 31 { Val::Const(0) } else { s.r[r] };
    let low = |v: Val| if let Val::Const(c) = v { Val::Const(mask(c, wide)) } else { v };
    let flow = t.steps[k as usize].flow;

    if w >> 26 == 0b100101 {
        // `bl __guard_check_icall; blr x15` validates the target and changes nothing else.
        if env.os != super::trace::Os::Other && t.words.get(k as usize + 1) == Some(&0xD63F_01E0) {
            return;
        }
        let to = t.steps[k as usize].to;
        return t.call(s, k, env, Callee::Direct(to), false);
    }
    if w & 0xFE1F_0000 == 0xD61F_0000 {
        let v = s.r[rn];
        match flow {
            Flow::Call => {
                if let Val::Slot(a) = v {
                    if env.guard_check.contains(&a) {
                        return;
                    }
                    if env.guard_dispatch.contains(&a) {
                        // The real target travels in x9.
                        let to = target(s.r[9]);
                        return t.call(s, k, env, to, true);
                    }
                }
                let guarded = rn == 15 && k > 0 && t.words[k as usize - 1] >> 26 == 0b100101;
                t.call(s, k, env, target(v), guarded);
            }
            Flow::Jump => match v {
                Val::Dest(i) => t.emit(k, What::Switch { table: t.table(i), cases: s.cases(k) }),
                Val::Slot(a) if env.guard_check.contains(&a) || env.guard_dispatch.contains(&a) => {}
                Val::Slot(a) => t.emit(k, What::TailSlot(a)),
                _ => {}
            },
            _ => {}
        }
        return;
    }
    if flow == Flow::Cond {
        if w >> 24 == 0x54 {
            return s.branch(t, k, cc(w & 15));
        }
        // cbz and tbz test the register themselves.
        let v = z(s, rd);
        let nz = w >> 24 & 1 == 1;
        if w >> 25 & 1 == 0 {
            s.compare(k, true, v, v);
            return s.branch(t, k, if nz { Cc::Ne } else { Cc::Eq });
        }
        let bit = (w >> 19 & 31) | (w >> 31) << 5;
        s.compare(k, true, v, if matches!(bit, 31 | 63) { v } else { Val::Const(1 << bit) });
        return s.branch(t, k, if !matches!(bit, 31 | 63) { if nz { Cc::Ne } else { Cc::Eq } } else if nz { Cc::Neg } else { Cc::Pos });
    }
    if w & 0xFFE0_001F == 0xD400_0001 {
        // MSVC puts an unreachable svc between exception handlers. A stub returns right after it.
        if env.os != super::trace::Os::Other && t.words.get(k as usize + 1) != Some(&0xD65F_03C0) {
            return;
        }
        // svc: Windows encodes the service number here, Linux passes it in x8.
        let nr = if env.os == super::trace::Os::Other { s.r[8].constant() } else { Some((w >> 5 & 0xFFFF) as u64) };
        t.emit(k, What::Syscall(nr));
        let v = t.any();
        return s.set(0, v, k);
    }
    if w & 0xFFE0_001F == 0xD420_0000 {
        if w >> 5 & 0xFFFF == 0xF003 {
            t.emit(k, What::Interrupt(0x29, s.r[0]));
        }
        return;
    }
    if is_branch(w) {
        if w & 0xFFF0_0000 == 0xD530_0000 {
            // CNTVCT_EL0, CNTPCT_EL0 and PMCCNTR_EL0
            if matches!(w >> 5 & 0x7FFF, 0x5F02 | 0x5F01 | 0x5CE8) {
                t.emit(k, What::Clock);
            }
            if rd != 31 {
                let v = t.any();
                s.set(rd, v, k);
            }
        }
        return;
    }
    if is_mem(w) {
        return memory(t, s, k, env, w);
    }
    if w >> 25 & 7 == 0b111 {
        // eor v.16b, v.16b, v.16b
        if w & 0xBFE0_FC00 == 0x2E20_1C00 {
            let v = if rn == rm { Some([0; 32]) } else { s.vec(rn).zip(s.vec(rm)).map(|(a, b)| std::array::from_fn(|j| a[j] ^ b[j])) };
            s.set_vec(rd, v);
            if v.is_some() && rn != rm {
                s.mark_xored(rd + 32);
            }
        } else if w & 0xBFE0_FC00 == 0x0EA0_1C00 && rn == rm {
            let v = s.vec(rn);
            s.set_vec(rd, v);
        } else {
            clobber(t, s, w, k);
        }
        return;
    }

    let v = if w & 0x1F00_0000 == 0x1000_0000 {
        let imm = sext((w >> 5 & 0x7FFFF) << 2 | w >> 29 & 3, 21);
        if wide {
            Some(Val::Const((pc & !0xFFF).wrapping_add((imm << 12) as u64)))
        } else {
            // `adr` has no 32-bit form, although its top bit is clear.
            let a = pc.wrapping_add(imm as u64);
            t.emit(k, What::Data(a));
            if rd != 31 {
                s.set(rd, Val::Const(a), k);
            }
            return;
        }
    } else if w & 0x1F80_0000 == 0x1100_0000 {
        // add, sub immediate
        let imm = ((w >> 10 & 0xFFF) as u64) << (w >> 22 & 1) * 12;
        let (sub, flags) = (w >> 30 & 1 == 1, w >> 29 & 1 == 1);
        let a = s.r[rn];
        let v = State::sum(t, low(a), Val::Const(mask(if sub { imm.wrapping_neg() } else { imm }, wide)), wide);
        if flags {
            if sub { s.compare(k, false, a, Val::Const(imm)) } else { s.compare(k, false, a, Val::Const(mask(imm.wrapping_neg(), wide))) }
        }
        if let Some(Val::Const(a)) = v
            && !flags
        {
            t.emit(k, What::Data(a));
        }
        if flags && rd == 31 {
            return;
        }
        // `mov xd, sp` and friends keep identity.
        v.or_else(|| (imm == 0).then_some(a))
    } else if w & 0x1F80_0000 == 0x1280_0000 {
        let hw = (w >> 21 & 3) * 16;
        let imm = ((w >> 5 & 0xFFFF) as u64) << hw;
        let v = match w >> 29 & 3 {
            0 => Some(mask(!imm, wide)),
            2 => Some(imm),
            _ => s.r[rd].constant().map(|old| old & !(0xFFFF << hw) | imm),
        };
        if let Some(v) = v
            && t.words.get(k as usize + 1).is_none_or(|n| n & 0x7F80_001F != 0x7280_0000 | w & 31)
            && v >= 0x10_0000
            && v as u32 as u64 == v
        {
            t.emit(k, What::Imm(v));
        }
        v.map(Val::Const)
    } else if w & 0x1F80_0000 == 0x1200_0000 {
        // Logical immediate.
        let imm = bit_mask(w);
        let a = z(s, rn);
        let v = match (w >> 29 & 3, a, imm) {
            (1, Val::Const(0), Some(i)) => Some(Val::Const(mask(i, wide))),
            (0 | 3, Val::Const(a), Some(i)) => Some(Val::Const(a & mask(i, wide))),
            (1, Val::Const(a), Some(i)) => Some(Val::Const(a | mask(i, wide))),
            (2, Val::Const(a), Some(i)) => Some(Val::Const(a ^ mask(i, wide))),
            _ => None,
        };
        if w >> 29 & 3 == 3 {
            let b = imm.map(|i| Val::Const(mask(i, wide))).unwrap_or_else(|| t.any());
            s.compare(k, true, a, b);
            if rd == 31 {
                return;
            }
        }
        v
    } else if w & 0x1F00_0000 == 0x0A00_0000 {
        let (a, b) = (z(s, rn), z(s, rm));
        let shift = w >> 10 & 63;
        let op = w >> 29 & 3;
        let v = match (op, w >> 21 & 1) {
            (1, 0) if rn == 31 && shift == 0 => Some(b),
            (2, 0) if shift == 0 => match (a, b) {
                (Val::Const(a), Val::Const(b)) => Some(Val::Const(a ^ b)),
                _ if rn == rm => Some(Val::Const(0)),
                _ => None,
            },
            _ => None,
        };
        if op == 3 {
            s.compare(k, true, a, if rn == rm { a } else { b });
        }
        if rd == 31 {
            return;
        }
        if op == 2 && rn != rm && matches!(v, Some(Val::Const(_))) {
            s.set(rd, low(v.unwrap_or(a)), k);
            s.mark_xored(rd);
            return;
        }
        v
    } else if w & 0x1F00_0000 == 0x0B00_0000 {
        // add, sub register, shifted or extended
        let ext = w >> 21 & 1 == 1;
        let shift = if ext { w >> 10 & 7 } else if w >> 22 & 3 == 0 { w >> 10 & 63 } else { 64 };
        let a = if ext { s.r[rn] } else { z(s, rn) };
        let b = z(s, rm);
        let (sub, flags) = (w >> 30 & 1 == 1, w >> 29 & 1 == 1);
        if flags {
            let b = if shift == 0 { b } else { t.any() };
            s.compare(k, false, a, b);
            if rd == 31 {
                return;
            }
        }
        match (a, b) {
            (Val::Const(base), Val::Entry(i)) if !sub && shift < 8 => {
                let e = t.table(i);
                Some(Val::Dest(t.intern(super::trace::Table { base, shift: shift as u8, signed: e.signed || ext && w >> 15 & 1 == 1, ..e })))
            }
            (a, Val::Const(b)) if shift < 64 => State::sum(t, a, Val::Const(if sub { (b << shift).wrapping_neg() } else { b << shift }), wide),
            _ => None,
        }
    } else if w & 0x7F80_0000 == 0x1300_0000 && w >> 10 & 63 >= 7 && w >> 16 & 63 == 0 {
        // sxtb, sxth, sxtw keep a table entry recognisable
        Some(match s.r[rn] {
            Val::Entry(i) => Val::Entry(t.intern(super::trace::Table { signed: true, ..t.table(i) })),
            Val::Const(c) => {
                let n = 63 - (w >> 10 & 63);
                Val::Const(mask(((c << n) as i64 >> n) as u64, wide))
            }
            v => v,
        })
    } else if w & 0x7F80_0000 == 0x5300_0000 && w >> 16 & 63 == 0 && matches!(w >> 10 & 63, 7 | 15 | 31) {
        Some(match s.r[rn] {
            Val::Const(c) => Val::Const(c & ((2 << (w >> 10 & 63)) - 1)),
            v => v,
        })
    } else {
        None
    };
    if rd == 31 && w & 0x1F80_0000 != 0x1100_0000 {
        return;
    }
    let v = v.map(|v| if matches!(v, Val::Const(_)) { low(v) } else { v }).unwrap_or_else(|| t.any());
    s.set(rd, v, k);
}

fn target(v: Val) -> Callee {
    match v {
        Val::Slot(a) => Callee::Slot(a),
        Val::Const(a) => Callee::Direct(a),
        Val::Method { obj, disp } => Callee::Method { obj, disp },
        _ => Callee::Unknown,
    }
}

/// Decode the immediate of a logical instruction.
fn bit_mask(w: u32) -> Option<u64> {
    let (n, r, s) = (w >> 22 & 1, w >> 16 & 63, w >> 10 & 63);
    let len = 31u32.checked_sub((n << 6 | !s & 63).leading_zeros())?;
    let size = 1u32 << len;
    let (s, r) = (s & (size - 1), r & (size - 1));
    if len == 0 || s == size - 1 {
        return None;
    }
    let ones = (1u64 << (s + 1)) - 1;
    let full = if size == 64 { !0 } else { (1u64 << size) - 1 };
    let e = if r == 0 { ones } else { (ones >> r | ones << (size - r)) & full };
    Some((0..64 / size).fold(0, |m, i| m | e << (i * size)))
}

fn clobber(t: &mut Trace, s: &mut State, w: u32, k: u32) {
    let m = writes(w);
    for r in 0..31 {
        if m >> r & 1 == 1 {
            let v = t.any();
            s.set(r, v, k);
        }
    }
    for r in 0..32 {
        if m >> (r + 32) & 1 == 1 {
            s.set_vec(r, None);
        }
    }
}

fn memory(t: &mut Trace, s: &mut State, k: u32, env: &Env, w: u32) {
    let ea = |v: Val, off: i64| match v {
        Val::Const(c) => Ea::Fixed(c.wrapping_add(off as u64)),
        Val::Stack(b) => Ea::Stack(b.wrapping_add(off)),
        v => Ea::Rel(v, off),
    };
    if w & 0x3B00_0000 == 0x1800_0000 {
        // ldr literal
        let a = t.va(k).wrapping_add((sext(w >> 5, 19) * 4) as u64);
        let rt = (w & 31) as usize;
        if w >> 26 & 1 == 1 {
            let v = t.load_bytes(env, Ea::Fixed(a), 4 << (w >> 30).min(2));
            s.set_vec(rt, v);
        } else if rt != 31 {
            let n = if w >> 30 == 1 { 8 } else { 4 };
            let v = t.load_bytes(env, Ea::Fixed(a), n).map(|b| u64::from_le_bytes(b[..8].try_into().unwrap_or_default()));
            if let Some(v) = v.filter(|v| *v >= 0x10_0000 && *v >> 32 == 0) {
                t.emit(k, What::Imm(v));
            }
            s.set(rt, v.map_or(Val::Slot(a), Val::Const), k);
        }
        return;
    }
    let Some(a) = access(w) else { return clobber(t, s, w, k) };
    let base = s.r[a.rn];
    let e = match a.index {
        None => ea(base, a.off),
        Some((rm, scaled)) => {
            let index = if rm == 31 { Val::Const(0) } else { s.r[rm] };
            let scale = if scaled { a.size as u8 } else { 1 };
            match (base, index) {
                (b, Val::Const(i)) => ea(b, i.wrapping_mul(scale as u64) as i64),
                (Val::Const(at), index) => Ea::Table { at, scale, index },
                _ => Ea::None,
            }
        }
    };
    t.touch(k, env, e, !a.load);
    if a.back != 0
        && let Some(v) = State::sum(t, base, Val::Const(a.back as u64), true).or_else(|| Some(t.any()))
    {
        s.set(a.rn, v, k);
    }
    let regs = [Some(a.rt), a.rt2];
    for (j, r) in regs.into_iter().flatten().enumerate() {
        let e = match e {
            Ea::Stack(x) => Ea::Stack(x + (j * a.size) as i64),
            Ea::Fixed(x) => Ea::Fixed(x.wrapping_add((j * a.size) as u64)),
            e if j == 0 => e,
            _ => Ea::None,
        };
        match (a.load, a.vec) {
            (true, true) => {
                let v = t.load_bytes(env, e, a.size);
                s.set_vec(r, v);
            }
            (true, false) => {
                let v = t.load(env, e, a.size, a.signed);
                if r != 31 {
                    s.set(r, v, k);
                }
            }
            (false, true) => {
                let x = s.is_xored(r + 32);
                t.store(e, a.size, k, s.vec(r).map_or(Data::Unknown, Data::Bytes), x);
            }
            (false, false) => {
                let (v, x) = if r == 31 { (Val::Const(0), false) } else { (s.r[r], s.is_xored(r)) };
                t.store(e, a.size, k, Data::Val(v), x);
            }
        }
    }
}

pub fn micro(w: u32) -> Micro {
    use Micro::*;
    let (rd, rn, rm) = (w as u8 & 31, (w >> 5) as u8 & 31, (w >> 16) as u8 & 31);
    if is_mem(w)
        && let Some(a) = access(w)
        && a.rt2.is_none()
    {
        let mem = Mem {
            base: Some(a.rn as u8),
            index: a.index.map(|i| i.0 as u8),
            disp: a.off,
            size: a.size as u8,
            scale: if a.index.is_some_and(|i| i.1) { a.size as u8 } else { 1 },
        };
        let r = a.rt as u8 + a.vec as u8 * 32;
        // Post-index forms step the pointer as part of the access.
        return if a.load { LoadBump { dst: r, mem, by: a.back } } else { StoreBump { src: r, mem, by: a.back } };
    }
    if w & 0x7F20_0000 == 0x4A00_0000 && w >> 10 & 63 == 0 {
        return Xor { dst: rd, a: rn, b: Src::Reg(rm) };
    }
    if w & 0x7F80_0000 == 0x5200_0000 {
        return bit_mask(w).map_or(Other, |i| Xor { dst: rd, a: rn, b: Src::Imm(i) });
    }
    if w & 0xBFE0_FC00 == 0x2E20_1C00 && rn != rm {
        return Xor { dst: rd + 32, a: rn + 32, b: Src::Reg(rm + 32) };
    }
    if w & 0x5F80_0000 == 0x1100_0000 || w & 0x7F80_0000 == 0x7100_0000 {
        let imm = ((w >> 10 & 0xFFF) as i64) << (w >> 22 & 1) * 12;
        let sub = w >> 30 & 1 == 1;
        if rd == 31 {
            return Compare { a: rn, b: Src::Imm(imm as u64) };
        }
        if rd == rn {
            return Bump { reg: rd, by: if sub { -imm } else { imm } };
        }
    }
    if w & 0x7F20_001F == 0x6B00_001F {
        return Compare { a: rn, b: Src::Reg(rm) };
    }
    if w & 0x7FE0_FFE0 == 0x2A00_03E0 {
        return Move { dst: rd, src: rm };
    }
    Other
}
