//! What leads to a place. Code and plain pointers are found by `xref`; this finds the rest. The
//! entries of relocations are left out, as every address has one.
use super::{CERTAIN, From, Input, Link, at, certain, module, ordinals};
use crate::{
    core::jobs::Token,
    re::types::{Anchor, Def, Kind, Mark, Prim, Type, Types, read},
};
use rayon::prelude::*;
use std::{collections::HashMap, ops::Range, sync::Arc};

/// Bytes per piece of work.
const CHUNK: u64 = 1 << 20;
const PART: u64 = 1 << 16;
/// Answers, at most.
const MANY: usize = 10_000;

/// The numbers that lead into `to`, in order. A guess is only listed if it is a good one.
pub fn into(input: &Input, to: Range<u64>, token: &Token) -> Vec<Link> {
    let env = &input.env;
    let leads = |t: Option<u64>| t.is_some_and(|t| to.contains(&t));
    // What types say, for every field of everything known.
    let mut seen = HashMap::new();
    let marks: Vec<&Mark> = input.marks.all().iter().filter(|m| m.confidence >= CERTAIN && (ordinals(m) || may_lead(env.types, &m.ty, 0, &mut seen))).collect();
    let mut out: Vec<Link> = marks
        .par_iter()
        .flat_map_iter(|m| {
            // Long ones in parts, to notice when nobody wants to know any more.
            let parts = m.range.clone().step_by(PART as usize).take_while(|_| !token.cancelled());
            let found = parts.flat_map(|start| certain(input, m, start..m.range.end.min(start + PART))).filter(|(_, t)| leads(Some(*t)));
            found.filter_map(|(r, _)| at(input, r.start).into_iter().next()).filter(|l| leads(l.target)).collect::<Vec<_>>()
        })
        .take_any(MANY)
        .collect();
    // And numbers nobody has a type for, by their value.
    let chunks: Vec<u64> = (0..env.snap.len()).step_by(CHUNK as usize).collect();
    let guesses: Vec<Link> = chunks
        .into_par_iter()
        .flat_map_iter(|start| {
            let mut found = vec![];
            let base = module::base(env, start);
            // Addresses and offsets of the first and last byte that count.
            let place = |o: u64| env.image.map_or(Some(o), |i| i.offset_to_va(o));
            let Some((from, last)) = place(to.start).zip(place(to.end.max(to.start + 1) - 1)) else { return found };
            let b = env.snap.slice(start..(start + CHUNK).min(env.snap.len()));
            for (i, c) in b.chunks_exact(4).enumerate() {
                let v = u32::from_le_bytes([c[0], c[1], c[2], c[3]]);
                let v = if env.big_endian { v.swap_bytes() } else { v } as u64;
                let hit = v >= 0x40 && (base.is_some_and(|b| (from..=last).contains(&b.wrapping_add(v))) || to.contains(&v));
                if i % 4096 == 0 && token.cancelled() {
                    break;
                }
                if hit {
                    let pos = start + i as u64 * 4;
                    found.extend(at(input, pos).into_iter().find(|l| leads(l.target) && l.sure >= 0.5 && l.from != From::Anchor(Anchor::Address)));
                }
            }
            found
        })
        .take_any(MANY)
        .collect();
    out.extend(guesses);
    out.sort_by(|a, b| a.at.start.cmp(&b.at.start).then(b.sure.total_cmp(&a.sure)));
    out.dedup_by_key(|l| l.at.start);
    out
}

/// Whether anything in a type leads somewhere. `seen` has the answers for structures so far.
fn may_lead(types: &Types, ty: &Type, depth: usize, seen: &mut HashMap<Arc<str>, bool>) -> bool {
    match types.strip(ty) {
        Type::Offset(..) | Type::Pointer(_) | Type::List(..) | Type::Prim(Prim::Rva | Prim::FileOffset) => true,
        Type::Array(t, _) | Type::Counted(t, _) => may_lead(types, t, depth + 1, seen),
        Type::Named(n) => match types.get(n) {
            // An import has no such field, but is one.
            _ if read::thunk(n) || depth > 24 => true,
            Some(Def { name, kind: Kind::Struct(f) | Kind::Union(f), .. }) => {
                if let Some(&known) = seen.get(name) {
                    return known;
                }
                let yes = f.iter().any(|f| may_lead(types, &f.ty, depth + 1, seen));
                seen.insert(name.clone(), yes);
                yes
            }
            _ => false,
        },
        _ => false,
    }
}
