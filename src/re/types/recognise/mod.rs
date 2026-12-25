//! Works out which types are where: exactly from file formats, by evidence elsewhere.
//!
//! Every check scores the evidence for one type in bits: how unlikely it is that unrelated
//! bytes would pass. `confidence` turns that into a probability; its constants come from
//! measurements over system files and memory dumps (see `tests/recognise.rs`).
use super::*;
use crate::core::jobs::Token;
use rayon::prelude::*;
use view::{Space, View};

mod elf;
mod formats;
mod own;
mod pe;
mod runs;
mod view;
mod windows;

pub use own::lib;
pub(in crate::re) use pe::module as pe_module;
pub(in crate::re) use windows::exception_name;

/// Below this a guess is noise and is not shown.
const SHOW: f32 = 0.3;
/// What the background survey marks without being asked.
const SURE: f32 = 0.85;
/// Reach of the largest type (a 64-bit TEB) before and after the cursor.
const REACH: u64 = 0x1880;
/// Data searched by evidence, at most. Reading more would take seconds.
const SURVEY_LIMIT: u64 = 128 << 20;
const CHUNK: u64 = 1 << 18;
/// Read past each chunk for what begins in it: the longest table of pointers.
const TAIL: u64 = 0x8000;

/// What a check found at one position.
pub(in crate::re) struct Fit {
    ty: Type,
    len: usize,
    /// Evidence in bits.
    bits: f32,
    name: String,
    why: String,
}

fn fit(ty: &str, len: usize, bits: f32, why: impl Into<String>) -> Option<Fit> {
    Some(Fit { ty: named(ty), len, bits, name: String::new(), why: why.into() })
}

pub(in crate::re) fn named(n: &str) -> Type {
    Type::Named(n.into())
}
pub(in crate::re) fn array(t: Type, n: u64) -> Type {
    Type::Array(Box::new(t), n.min(u32::MAX as u64) as u32)
}

pub(in crate::re) fn known(range: Range<u64>, ty: Type, name: impl Into<String>) -> Mark {
    Mark { range, ty, name: name.into(), origin: Origin::Known, confidence: 1.0, why: String::new() }
}

struct Check {
    /// Furthest a cursor inside may be from the start, for 32 and 64 bits.
    size: (u32, u32),
    align: (u8, u8),
    how: How,
    run: fn(&View, usize) -> Option<Fit>,
}

#[derive(Clone, Copy, PartialEq)]
enum How {
    /// Has a signature or cross-references that stand on their own, whatever the surroundings.
    Solid,
    /// Believable only among structured data.
    Plain,
    /// As `Plain`, and only worth proposing at the cursor.
    Shy,
}

fn checks() -> impl Iterator<Item = &'static Check> {
    windows::CHECKS.iter().chain(formats::CHECKS)
}

/// Probability from evidence. Halfway at 24 bits: some 2^10 combinations of type and position
/// are tried for each cursor position, and real structures are rarer than what surrounds them.
fn confidence(bits: f32) -> f32 {
    (1.0 / (1.0 + (-(bits - 24.0) / 3.0).exp2())).min(0.99)
}

/// Do these bytes look compressed or encrypted?
fn noisy(b: &[u8]) -> bool {
    let mut seen = [false; 256];
    b.iter().for_each(|&x| seen[x as usize] = true);
    // 256 random bytes have 162 different values, give or take 7.
    b.len() >= 128 && seen.iter().filter(|x| **x).count() as f32 > 256.0 * (1.0 - (-0.72 * b.len() as f32 / 256.0).exp())
}

/// x86 machine code in a file that does not say where its code is.
fn codey(b: &[u8]) -> bool {
    let common = |x: &u8| matches!(x, 0x48 | 0x8B | 0x89 | 0xE8 | 0x0F | 0x83 | 0x85 | 0x4C | 0x8D | 0xC3 | 0xCC | 0x24 | 0x74 | 0x75 | 0xEB | 0x44 | 0xC0 | 0xC7 | 0x33 | 0x55 | 0x5D);
    b.len() >= 128 && b.iter().filter(|x| common(x)).count() * 4 > b.len()
}

/// Weigh a find against its surroundings.
fn settle(v: &View, base: usize, check: &Check, f: Fit) -> Option<Mark> {
    let own = v.bytes(base, f.len)?;
    let mut bits = f.bits;
    if check.how != How::Solid {
        let around = &v.buf[base.saturating_sub(128)..(base + 128).min(v.buf.len())];
        if own.iter().filter(|&&x| view::printable(x)).count() * 8 > own.len() * 7 {
            bits -= 14.0;
        }
        if v.exec || (v.va.is_none() && codey(around)) {
            bits -= 8.0;
        }
        if noisy(around) {
            bits -= 10.0;
        }
    }
    let at = v.start + base as u64;
    Some(Mark { range: at..at + f.len as u64, ty: f.ty, name: f.name, origin: Origin::Guess, confidence: confidence(bits), why: f.why })
}

fn step(v: &View, c: &Check) -> usize {
    let a = v.w(c.align.0, c.align.1) as usize;
    // Without addresses the file offset only hints at the alignment in memory.
    if v.va.is_some() { a } else { a.min(4) }
}

/// What the bytes around `offset` could be, best first. Must be fast enough for every cursor move.
pub fn at(env: &Env, offset: u64) -> Vec<Mark> {
    // Everything known here is a little-endian Windows structure.
    if env.big_endian || offset >= env.snap.len() {
        return vec![];
    }
    let space = Space::new(env);
    let section = env.image.and_then(|i| i.section_at(offset)).filter(|s| s.va != 0);
    let bounds = section.map_or(0..env.snap.len(), |s| s.range());
    let range = offset.saturating_sub(REACH).max(bounds.start)..offset.saturating_add(REACH).min(bounds.end).min(env.snap.len());
    let buf = env.snap.slice(range.clone());
    let v = View { space: &space, buf: &buf, start: range.start, va: section.map(|s| s.va + (range.start - s.offset)), exec: section.is_some_and(|s| s.exec) };
    let here = (offset - range.start) as usize;
    if here >= buf.len() {
        return vec![];
    }
    let mut out = vec![];
    for c in checks() {
        let (size, step) = (v.w(c.size.0, c.size.1) as usize, step(&v, c));
        let mut base = here - ((v.place() + here as u64) % step as u64).min(here as u64) as usize;
        if !(v.place() + base as u64).is_multiple_of(step as u64) {
            continue;
        }
        while here - base < size {
            if let Some(f) = (c.run)(&v, base)
                && base + f.len > here
            {
                out.extend(settle(&v, base, c, f));
            }
            let Some(next) = base.checked_sub(step) else { break };
            base = next;
        }
    }
    out.extend(runs::at(&v, here));
    out.retain(|m| m.confidence >= SHOW);
    out.sort_by(|a, b| b.confidence.total_cmp(&a.confidence).then((a.range.end - a.range.start).cmp(&(b.range.end - b.range.start))));
    let mut kept: Vec<Mark> = vec![];
    for m in out {
        // One reading per place, and no second-rate finds cutting across a better one.
        let clash = |k: &Mark| {
            let (a, b) = (&k.range, &m.range);
            let nested = (a.start <= b.start && b.end <= a.end) || (b.start <= a.start && a.end <= b.end);
            (k.ty == m.ty && a.start == b.start) || (!nested && m.confidence < 0.9)
        };
        if kept.len() < 8 && !kept.iter().any(clash) {
            kept.push(m);
        }
    }
    kept
}

/// Everything the file's own headers pin down, plus confident finds elsewhere. Runs once in the background.
pub fn survey(env: &Env, token: &Token) -> Vec<Mark> {
    let mut exact = headers(env, token);
    // Exact marks nest; anything that does not is a sign of a malformed file.
    exact.retain(|m| m.range.start < m.range.end && m.range.end <= env.snap.len());
    let exact = Marks::new(exact);
    let mut out = exact.all().to_vec();
    if !env.big_endian {
        out.extend(evidence(env, &exact, token));
    }
    out
}

/// What the file format says.
fn headers(env: &Env, token: &Token) -> Vec<Mark> {
    match env.image {
        Some(i) if i.format.starts_with("PE") => pe::file(env.snap, 0, token),
        Some(i) if i.format == "Minidump" => [crate::re::minidump::marks(env.snap, i, token), pe::tables(env.snap, i, token)].concat(),
        Some(i) if i.format.starts_with("ELF") => elf::elf(env.snap),
        Some(i) if i.format.starts_with("Mach") => elf::mach(env.snap, i.regions.first().map_or(0, |r| r.range.start)),
        // Too damaged or cut short to load, but its headers may still tell much.
        None => pe::file(env.snap, 0, token),
        // Modules without headers, found by their tables.
        Some(i) => pe::tables(env.snap, i, token),
    }
}

/// Search data for what stands on its own.
fn evidence(env: &Env, exact: &Marks, token: &Token) -> Vec<Mark> {
    let space = Space::new(env);
    // Bytes the headers account for need no guess.
    let mut taken: Vec<Range<u64>> = vec![];
    for m in exact.all() {
        match taken.last_mut() {
            Some(t) if m.range.start <= t.end => t.end = t.end.max(m.range.end),
            _ => taken.push(m.range.clone()),
        }
    }
    let mut areas: Vec<(Range<u64>, Option<u64>, bool)> = match env.image.filter(|i| i.sections.iter().any(|s| s.size > 0)) {
        Some(i) => {
            let mut v: Vec<_> = i.sections.iter().filter(|s| !s.exec && s.size > 0 && s.name != "headers").collect();
            // In a dump, memory a program writes to is what matters.
            v.sort_by_key(|s| (!s.write, s.offset));
            v.iter().map(|s| (s.offset.min(env.snap.len())..s.range().end.min(env.snap.len()), (s.va != 0).then_some(s.va), s.write)).collect()
        }
        None => vec![(0..env.snap.len(), None, true)],
    };
    // Appended data often holds whole files.
    areas.extend(env.image.iter().flat_map(|i| &i.regions).filter(|r| r.name == "Overlay").map(|r| (r.range.start.min(env.snap.len())..r.range.end.min(env.snap.len()), None, false)));
    let mut left = SURVEY_LIMIT;
    let mut chunks = vec![];
    for (r, va, _) in &areas {
        for from in (r.start..r.end).step_by(CHUNK as usize) {
            if left > 0 {
                chunks.push((from, r.end, va.map(|v| v + (from - r.start))));
                left = left.saturating_sub(CHUNK);
            }
        }
    }
    let list: Vec<&Check> = checks().filter(|c| c.how != How::Shy).collect();
    let mut found: Vec<Mark> = chunks
        .par_iter()
        .flat_map_iter(|&(from, end, va)| {
            let mut out = vec![];
            if token.cancelled() {
                return out;
            }
            let buf = env.snap.slice(from..(from + CHUNK + TAIL).min(end));
            let v = View { space: &space, buf: &buf, start: from, va, exec: false };
            let steps: Vec<u64> = list.iter().map(|c| step(&v, c).max(4) as u64).collect();
            let stop = buf.len().min(CHUNK as usize);
            let mut base = (v.place().next_multiple_of(4) - v.place()) as usize;
            while base < stop {
                if v.zero(base, 128) {
                    base += 64;
                    continue;
                }
                let place = v.place() + base as u64;
                for (c, step) in list.iter().zip(&steps) {
                    if place.is_multiple_of(*step)
                        && let Some(f) = (c.run)(&v, base)
                    {
                        out.extend(settle(&v, base, c, f).filter(|m| m.confidence >= SURE));
                    }
                }
                base += 4;
            }
            runs::all(&v, stop, &mut out);
            out
        })
        .collect();
    // Whole executables inside this one: walk their headers too.
    let inner: Vec<Mark> = chunks.par_iter().flat_map_iter(|&(from, end, _)| pe::embedded(env, from..(from + CHUNK).min(end), exact, token)).collect();
    found.extend(inner);
    let free = |m: &Mark| {
        let i = taken.partition_point(|t| t.end <= m.range.start);
        // Inside an exact mark (a resource, say) is fine if nothing there is more precise.
        taken.get(i).is_none_or(|t| t.start >= m.range.end) || exact.at(m.range.start).last().is_some_and(|k| k.range.start <= m.range.start && k.range.end >= m.range.end && matches!(k.ty, Type::Array(ref t, _) if matches!(**t, Type::Prim(Prim::Hex(1)))))
    };
    found.retain(free);
    found
}
