//! Tables of code addresses: what `switch` jumps through, and arrays of function pointers.
use super::{
    code::{Ctx, Seen},
    view::{Names, View},
};
use crate::re::{
    image::Arch,
    types::{Anchor, Mark, Origin, Type},
};
use iced_x86::{Code, Instruction, Mnemonic, OpKind, Register};

/// A jump table.
#[derive(Clone, Debug)]
pub struct Table {
    /// The jump that uses it.
    pub at: u64,
    pub va: u64,
    pub targets: Vec<u64>,
    /// The code checks the index against this size, so the end is certain.
    pub bounded: bool,
    /// What its 32-bit entries are relative to.
    pub from: From,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum From {
    Zero,
    Image,
    Table,
}

impl Table {
    /// In bytes.
    #[allow(clippy::len_without_is_empty)]
    pub fn len(&self) -> usize {
        self.targets.len() * 4
    }
}

const REACH: usize = 24;
const MAX: usize = 4096;

/// The table behind the indirect jump that ends `code`.
pub fn switch(ctx: &Ctx, code: &[Instruction]) -> Option<Table> {
    let view = ctx.view;
    let (jump, before) = code.split_last()?;
    let recent = &before[before.len().saturating_sub(REACH)..];
    let has = |i: &Instruction| i.op_count() > 0 && (0..i.op_count()).any(|k| i.op_kind(k) == OpKind::Memory);
    let (va, from) = if view.arch == Arch::X86 {
        if !has(jump) || jump.memory_index_scale() != 4 || jump.memory_index() == Register::None || jump.memory_base() != Register::None {
            return None;
        }
        (jump.memory_displacement64(), From::Zero)
    } else {
        if jump.op0_kind() != OpKind::Register {
            return None;
        }
        // The load of a 32-bit entry, then where its base register came from.
        let k = recent.iter().rposition(|i| has(i) && i.memory_index_scale() == 4 && i.memory_index() != Register::None && matches!(i.code(), Code::Mov_r32_rm32 | Code::Movsxd_r64_rm32))?;
        let load = &recent[k];
        let base = recent[..k].iter().rev().find(|i| i.mnemonic() == Mnemonic::Lea && i.op0_register() == load.memory_base()).filter(|i| i.is_ip_rel_memory_operand());
        let base = base.map(|i| i.ip_rel_memory_address());
        match (load.memory_displacement64(), base) {
            // The base was set up long before; only the image base goes with an offset.
            (d, b) if d != 0 && b.is_none_or(|b| b == view.base) => (view.base.wrapping_add(d), From::Image),
            (0, Some(b)) => (b, From::Table),
            _ => return None,
        }
    };
    if va % 4 != 0 && va % 4 != jump.next_ip() % 4 {
        return None;
    }
    let bound = bound(view, recent);
    let raw = view.tail(va)?;
    let near = |t: u64| match ctx.headers.span_at(jump.ip()) {
        Some(s) => (s.start..s.end).contains(&t) || ctx.headers.span_at(t).is_some_and(|p| p.piece),
        None => t.abs_diff(jump.ip()) < 0x8000 && view.is_code(t),
    };
    let entries = raw.chunks_exact(4).take(bound.unwrap_or(MAX)).map(|c| {
        let v = u32::from_le_bytes(c.try_into().unwrap());
        match from {
            From::Zero => v as u64,
            From::Image => view.base.wrapping_add(v as u64),
            From::Table => va.wrapping_add(v as i32 as u64),
        }
    });
    let targets: Vec<u64> = entries.take_while(|&t| near(t)).collect();
    let whole = bound.is_some_and(|n| n == targets.len());
    (targets.len() >= 2 && (whole || bound.is_none())).then_some(Table { at: jump.ip(), va, targets, bounded: whole, from })
}

/// Number of entries, from the comparison that guards the jump.
fn bound(view: &View, recent: &[Instruction]) -> Option<usize> {
    let k = recent.iter().rposition(|i| matches!(i.mnemonic(), Mnemonic::Ja | Mnemonic::Jae))?;
    let cmp = recent[..k].iter().rev().take(2).find(|i| i.mnemonic() == Mnemonic::Cmp)?;
    let n = match cmp.op1_kind() {
        OpKind::Immediate8 | OpKind::Immediate8to32 | OpKind::Immediate8to64 | OpKind::Immediate32 | OpKind::Immediate8to16 | OpKind::Immediate16 | OpKind::Immediate32to64 => cmp.immediate(1) as usize,
        _ => return None,
    };
    let n = n.checked_add((recent[k].mnemonic() == Mnemonic::Ja) as usize).filter(|n| (1..=MAX).contains(n))?;
    // Sparse cases go through a table of bytes that picks the entry.
    let index = recent[k..].iter().find(|i| i.mnemonic() == Mnemonic::Movzx && i.op1_kind() == OpKind::Memory && i.memory_size().size() == 1 && i.memory_displacement64() > 0xFFF);
    match index {
        None => Some(n),
        Some(i) => {
            let at = if view.arch == Arch::X64 && !i.is_ip_rel_memory_operand() { view.base.wrapping_add(i.memory_displacement64()) } else { i.memory_displacement64() };
            view.bytes(at, n)?.iter().max().map(|&m| m as usize + 1)
        }
    }
}

pub fn report(ctx: &Ctx, seen: &Seen, names: &mut Names, marks: &mut Vec<Mark>, notes: &mut Vec<(u64, String)>) {
    let mut last = 0;
    let mut tables: Vec<&Table> = seen.tables.iter().filter(|t| t.bounded).collect();
    tables.sort_by_key(|t| t.va);
    for t in tables {
        notes.extend(ctx.view.off(t.at).map(|o| (o, format!("switch, {} cases", t.targets.len()))));
        if t.va < last {
            continue;
        }
        last = t.va + t.len() as u64;
        names.add(t.va, format!("jump_table_{:X}", t.va), format!("{} targets, for the jump at {:X}", t.targets.len(), t.at));
        if let Some(o) = ctx.view.off(t.va) {
            let anchor = match t.from {
                From::Zero => Anchor::Address,
                From::Image => Anchor::Module,
                From::Table => Anchor::Table,
            };
            let entry = Type::Offset(anchor, 4, Box::new(Type::Function));
            marks.push(Mark { range: o..o + t.len() as u64, ty: Type::Array(Box::new(entry), t.targets.len() as u32), name: "Jump table".into(), origin: Origin::Derived, confidence: 0.95, why: format!("used by the jump at {:X}", t.at) });
        }
    }
}

/// Pointers to functions from `va` on, up to `end`.
pub fn functions(ctx: &Ctx, va: u64, end: u64) -> Vec<u64> {
    let p = ctx.view.ptr as u64;
    let n = (end.saturating_sub(va) / p).min(4096);
    (0..n).map_while(|k| ctx.view.word(va + k * p).filter(|&f| ctx.view.is_code(f))).collect()
}

pub fn mark(ctx: &Ctx, va: u64, count: usize, name: String, why: &str) -> Option<Mark> {
    let o = ctx.view.off(va)?;
    let ty = Type::Array(Box::new(Type::Pointer(Box::new(Type::Function))), count as u32);
    Some(Mark { range: o..o + (count * ctx.view.ptr) as u64, ty, name, origin: Origin::Derived, confidence: 0.95, why: why.into() })
}

/// Vtables without type information: read-only arrays of functions whose address code puts
/// into an object. `starts` are the known function starts, sorted.
pub fn vtables(ctx: &Ctx, seen: &Seen, starts: &[u64], names: &mut Names, marks: &mut Vec<Mark>) {
    let mut found: Vec<(u64, u64)> = seen.objects.iter().map(|o| (o.table, o.at)).collect();
    found.sort_unstable();
    found.dedup_by_key(|f| f.0);
    for (k, &(va, at)) in found.iter().enumerate() {
        if names.known(va) {
            continue;
        }
        let end = found.get(k + 1).map_or(u64::MAX, |n| n.0);
        let list = functions(ctx, va, end);
        // A single pointer is as likely a plain callback.
        if list.len() < 2 || !list.iter().all(|f| starts.binary_search(f).is_ok()) {
            continue;
        }
        let why = format!("{} functions, put into an object at {at:X}", list.len());
        names.add(va, format!("vtable_{va:X}"), why.as_str());
        marks.extend(mark(ctx, va, list.len(), "Function table".into(), &why));
    }
}
