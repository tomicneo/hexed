//! Numbers inside of instructions that count from the end of the instruction. To find those, the
//! code is read from the last place before that is known to start one.
use super::{From, Input, Link, place_of};
use crate::re::{disasm::bitness, types::Anchor, types::read, types::Type};
use iced_x86::{Decoder, DecoderOptions, OpKind};
use std::ops::Range;

/// Bytes read ahead of a place.
const FAR: u64 = 0x4000;

struct Operand {
    at: Range<u64>,
    /// Addresses of the next instruction and of what this one means.
    next: u64,
    to: u64,
    branch: bool,
}

/// The 32-bit operands that touch `range`.
fn operands(input: &Input, range: Range<u64>) -> Vec<Operand> {
    let mut out = vec![];
    let Some(image) = input.env.image.filter(|i| i.arch.is_x86()) else { return out };
    let Some(section) = image.section_at(range.start).filter(|s| s.exec && s.va != 0) else { return out };
    let va = |o: u64| section.va + (o - section.offset);
    let (from, end) = (va(range.start), va(range.end.min(section.range().end)));
    let known = image.named_before(from).map(|n| n.0).filter(|&n| n >= section.va && from - n < FAR);
    let mut start = known.or_else(|| image.named_from(from).next());
    while let Some(at) = start.filter(|&s| s < end) {
        // Data between functions leads astray only as far as the next one.
        start = image.named_from(at + 1).next();
        let stop = start.map_or(end, |s| s.min(end)).min(at.saturating_add(FAR));
        let offset = section.offset + (at - section.va);
        let code = input.env.snap.slice(offset.min(input.env.snap.len())..(offset + (stop - at) + 15).min(input.env.snap.len()));
        let mut decoder = Decoder::with_ip(bitness(image.arch), &code, at, DecoderOptions::NONE);
        while decoder.can_decode() && decoder.ip() < stop {
            let i = decoder.decode();
            if i.is_invalid() {
                break;
            }
            let parts = decoder.get_constant_offsets(&i);
            let branch = matches!(i.op0_kind(), OpKind::NearBranch32 | OpKind::NearBranch64);
            let (place, size, to) = if branch { (parts.immediate_offset(), parts.immediate_size(), i.near_branch_target()) } else { (parts.displacement_offset(), parts.displacement_size(), i.ip_rel_memory_address()) };
            if size != 4 || !branch && !i.is_ip_rel_memory_operand() {
                continue;
            }
            let first = offset + (i.ip() - at) + place as u64;
            if first < range.end && first + 4 > range.start {
                out.push(Operand { at: first..first + 4, next: i.next_ip(), to, branch });
            }
        }
    }
    out
}

/// The operand at `pos`.
pub fn at(input: &Input, pos: u64) -> Option<Link> {
    let o = operands(input, pos..pos + 1).pop()?;
    let raw = o.to.wrapping_sub(o.next);
    let (to, target) = place_of(input, &From::Anchor(Anchor::Address), o.next, o.at.start, 4, raw);
    let lies = if o.branch { Type::Function } else { target.map_or(Type::Prim(crate::re::types::Prim::Void), |t| super::land::lies(input, t)) };
    let say = read::landing(&input.env, &lies, Some(to), target);
    Some(Link { at: o.at, from: From::Place, base: o.next, to, target, ty: None, count: None, say, sure: 0.95, why: "Counts from the end of its instruction".into() })
}

/// All in `range` that lead to something in the file.
pub fn within(input: &Input, range: Range<u64>) -> impl Iterator<Item = Range<u64>> {
    let there = |to| input.env.image.and_then(|i| i.va_to_offset(to)).is_some_and(|t| t < input.env.snap.len());
    operands(input, range).into_iter().filter(move |o| there(o.to)).map(|o| o.at)
}
