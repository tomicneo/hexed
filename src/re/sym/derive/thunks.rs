//! Functions that only pass control on: import stubs, linker trampolines, small wrappers.
use super::{
    code::Ctx,
    view::{Names, View},
};
use crate::re::image::Arch;
use iced_x86::{Decoder, DecoderOptions, FlowControl, Mnemonic, OpKind, Register};

/// Where a jump at `va` leads.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Hop {
    /// Through a pointer stored here.
    Slot(u64),
    Code(u64),
}

fn hop(view: &View, va: u64) -> Option<Hop> {
    let b = view.tail(va)?;
    match view.arch {
        Arch::X86 | Arch::X64 => {
            // `bnd` and `rex.w` prefixes, and the landing pad of indirect branch tracking.
            let mut n = if b.starts_with(&[0xF3, 0x0F, 0x1E, 0xFA]) || b.starts_with(&[0xF3, 0x0F, 0x1E, 0xFB]) { 4 } else { 0 };
            n += matches!(b.get(n)?, 0xF2 | 0x48) as usize;
            let next = |len: usize, at: usize| -> Option<u64> {
                let d = i32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?);
                Some(va.wrapping_add((n + len) as u64).wrapping_add(d as u64))
            };
            match (b.get(n)?, b.get(n + 1)) {
                (0xFF, Some(0x25)) if view.arch == Arch::X64 => next(6, n + 2).map(Hop::Slot),
                (0xFF, Some(0x25)) => view.u32(va + n as u64 + 2).map(|a| Hop::Slot(a as u64)),
                (0xE9, _) => next(5, n + 1).filter(|&t| view.is_code(t)).map(|t| Hop::Code(if view.arch == Arch::X86 { t & 0xFFFF_FFFF } else { t })),
                _ => None,
            }
        }
        Arch::Arm64 => {
            let w = |i: usize| b.get(i * 4..i * 4 + 4).map(|c| u32::from_le_bytes(c.try_into().unwrap()));
            let (a, l, j) = (w(0)?, w(1).unwrap_or(0), w(2).unwrap_or(0));
            if a >> 26 == 0b000101 {
                let d = (((a << 6) as i32) >> 4) as i64;
                return Some(Hop::Code(va.wrapping_add(d as u64))).filter(|h| matches!(h, Hop::Code(t) if view.is_code(*t)));
            }
            // adrp x16 / ldr x16, [x16, #..] / br x16
            if a & 0x9F00_001F != 0x9000_0010 || l & 0xFFC0_03FF != 0xF940_0210 || j != 0xD61F_0200 {
                return None;
            }
            let imm = ((a >> 5 & 0x7FFFF) << 2 | (a >> 29 & 3)) << 11;
            let page = (va & !0xFFF).wrapping_add((((imm as i32) >> 11) as i64 as u64) << 12);
            Some(Hop::Slot(page + (l >> 10 & 0xFFF) as u64 * 8))
        }
        _ => None,
    }
}

/// The pointer that control ends up going through when `va` is called, following jumps.
pub fn slot(view: &View, mut va: u64) -> Option<u64> {
    for _ in 0..4 {
        match hop(view, va)? {
            Hop::Slot(s) => return Some(s),
            Hop::Code(t) if t != va => va = t,
            _ => return None,
        }
    }
    None
}

/// The function that jumps at `va` lead to, or `va` itself.
pub fn settle(view: &View, va: u64) -> u64 {
    let mut at = va;
    for _ in 0..4 {
        match hop(view, at) {
            Some(Hop::Code(t)) if t != va => at = t,
            _ => break,
        }
    }
    at
}

/// Name every stub among `starts`. `slots` gives the names of pointers known to hold a function.
pub fn stubs(ctx: &Ctx, starts: &[u64], slots: impl Fn(u64) -> Option<String>, names: &mut Names) {
    for &va in starts {
        if let Some(name) = slot(ctx.view, va).and_then(&slots) {
            names.add(va, name.as_str(), format!("Jumps to {name}"));
        }
    }
}

/// Trampolines of incremental linking, and functions that call one import with their own
/// arguments. Run last, when everything else has its name.
pub fn forwards(ctx: &Ctx, starts: &[u64], names: &mut Names) {
    for &va in starts {
        let t = settle(ctx.view, va);
        if t != va {
            // "(ordinal only)" is no name.
            let name = names.name(t).filter(|n| !n.starts_with("sub_") && !n.starts_with('(')).map(str::to_string);
            match name {
                Some(name) => names.add(va, name.as_str(), format!("Jumps to {name}")),
                None if starts.binary_search(&t).is_ok() => names.add(va, format!("j_sub_{t:X}"), format!("Jumps to sub_{t:X}")),
                None => {}
            }
        } else if ctx.view.arch == Arch::X64
            && let Some(api) = wrapped(ctx, va)
        {
            let name = &ctx.apis[api as usize].name;
            if name.starts_with('?') {
                continue;
            }
            names.add(va, format!("{name}_wrapper"), format!("Only calls {name}, with its own arguments"));
        }
    }
}

/// `sub rsp, n; call import; add rsp, n; ret` and nothing that touches an argument.
fn wrapped(ctx: &Ctx, va: u64) -> Option<u32> {
    let b = ctx.view.tail(va)?;
    if !b.starts_with(&[0x48, 0x83, 0xEC]) {
        return None;
    }
    // Past the `sub rsp, n` just seen.
    let mut d = Decoder::with_ip(64, &b[4..b.len().min(48)], va + 4, DecoderOptions::NONE);
    let mut api = None;
    for _ in 0..6 {
        let i = d.decode();
        match i.flow_control() {
            FlowControl::IndirectCall if i.is_ip_rel_memory_operand() && api.is_none() => api = Some(*ctx.known.get(&i.ip_rel_memory_address())?),
            FlowControl::Return => return api,
            FlowControl::Next => {
                let filler = i.mnemonic() == Mnemonic::Nop || (i.mnemonic() == Mnemonic::Add && i.op0_kind() == OpKind::Register && i.op0_register() == Register::RSP);
                if !filler {
                    return None;
                }
            }
            _ => return None,
        }
    }
    None
}
