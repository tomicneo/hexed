//! What a C++ object in memory is, by the table of functions that it points to.
//!
//! `rtti` reads whole files. This follows one table of Visual C++ in a program that runs, of whose module
//! nothing else may be known, and believes nothing that does not fit together.
use super::undname;

/// Longest name that is read, as it stands in the file.
const NAME: usize = 1024;
/// More bases than anybody has, and larger objects.
const BASES: u32 = 1024;
const LARGE: u32 = 1 << 20;

/// The class of the object whose table is at `vtable`. `base` is that of its module, `size` how long that is.
/// `None` also for the table of a base further inside, since the object does not begin where that is found.
pub fn class(read: &dyn Fn(u64, &mut [u8]) -> usize, vtable: u64, base: u64, size: u64, ptr: u8) -> Option<String> {
    let p = ptr as u64;
    let within = |va: u64, len: u64| va.checked_sub(base).is_some_and(|at| at.checked_add(len).is_some_and(|end| end <= size));
    let word = |va: u64| {
        let mut b = [0; 4];
        (within(va, 4) && read(va, &mut b) == 4).then(|| u32::from_le_bytes(b))
    };
    if !matches!(ptr, 4 | 8) || !vtable.is_multiple_of(p) || !within(vtable, p) {
        return None;
    }
    // In front of the table stands where its locator is.
    let mut b = [0; 8];
    let at = vtable.checked_sub(p).filter(|at| within(*at, p))?;
    let locator = (read(at, &mut b[..ptr as usize]) == ptr as usize).then(|| u64::from_le_bytes(b)).filter(|l| l.is_multiple_of(4))?;
    let mut part = [0; 24];
    let part = &mut part[..if ptr == 8 { 24 } else { 20 }];
    if !within(locator, part.len() as u64) || read(locator, part) != part.len() {
        return None;
    }
    // Signature, offset in the object, that while it is made, type, hierarchy, and in 64 bits its own place.
    let field = |i: usize| u32::from_le_bytes([part[i * 4], part[i * 4 + 1], part[i * 4 + 2], part[i * 4 + 3]]);
    let address = |v: u32| if ptr == 8 { base.wrapping_add(v as u64) } else { v as u64 };
    if field(0) != (ptr == 8) as u32 || field(1) != 0 || field(2) >= LARGE || ptr == 8 && address(field(5)) != locator {
        return None;
    }
    let hierarchy = address(field(4));
    if word(hierarchy)? != 0 || word(hierarchy.wrapping_add(4))? > 7 || !(1..=BASES).contains(&word(hierarchy.wrapping_add(8))?) {
        return None;
    }
    // The type begins with the table of `type_info` and a spare pointer.
    let name = address(field(3)).checked_add(2 * p).filter(|at| within(*at, 5))?;
    let raw = text(read, name, base.saturating_add(size))?;
    let known = raw.starts_with(".?A") && matches!(raw.as_bytes().get(3), Some(b'V' | b'U' | b'T' | b'W')) && raw.len() > 4;
    known.then(|| undname::msvc(&raw).or_else(|| super::super::debug::demangle(&raw)).unwrap_or_else(|| raw[4..].trim_end_matches('@').to_string()))
}

/// A name that ends, of characters that a linker writes. Read in pieces, as most are short.
fn text(read: &dyn Fn(u64, &mut [u8]) -> usize, va: u64, end: u64) -> Option<String> {
    let mut out = vec![];
    while out.len() < NAME {
        let mut b = [0; 64];
        let at = va.wrapping_add(out.len() as u64);
        let n = b.len().min(NAME - out.len()).min(end.saturating_sub(at) as usize);
        let n = read(at, &mut b[..n]).min(n);
        let len = b[..n].iter().position(|c| *c == 0);
        let new = &b[..len.unwrap_or(n)];
        if n == 0 || !new.iter().all(|c| (0x20..0x7F).contains(c)) {
            return None;
        }
        out.extend(new);
        if len.is_some() {
            return String::from_utf8(out).ok();
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: u64 = 0x3000;

    /// A module with one class whose table is at +100.
    fn module(base: u64, ptr: u8, raw: &str) -> Vec<u8> {
        let mut m = vec![0u8; SIZE as usize];
        let wide = ptr == 8;
        let to = |at: u32| if wide { at } else { base as u32 + at };
        let mut put = |at: usize, b: &[u8]| m[at..at + b.len()].copy_from_slice(b);
        put(0x100 - ptr as usize, &(base + 0x200).to_le_bytes()[..ptr as usize]);
        let locator = [wide as u32, 0, 0, to(0x400), to(0x300), 0x200];
        locator.iter().take(if wide { 6 } else { 5 }).enumerate().for_each(|(i, v)| put(0x200 + i * 4, &v.to_le_bytes()));
        [0u32, 0, 1, to(0x320)].iter().enumerate().for_each(|(i, v)| put(0x300 + i * 4, &v.to_le_bytes()));
        put(0x400 + 2 * ptr as usize, raw.as_bytes());
        m
    }
    fn reader(base: u64, m: &[u8]) -> impl Fn(u64, &mut [u8]) -> usize {
        move |va, out| {
            let Some(from) = va.checked_sub(base).and_then(|at| m.get(at as usize..)) else { return 0 };
            let n = from.len().min(out.len());
            out[..n].copy_from_slice(&from[..n]);
            n
        }
    }

    #[test]
    fn the_class_of_an_object_is_read_from_the_program() {
        for (base, ptr) in [(0x7FF6_1234_0000, 8), (0x40_0000, 4)] {
            let of = |m: &[u8], at| class(&reader(base, m), base + at, base, SIZE, ptr);
            let m = module(base, ptr, ".?AVPlayer@game@@");
            assert_eq!(of(&m, 0x100).as_deref(), Some("game::Player"), "{ptr}");
            assert_eq!([of(&m, 0x108), of(&m, 0x101), of(&m, 0), of(&m, SIZE), of(&m, u64::MAX - base)], [const { None }; 5]);
            assert_eq!(of(&module(base, ptr, ".?AUBoss@@"), 0x100).as_deref(), Some("Boss"));
            let template = of(&module(base, ptr, ".?AV?$Pool@UBoss@@$03@@"), 0x100).unwrap();
            assert!(template.starts_with("Pool<") && template.contains("Boss"), "{template}");
            // Each thing that does not fit is enough to doubt all of it.
            let wrong = |at: usize, v: u32| {
                let mut m = module(base, ptr, ".?AVPlayer@@");
                m[at..at + 4].copy_from_slice(&v.to_le_bytes());
                of(&m, 0x100)
            };
            assert_eq!([wrong(0x200, 7), wrong(0x204, 0x10), wrong(0x208, LARGE), wrong(0x20C, u32::MAX - 8), wrong(0x210, 0x3000_0000), wrong(0x300, 1), wrong(0x304, 8), wrong(0x308, 0)], [const { None }; 8], "{ptr}");
            assert_eq!(wrong(0x214, 0x204).is_none(), ptr == 8, "only there does it say where it is");
            assert_eq!([of(&module(base, ptr, ".?AXPlayer@@"), 0x100), of(&module(base, ptr, ".?AVPl\u{7}yer@@"), 0x100), of(&module(base, ptr, ""), 0x100)], [const { None }; 3]);
            let long = format!(".?AV{}@@", "x".repeat(NAME));
            assert_eq!(of(&module(base, ptr, &long), 0x100), None);
        }
        // The module is somewhere else than its size says.
        let m = module(0x40_0000, 4, ".?AVPlayer@@");
        assert_eq!(class(&reader(0x40_0000, &m), 0x40_0100, 0x40_0000, 0x180, 4), None);
        assert_eq!(class(&reader(0x40_0000, &m), 0x40_0100, 0x40_0000, SIZE, 3), None);
    }

    /// Whatever is in memory, it is an answer or none, and costs little.
    #[test]
    fn garbage_is_survived() {
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for round in 0..4000 {
            let ptr = if round % 2 == 0 { 8 } else { 4 };
            let base = if round % 5 == 0 { u64::MAX - 0x2FFF } else { 0x40_0000 };
            let mut m = if round % 3 == 0 { (0..SIZE).map(|_| next() as u8).collect() } else { module(base, ptr, ".?AVPlayer@@") };
            for _ in 0..next() % 6 {
                let at = [0xF8, 0xFC, 0x200, 0x20C, 0x210, 0x300, 0x400][next() as usize % 7] + next() as usize % 24;
                m[at] = next() as u8;
            }
            let bytes = std::cell::Cell::new(0);
            let inner = reader(base, &m);
            let read = |va: u64, out: &mut [u8]| {
                bytes.set(bytes.get() + out.len());
                // Memory that ends in the middle.
                inner(va, out).min(if round % 7 == 0 { 40 } else { usize::MAX })
            };
            class(&read, base + 0x100, base, SIZE, ptr);
            assert!(bytes.get() < NAME + 256);
        }
    }
}
