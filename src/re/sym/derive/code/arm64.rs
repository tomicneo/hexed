//! The pass for ARM64. Only the few instructions that carry addresses and constants are
//! understood; every other one is taken to overwrite whatever it could.
use super::*;
use crate::re::disasm::page_offset;

fn sext(v: u32, bits: u32) -> i64 {
    (((v << (32 - bits)) as i32) >> (32 - bits)) as i64
}

/// Target of a direct branch: address, whether it is a call, whether it is conditional.
fn branch(w: u32, pc: u64) -> Option<(u64, bool, bool)> {
    let to = |n: i64| pc.wrapping_add((n * 4) as u64);
    if w & 0x7C00_0000 == 0x1400_0000 {
        Some((to(sext(w & 0x03FF_FFFF, 26)), w >> 31 == 1, false))
    } else if w & 0xFF00_0010 == 0x5400_0000 || w & 0x7E00_0000 == 0x3400_0000 {
        Some((to(sext(w >> 5 & 0x7FFFF, 19)), false, true))
    } else if w & 0x7E00_0000 == 0x3600_0000 {
        Some((to(sext(w >> 5 & 0x3FFF, 14)), false, true))
    } else {
        None
    }
}

fn is_ret(w: u32) -> bool {
    w & 0xFFFF_FC1F == 0xD65F_0000 || w == 0xD65F_0BFF || w == 0xD65F_0FFF
}
/// `br` or `blr`, and the register.
fn indirect(w: u32) -> Option<(bool, usize)> {
    match w & 0xFFFF_FC1F {
        0xD61F_0000 => Some((false, (w >> 5 & 31) as usize)),
        0xD63F_0000 => Some((true, (w >> 5 & 31) as usize)),
        _ => None,
    }
}
fn is_access(w: u32) -> bool {
    w & 0x0A00_0000 == 0x0800_0000
}

/// General registers that `w` may write, as bits.
fn written(w: u32) -> u32 {
    let r = |at: u32| 1u32 << (w >> at & 31);
    if branch(w, 0).is_some() || is_ret(w) || w & 0xFFFF_F01F == 0xD503_201F {
        return 0;
    }
    let bits = if !is_access(w) {
        // Vector arithmetic leaves these registers alone, except when moving into one; the
        // destination is in the same place, so forgetting it is merely cautious.
        r(0)
    } else if w & 0x3B00_0000 == 0x3900_0000 {
        // Load or store with an unsigned offset; stores and vector registers change nothing.
        if w & 0x0440_0000 == 0x0040_0000 || w & 0x04C0_0000 == 0x0080_0000 { r(0) } else { 0 }
    } else if w & 0x3B80_0000 == 0x2900_0000 {
        // Pair with a plain offset.
        if w & 0x0440_0000 == 0x0040_0000 { r(0) | r(10) } else { 0 }
    } else {
        r(0) | r(5) | r(10) | r(16)
    };
    bits & !(1 << 31)
}

pub fn batch(ctx: &Ctx, range: Range<u64>, b: &[u8], out: &mut Seen, calls: bool) {
    let skew = (range.start.wrapping_neg() % 4) as usize;
    let base = range.start + skew as u64;
    let words: Vec<u32> = b.get(skew..).unwrap_or_default().chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect();
    let ips: Vec<u64> = (0..words.len() as u64).map(|i| base + i * 4).collect();
    let (mut targets, mut called) = (vec![], vec![]);
    for (&w, &pc) in words.iter().zip(&ips) {
        match branch(w, pc) {
            Some((t, true, _)) => called.push(t),
            Some((t, ..)) => targets.push(t),
            None => {}
        }
    }
    out.far.extend(targets.iter().filter(|t| !range.contains(t)));
    targets.retain(|t| range.contains(t));
    targets.sort_unstable();
    called.sort_unstable();
    let leaves = |w: u32| is_ret(w) || w >> 26 == 0b000101 || indirect(w).is_some_and(|i| !i.0) || w & 0xFFE0_001F == 0xD420_0000;
    // `udf` and `nop` fill the space between functions.
    let functions = split(ctx, &range, &ips, &called, |k| leaves(words[k]), |k| words[k] == 0 || words[k] == 0xD503_201F);
    let mut m = Machine::new(ctx, out, calls);
    for (k, &(from, sure)) in functions.iter().enumerate() {
        let to = functions.get(k + 1).map_or(words.len(), |f| f.0);
        function(&mut m, &words[from..to], ips[from], sure, &targets);
    }
}

fn function(m: &mut Machine, code: &[u32], start: u64, sure: bool, targets: &[u64]) {
    let end = start + code.len() as u64 * 4;
    let whole = span_starting(m.ctx.headers, start).is_none_or(|s| !s.piece);
    m.begin(start, end, sure, whole, &[0, 1, 2, 3, 4, 5, 6, 7]);
    let single = if whole { single(m, code, start..end) } else { 0 };
    let mut t = targets.partition_point(|&t| t < start);
    let mut fresh = false;
    for (k, &w) in code.iter().enumerate() {
        let pc = start + k as u64 * 4;
        while targets.get(t).is_some_and(|&t| t < pc) {
            t += 1;
        }
        m.at = pc;
        if targets.get(t) == Some(&pc) || fresh {
            m.forget();
        }
        fresh = is_ret(w) || w >> 26 == 0b000101 || indirect(w).is_some_and(|i| !i.0);
        step(m, w, pc, start..end);
        let r = (w & 31) as usize;
        if single >> r & 1 == 1 && written(w) >> r & 1 == 1 {
            let v = m.regs[r];
            let lasting = match v.val {
                Val::Const(_) | Val::Arg(_) => true,
                Val::Load(a) => m.ctx.known.contains_key(&a),
                _ => false,
            };
            m.fixed[r] = lasting.then_some(v);
        }
    }
    m.finish();
}

/// Preserved registers written once apart from being restored at the end, as bits.
fn single(m: &Machine, code: &[u32], range: Range<u64>) -> u32 {
    let mut count = [0u8; 32];
    let mut epilogue = false;
    for (k, &w) in code.iter().enumerate().rev() {
        let pc = range.start + k as u64 * 4;
        if let Some((t, call, cond)) = branch(w, pc) {
            if !call {
                let out = !range.contains(&t);
                if out && (cond || m.ctx.headers.span_at(t).is_some_and(|s| s.piece || s.start != t)) {
                    return 0;
                }
                epilogue = out;
            } else {
                epilogue = false;
            }
            continue;
        }
        if is_ret(w) || indirect(w).is_some_and(|i| !i.0) {
            epilogue = true;
            continue;
        }
        let from_sp = is_access(w) && w >> 5 & 31 == 31;
        if epilogue && from_sp {
            continue;
        }
        let regs = written(w);
        epilogue &= regs & !0xFF == 0;
        // An address is made in two steps, which count as one.
        let completes = (w & 0xFFC0_0000 == 0x9100_0000 || w & 0xFFC0_0000 == 0xF940_0000) && w & 31 == w >> 5 & 31;
        if completes && code[k.saturating_sub(8)..k].iter().rev().find(|&&p| written(p) >> (w & 31) & 1 == 1).is_some_and(|p| p & 0x9F00_0000 == 0x9000_0000) {
            continue;
        }
        (0..31).filter(|r| regs >> r & 1 == 1).for_each(|r| count[r] = count[r].saturating_add(1));
    }
    (19..29).filter(|&r| count[r] == 1).fold(0, |b, r| b | 1 << r)
}

fn step(m: &mut Machine, w: u32, pc: u64, range: Range<u64>) {
    let (rd, rn, rm) = ((w & 31) as usize, (w >> 5 & 31) as usize, (w >> 16 & 31) as usize);
    let set = |m: &mut Machine, r: usize, v: V| {
        if r < 31 {
            m.regs[r] = v;
        }
    };
    if let Some((t, call, cond)) = branch(w, pc) {
        if call || (!cond && !range.contains(&t)) {
            let api = m.api(t);
            calls(m, Some(t), api, !call);
        }
    } else if is_ret(w) {
        m.returned(m.regs[0]);
    } else if let Some((call, r)) = indirect(w) {
        match m.regs[r].val {
            Val::Load(slot) => {
                let api = m.ctx.known.get(&slot).copied();
                calls(m, None, api, !call);
            }
            Val::Const(t) if m.ctx.view.is_code(t) => {
                let api = m.api(t);
                calls(m, Some(t), api, !call);
            }
            _ => calls(m, None, None, !call),
        }
    } else if w & 0x1F00_0000 == 0x1000_0000 {
        let imm = sext((w >> 5 & 0x7FFFF) << 2 | (w >> 29 & 3), 21);
        let a = if w >> 31 == 0 { pc.wrapping_add(imm as u64) } else { (pc & !0xFFF).wrapping_add((imm << 12) as u64) };
        if w >> 31 == 0 {
            m.refers(a);
        }
        let v = m.v(Val::Const(a));
        set(m, rd, v);
    } else if w & 0xFFC0_0000 == 0x9100_0000 {
        // add x, x, #imm
        let v = match m.regs[rn].constant() {
            Some(c) if rn != 31 => {
                let a = c.wrapping_add((w >> 10 & 0xFFF) as u64);
                m.refers(a);
                V { val: Val::Const(a), since: m.regs[rn].since }
            }
            _ if w >> 10 & 0xFFF == 0 && rn != 31 => m.regs[rn],
            _ => V::default(),
        };
        set(m, rd, v);
    } else if w & 0x7FE0_FFE0 == 0x2A00_03E0 {
        // mov r, r
        let v = if rm == 31 { m.v(Val::Const(0)) } else { m.regs[rm] };
        let half = w >> 31 == 0 && !matches!(v.val, Val::Const(c) if c <= u32::MAX as u64);
        set(m, rd, if half { V::default() } else { v });
    } else if w & 0xFFE0_FC00 == 0xCA00_0000 && (rn == 30 || rm == 30) {
        // Tail calls mix the target with the return address, and out again once that is checked.
        let other = m.regs[if rn == 30 { rm } else { rn }];
        set(m, rd, other);
    } else if w & 0x1F80_0000 == 0x1280_0000 {
        let (imm, shift) = ((w >> 5 & 0xFFFF) as u64, (w >> 21 & 3) * 16);
        let mask = if w >> 31 == 1 { u64::MAX } else { u32::MAX as u64 };
        let v = match w >> 29 & 3 {
            0 => m.v(Val::Const(!(imm << shift) & mask)),
            2 => m.v(Val::Const((imm << shift) & mask)),
            3 => match (m.regs[rd].constant(), m.regs[rd].since) {
                (Some(c), since) => {
                    let c = (c & !(0xFFFF << shift) | imm << shift) & mask;
                    if shift == 16 {
                        m.constant(c as u32);
                    }
                    V { val: Val::Const(c), since }
                }
                _ => V::default(),
            },
            _ => V::default(),
        };
        set(m, rd, v);
    } else if w & 0xFFC0_0000 == 0xF940_0000 && let Some(c) = m.regs[rn].constant().filter(|_| rn != 31) {
        let a = c.wrapping_add(page_offset(w).unwrap_or(0));
        m.refers(a);
        let since = m.regs[rn].since;
        set(m, rd, V { val: Val::Load(a), since });
    } else if w & 0xFFC0_0000 == 0xF900_0000 && rn != 31 {
        // str x, [x, #imm]
        let off = page_offset(w).unwrap_or(0);
        let base = m.regs[rn];
        let v = if rd == 31 { V::default() } else { m.regs[rd] };
        let addr = base.constant().map(|c| c.wrapping_add(off));
        let v = V { since: if addr.is_some() { v.since.min(base.since) } else { v.since }, ..v };
        m.stored(addr, base, off as i64, v);
    } else {
        if w & 0xFFC0_0000 == 0xA900_0000 && rn != 31 {
            // stp x, x, [x, #imm]
            let off = sext(w >> 15 & 0x7F, 7) * 8;
            let base = m.regs[rn];
            for (r, off) in [(rd, off), ((w >> 10 & 31) as usize, off + 8)] {
                if r != 31 && base.constant().is_none() {
                    let v = m.regs[r];
                    m.stored(None, base, off, v);
                }
            }
        }
        let regs = written(w);
        for r in (0..31).filter(|r| regs >> r & 1 == 1) {
            m.regs[r] = V::default();
        }
    }
}

fn calls(m: &mut Machine, to: Option<u64>, api: Option<u32>, tail: bool) {
    let result = m.call(to, api, tail, |m, i| m.regs.get(i).copied().filter(|_| i < 8).unwrap_or_default());
    if tail {
        m.returned(V::default());
        return;
    }
    (0..19).chain([30]).for_each(|r| m.regs[r] = V::default());
    m.regs[0] = result;
}
