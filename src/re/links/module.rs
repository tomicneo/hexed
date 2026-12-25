//! Which module a place is in, and what else offsets may count from without being told.
use crate::{
    core::{buffer::Snapshot, jobs::Token},
    re::{
        image::{self, Arch, Image, Module, Section},
        types::{Env, Mark, recognise},
    },
};
use std::{borrow::Cow, ops::Range, sync::Arc};

/// Pages between a place and the headers of its module that are looked at.
const REACH: usize = 512;

/// The module that holds the bytes at `offset`.
pub fn at(env: &Env, offset: u64) -> Option<Module> {
    let env = &env.at(offset);
    let image = env.image?;
    match image.offset_to_va(offset) {
        Some(va) => of(env, va),
        // What belongs to no address may still be of this file, but not of any module in memory.
        None if image.is_memory() => None,
        None => of(env, image.base),
    }
}

/// The module mapped at `va`.
pub fn of(env: &Env, va: u64) -> Option<Module> {
    let image = env.image?;
    if let Some(m) = image.module_of(va) {
        return Some(m.clone());
    }
    if !image.is_memory() {
        let end = image.span().map_or(image.base, |s| s.end);
        return Some(Module { range: image.base..end.max(image.base), ..Default::default() });
    }
    // Not in any list: a module somebody mapped by hand. Its headers say how far it reaches.
    image.before(va).take(REACH).filter(|s| s.va & 0xFFFF == 0).find_map(|s| {
        let size = headers(env, s.offset)?.size;
        // A file kept in memory has its parts elsewhere than its offsets say.
        (va - s.va < size && placed(env, s.va) != Some(false)).then(|| Module { name: s.name.clone(), range: s.va..s.va.saturating_add(size), why: "Headers at its start".into() })
    })
}

/// Where the module that holds the bytes at `offset` starts.
pub fn base(env: &Env, offset: u64) -> Option<u64> {
    at(env, offset).map(|m| m.range.start)
}

/// What the headers of a module say.
pub struct Headers {
    /// Of the module in memory.
    pub size: u64,
    /// Address and size of each data directory, from the start of the module.
    pub directories: Vec<(u64, u64)>,
}

/// How far behind the start of a module its NT headers may be.
const FAR: usize = 0x1000;

/// Where the NT headers of the PE file `b` start. The first two letters need not be there.
pub fn nt_headers(b: &[u8]) -> Option<usize> {
    let nt = u32::from_le_bytes(b.get(0x3C..0x40)?.try_into().ok()?) as usize;
    let magic = |b: &[u8]| b.starts_with(b"PE\0\0") && matches!(b[24..], [0x0B, 1 | 2]);
    (nt <= FAR && b.get(nt..nt + 26).is_some_and(magic)).then_some(nt)
}

/// The headers of a PE file at `at`.
pub fn headers(env: &Env, at: u64) -> Option<Headers> {
    let b = env.snap.slice(at.min(env.snap.len())..at.saturating_add(FAR as u64 + 0x108).min(env.snap.len()));
    let nt = nt_headers(&b)?;
    let u32_at = |i: usize| Some(u32::from_le_bytes(b.get(nt + i..nt + i + 4)?.try_into().ok()?) as u64);
    let first = if u32_at(24)? & 0xFFFF == 0x20B { 24 + 112 } else { 24 + 96 };
    let n = u32_at(first - 4)?.min(16) as usize;
    Some(Headers { size: u32_at(80)?, directories: (0..n).map_while(|i| Some((u32_at(first + i * 8)?, u32_at(first + i * 8 + 4)?))).collect() })
}

/// Marks of the headers and tables of the module at the address `start` of a program's memory.
pub fn marks(env: &Env, start: u64, token: &Token) -> Vec<Mark> {
    env.image.map_or(vec![], |i| recognise::pe_module(env.snap, i, start, token))
}

/// Bytes read where a section may start, and in front of that.
const EDGE: u64 = 64;
const BEFORE: u64 = 8;

/// Whether the sections of the program with the headers `b` are where they go in memory, and not
/// where they are in a file. None if nothing tells. `read` gives so many bytes of it from a place on.
/// With `gaps` there may be places between that cannot be read.
fn spread<'a>(b: &[u8], gaps: bool, read: impl Fn(u64, u64) -> Cow<'a, [u8]>) -> Option<bool> {
    let nt = nt_headers(b)?;
    let uint = |i: usize, n: usize| Some(b.get(i..i + n)?.iter().rev().fold(0, |v, &b| v << 8 | b as u64));
    let (count, table) = (uint(nt + 6, 2)? as usize, nt + 24 + uint(nt + 20, 2)? as usize);
    let places: Vec<(u64, u64, u64)> = (0..count).map_while(|i| Some((uint(table + i * 40 + 8, 4)?, uint(table + i * 40 + 12, 4)?, uint(table + i * 40 + 20, 4)?))).collect();
    let covered = |at: u64| places.iter().any(|&(size, rva, _)| (rva..rva + size).contains(&at));
    // Filler, and then something. In memory there is nothing between the sections.
    let starts = |at: u64, apart: bool| {
        let b = read(at, EDGE);
        b.len() as u64 == EDGE && b.iter().any(|&b| b != 0) && (apart || read(at - BEFORE, BEFORE).iter().all(|&b| b == 0))
    };
    let mut votes = 0;
    for &(_, rva, raw) in places.iter().filter(|&&(_, rva, raw)| rva != raw && rva >= BEFORE && raw >= BEFORE) {
        // Sections move apart in memory, so in a file the last ones would be behind its end.
        if !gaps && read(rva, 1).is_empty() || !covered(raw) && starts(raw, true) {
            return Some(false);
        }
        votes += starts(rva, false) as i32 - starts(raw, false) as i32;
    }
    (votes != 0).then_some(votes > 0)
}

/// The same for the program at `start`.
pub fn mapped(snap: &Snapshot, start: u64) -> Option<bool> {
    let bytes = |at: u64, n: u64| snap.slice(at.min(snap.len())..at.saturating_add(n).min(snap.len()));
    spread(&bytes(start, 2 * FAR as u64), false, |at, n| bytes(start.saturating_add(at), n))
}

/// The same for the one at the address `start` of a program's memory, whose parts may be apart in the
/// document: sections of 32-bit programs can start 64 KB from each other with nothing in between.
fn placed(env: &Env, start: u64) -> Option<bool> {
    let bytes = |at: u64, n: u64| {
        let part = env.image.and_then(|i| {
            let from = i.va_to_offset(start.saturating_add(at))?;
            Some(from..i.section_at(from)?.range().end.min(from + n).min(env.snap.len()))
        });
        part.filter(|p| p.start < p.end).map_or_else(Default::default, |p| env.snap.slice(p))
    };
    spread(&bytes(0, 2 * FAR as u64), true, bytes)
}

/// The program at the start of `b`, as far as its headers tell. `spread` if it is laid out as in memory.
fn program(b: &[u8], spread: bool) -> Option<Image> {
    let nt = nt_headers(b)?;
    let uint = |i: usize, n: usize| Some(b.get(i..i + n)?.iter().rev().fold(0, |v, &b| v << 8 | b as u64));
    let (arch, count, table) = (uint(nt + 4, 2)?, uint(nt + 6, 2)? as usize, nt + 24 + uint(nt + 20, 2)? as usize);
    let wide = uint(nt + 24, 2)? == 0x20B;
    let base = if wide { uint(nt + 48, 8)? } else { uint(nt + 52, 4)? };
    let arch = match arch {
        0x14C => Arch::X86,
        0x8664 => Arch::X64,
        0xAA64 => Arch::Arm64,
        _ => Arch::Other,
    };
    let headers = uint(nt + 84, 4)?;
    let mut sections = vec![Section { name: "headers".into(), size: headers, va: base, vsize: headers, read: true, ..Default::default() }];
    sections.extend((0..count).map_while(|i| {
        let at = table + i * 40;
        let [vsize, rva, size, raw, _, _, _, flags] = std::array::from_fn(|k| uint(at + 8 + k * 4, 4));
        let (vsize, rva, size, flags) = (vsize?, rva?, size?, flags?);
        let name = String::from_utf8_lossy(&b[at..at + 8]).trim_end_matches('\0').into();
        Some(Section { name, offset: if spread { rva } else { raw? }, size, va: base.wrapping_add(rva), vsize: if vsize == 0 { size } else { vsize }, read: true, write: flags >> 31 == 1, exec: flags >> 29 & 1 == 1 })
    }));
    Some(Image { format: if wide { "PE32+" } else { "PE32" }, ..Image::live(arch, base, None, sections, vec![]) })
}

/// Whole programs in `data` but for one at its very start.
pub fn programs(data: &[u8], token: &Token) -> Vec<(Range<u64>, Arc<Image>)> {
    let starts = memchr::memmem::find_iter(data, b"MZ").filter(|&i| i > 0).take_while(|_| !token.cancelled());
    // Each name takes some room in the file. Programs made to share theirs run out of it.
    let mut room = data.len() / 8;
    let one = |at: usize| {
        let b = &data[at..];
        nt_headers(b)?;
        // One kept as it was in memory has its parts elsewhere than its headers say.
        let bytes = |i: u64, n: u64| b.get(i as usize..(i + n) as usize).unwrap_or_default().into();
        let mapped = spread(b, false, bytes) == Some(true);
        let whole = if mapped || room == 0 { None } else { image::known(b) };
        let mut image = whole.or_else(|| program(b, mapped))?;
        room = room.saturating_sub(image.symbols.len());
        image.start = at as u64;
        image.sections.iter_mut().for_each(|s| s.offset += at as u64);
        image.regions.iter_mut().for_each(|r| r.range = r.range.start + at as u64..r.range.end + at as u64);
        let end = image.sections.iter().map(|s| s.range().end).max()?.min(data.len() as u64);
        Some((at as u64..end, Arc::new(image)))
    };
    starts.filter_map(one).take(4096).collect()
}

/// Where the byte at `raw` in the file of a module is in memory, by the headers of the module
/// around `offset`.
pub fn loaded(env: &Env, offset: u64, raw: u64) -> Option<u64> {
    let base = base(env, offset)?;
    let start = env.image?.va_to_offset(base)?;
    // Up to 96 sections.
    let program = program(&env.snap.slice(start..start.saturating_add(2 * FAR as u64).min(env.snap.len())), false)?;
    Some(base.wrapping_add(program.offset_to_va(raw)?.wrapping_sub(program.base)))
}

/// The start of the data directory that holds `offset`, else of its section, else of the file.
pub fn root(env: &Env, offset: u64) -> u64 {
    let env = &env.at(offset);
    let Some(image) = env.image else { return 0 };
    if let Some(r) = image.regions.iter().filter(|r| r.range.contains(&offset) && r.name.ends_with("directory")).min_by_key(|r| r.range.end - r.range.start) {
        return r.range.start;
    }
    let directory = || {
        let va = image.offset_to_va(offset)?;
        let base = base(env, offset)?;
        let list = headers(env, image.va_to_offset(base)?)?.directories;
        let hit = list.into_iter().filter(|&(rva, size)| rva > 0 && va.checked_sub(base.wrapping_add(rva)).is_some_and(|d| d < size)).min_by_key(|d| d.1)?;
        image.va_to_offset(base.wrapping_add(hit.0))
    };
    directory().or_else(|| image.section_at(offset).map(|s| s.offset)).unwrap_or(image.start)
}
