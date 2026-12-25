//! Loops that XOR memory, and with what.
use super::trace::{Trace, Val};
use crate::re::disasm::Flow;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Src {
    Reg(u8),
    Imm(u64),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Mem {
    pub base: Option<u8>,
    pub index: Option<u8>,
    pub disp: i64,
    pub size: u8,
    pub scale: u8,
}

/// The few operations a decryption loop is made of. Registers: 0..32 general, 32.. vector.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Micro {
    Load { dst: u8, mem: Mem },
    LoadBump { dst: u8, mem: Mem, by: i64 },
    Store { src: u8, mem: Mem },
    StoreBump { src: u8, mem: Mem, by: i64 },
    Move { dst: u8, src: u8 },
    Xor { dst: u8, a: u8, b: Src },
    XorLoad { dst: u8, a: u8, mem: Mem },
    XorMem { mem: Mem, key: Src },
    Bump { reg: u8, by: i64 },
    Compare { a: u8, b: Src },
    And { reg: u8, mask: u64 },
    Other,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Key {
    /// Repeats every `len` bytes.
    Const { bytes: [u8; 32], len: u8 },
    /// Read from a key buffer, at a fixed address if known, repeating every `len`.
    Buffer { at: Option<Val>, len: Option<u64> },
    /// In a register the loop does not change.
    Register(u8),
    /// Computed anew on each pass.
    Changing,
}

#[derive(Clone, Copy, Debug)]
pub struct XorLoop {
    pub head: u32,
    pub back: u32,
    pub xor: u32,
    pub key: Key,
    /// Address of the data when the loop starts, and how many bytes it covers.
    pub data: Option<Val>,
    pub count: Option<u64>,
    pub in_place: bool,
}

fn micro(t: &Trace, k: usize) -> Micro {
    match t.x86.get(k) {
        Some(i) => super::x86::micro(i),
        None => super::arm64::micro(t.words[k]),
    }
}

pub fn find(t: &Trace) -> Vec<XorLoop> {
    let mut out: Vec<XorLoop> = vec![];
    for (k, s) in t.steps.iter().enumerate() {
        if s.flow != Flow::Cond {
            continue;
        }
        let Some(head) = t.step_of_va(s.to) else { continue };
        let h = head as usize;
        if h >= k || k - h > 64 || t.steps[h..k].iter().any(|s| matches!(s.flow, Flow::Call | Flow::Ret | Flow::Invalid)) {
            continue;
        }
        if let Some(x) = analyse(t, h, k)
            && !out.iter().any(|o| o.xor == x.xor)
        {
            out.push(x);
        }
    }
    out
}

fn analyse(t: &Trace, h: usize, k: usize) -> Option<XorLoop> {
    let body: Vec<Micro> = (h..=k).map(|i| micro(t, i)).collect();
    let writes: Vec<u64> = t.steps[h..=k].iter().map(|s| s.writes).collect();
    let all = writes.iter().fold(0, |m, w| m | w);
    let changed = |r: u8| all >> r & 1 == 1;
    // How far a register moves per pass, if it only ever moves by constants.
    let stride = |r: u8| -> Option<i64> {
        let mut sum = 0;
        for (m, w) in body.iter().zip(&writes) {
            if w >> r & 1 == 0 {
                continue;
            }
            sum += match *m {
                Micro::Bump { reg, by } if reg == r => by,
                Micro::LoadBump { dst, mem, by } if mem.base == Some(r) && dst != r => by,
                Micro::StoreBump { mem, by, .. } if mem.base == Some(r) => by,
                // String instructions step their own pointers.
                Micro::Load { mem, dst } if mem.base == Some(r) && dst != r => mem.size as i64,
                Micro::Store { mem, .. } if mem.base == Some(r) => mem.size as i64,
                _ => return None,
            };
        }
        (sum != 0).then_some(sum)
    };
    let walks = |m: &Mem| m.base.into_iter().chain(m.index).any(|r| stride(r).is_some());
    // The step that last wrote `r` before `at`, following plain moves.
    let origin = |mut r: u8, at: usize| -> Option<(usize, u8)> {
        for i in (0..at).rev() {
            if writes[i] >> r & 1 == 1 {
                match body[i] {
                    Micro::Move { dst, src } if dst == r => r = src,
                    _ => return Some((i, r)),
                }
            }
        }
        None
    };
    let loaded = |r: u8, at: usize| -> Option<Mem> {
        match body[origin(r, at)?.0] {
            Micro::Load { mem, .. } | Micro::LoadBump { mem, .. } => Some(mem),
            _ => None,
        }
    };
    let same = |a: &Mem, b: &Mem| a.base == b.base && a.index == b.index && a.disp == b.disp;

    let mut hit = None;
    for (i, m) in body.iter().enumerate() {
        match *m {
            Micro::XorMem { mem, key } if walks(&mem) => {
                let key = match key {
                    Src::Imm(v) => Err(Some(v)),
                    Src::Reg(r) => Ok((r, i)),
                };
                hit = Some((i, mem, mem, key, None));
                break;
            }
            Micro::Store { src, mem } | Micro::StoreBump { src, mem, .. } if walks(&mem) => {
                let Some((x, _)) = origin(src, i) else { continue };
                match body[x] {
                    Micro::Xor { a, b: Src::Imm(v), .. } => {
                        let Some(from) = loaded(a, x) else { continue };
                        if from.size == mem.size && walks(&from) {
                            hit = Some((x, mem, from, Err(Some(v)), None));
                            break;
                        }
                    }
                    Micro::Xor { a, b: Src::Reg(b), .. } => {
                        let (la, lb) = (loaded(a, x), loaded(b, x));
                        let ok = |m: &Option<Mem>| m.is_some_and(|m| m.size == mem.size && walks(&m));
                        // The operand read from where the result goes is the data.
                        let (from, key, buf) = match (la, lb) {
                            (Some(p), q) if ok(&la) && (same(&p, &mem) || !ok(&lb)) => (p, b, q),
                            (p, Some(q)) if ok(&lb) => (q, a, p),
                            _ => continue,
                        };
                        hit = Some((x, mem, from, Ok((key, x)), buf));
                        break;
                    }
                    Micro::XorLoad { a, mem: from, .. } if from.size == mem.size => {
                        let la = loaded(a, x);
                        // Either side may be the data.
                        let (from, buf) = match la {
                            Some(p) if walks(&p) && !same(&from, &mem) => (p, Some(from)),
                            _ if walks(&from) => (from, la),
                            _ => continue,
                        };
                        hit = Some((x, mem, from, Ok((a, x)), buf));
                        break;
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    let (x, to, from, key, buf) = hit?;
    let state = t.heads.iter().find(|s| s.0 as usize == h).map(|s| &s.1);
    let start = |m: &Mem| -> Option<Val> {
        let st = state?;
        let add = |v: Val, r: Option<u8>, scale: u8| match (v, r) {
            (v, None) => Some(v),
            (Val::Const(a), Some(r)) => Some(match st.r[r as usize & 31] {
                Val::Const(i) => Val::Const(a.wrapping_add(i.wrapping_mul(scale as u64))),
                Val::Stack(i) if scale == 1 => Val::Stack(i.wrapping_add(a as i64)),
                _ => return None,
            }),
            (Val::Stack(a), Some(r)) => Some(Val::Stack(a.wrapping_add(st.r[r as usize & 31].constant()?.wrapping_mul(scale as u64) as i64))),
            _ => None,
        };
        add(add(Val::Const(m.disp as u64), m.base, 1)?, m.index, m.scale)
    };
    let size = to.size.clamp(1, 32);
    let key = match key {
        Err(v) => constant(v?.to_le_bytes(), size),
        Ok((r, at)) => match buf {
            Some(m) => {
                // A key index kept in range by a mask names the key length.
                let len = m.index.or(m.base).and_then(|r| body.iter().find_map(|m| if let Micro::And { reg, mask } = m { (*reg == r).then_some(mask + 1) } else { None }));
                if !walks(&m) && len.is_none() && !m.base.into_iter().chain(m.index).any(&changed) {
                    // Always the same bytes: a key held in memory.
                    Key::Buffer { at: start(&m), len: Some(size as u64) }
                } else {
                    Key::Buffer { at: start(&m), len: len.filter(|l| l.is_power_of_two() && *l <= 4096) }
                }
            }
            None if changed(r) && origin(r, at).is_none_or(|(_, r)| changed(r)) => Key::Changing,
            None => {
                let r = origin(r, at).map_or(r, |o| o.1);
                let known = state.and_then(|s| if r < 32 { s.r[r as usize].constant().map(|c| (c.to_le_bytes(), 8)) } else { None });
                match (known, state.and_then(|s| if r >= 32 { s.vec(r as usize - 32) } else { None })) {
                    (Some((b, _)), _) => constant(b, size),
                    (_, Some(v)) => shorten(v, size),
                    _ => Key::Register(r),
                }
            }
        },
    };
    // A zero key is a register that was cleared, not a cipher.
    if let Key::Const { bytes, .. } = key
        && bytes == [0; 32]
    {
        return None;
    }
    let count = (|| {
        let st = state?;
        let Micro::Compare { a, b } = *body[..body.len() - 1].iter().rev().find(|m| matches!(m, Micro::Compare { .. } | Micro::Bump { .. }))? else {
            // `dec ecx; jne` counts down to zero.
            let Micro::Bump { reg, by: -1 } = *body.get(body.len().checked_sub(2)?)? else { return None };
            return st.r[reg as usize & 31].constant()?.checked_mul(size as u64);
        };
        let (reg, end) = match b {
            Src::Imm(v) => (a, Val::Const(v)),
            Src::Reg(r) if changed(a) => (a, st.r[r as usize & 31]),
            Src::Reg(r) => (r, st.r[a as usize & 31]),
        };
        let by = stride(reg).filter(|s| *s > 0)? as u64;
        let span = match (st.r[reg as usize & 31], end) {
            (Val::Const(a), Val::Const(b)) => b.checked_sub(a)?,
            (Val::Stack(a), Val::Stack(b)) => b.checked_sub(a)?.try_into().ok()?,
            _ => return None,
        };
        (span / by).checked_mul(size as u64)
    })();
    Some(XorLoop {
        head: h as u32,
        back: k as u32,
        xor: (h + x) as u32,
        key,
        data: start(&from),
        count: count.filter(|c| (1..1 << 30).contains(c)),
        in_place: same(&from, &to) || from.base == to.base && from.disp == to.disp,
    })
}

fn constant(v: [u8; 8], size: u8) -> Key {
    let mut bytes = [0; 32];
    bytes[..8].copy_from_slice(&v);
    if size < 8 {
        bytes[size as usize..].fill(0);
    }
    shorten(bytes, size.min(8))
}

/// The shortest repeating unit of the key.
fn shorten(mut bytes: [u8; 32], size: u8) -> Key {
    let n = size as usize;
    let mut len = n;
    while len > 1 && len % 2 == 0 && bytes[..len / 2] == bytes[len / 2..len] {
        len /= 2;
    }
    bytes[len..].fill(0);
    Key::Const { bytes, len: len as u8 }
}
