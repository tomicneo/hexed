//! A file from a module in memory, such as one that has unpacked itself.
use super::imports::Import;
use std::{collections::BTreeMap, ops::Range};

const DESCRIPTOR: u32 = 20;
/// More than any program has, and a limit for tables that a program has made up.
const MANY: u32 = 1 << 14;
const WRITE: u32 = 0x8000_0000;

/// A module under repair. Everything in it is by rva.
struct Module {
    bytes: Vec<u8>,
    optional: u32,
    wide: bool,
}

impl Module {
    fn get<const N: usize>(&self, at: u32) -> Option<[u8; N]> {
        self.bytes.get(at as usize..)?.first_chunk().copied()
    }
    fn u16(&self, at: u32) -> Option<u16> {
        self.get(at).map(u16::from_le_bytes)
    }
    fn u32(&self, at: u32) -> Option<u32> {
        self.get(at).map(u32::from_le_bytes)
    }
    fn pointer(&self, at: u32) -> Option<u64> {
        if self.wide { self.get(at).map(u64::from_le_bytes) } else { self.u32(at).map(u64::from) }
    }
    fn put(&mut self, at: u32, b: &[u8]) {
        if let Some(to) = self.bytes.get_mut(at as usize..at as usize + b.len()) {
            to.copy_from_slice(b);
        }
    }
    fn put32(&mut self, at: u32, v: u32) {
        self.put(at, &v.to_le_bytes());
    }
    fn size(&self) -> u32 {
        if self.wide { 8 } else { 4 }
    }
    /// Where a data directory is described.
    fn directory(&self, index: u32) -> u32 {
        self.optional + if self.wide { 112 } else { 96 } + index * 8
    }
    fn text(&self, at: u32) -> bool {
        let b = self.bytes.get(at as usize..).unwrap_or_default();
        b.iter().take(512).position(|b| *b == 0).is_some_and(|n| n > 0 && b[..n].iter().all(u8::is_ascii_graphic))
    }

    /// The pointers of an import descriptor, if the file still says what each of them is for.
    fn intact(&self, descriptor: u32) -> Option<(u32, u32, u32)> {
        let [names, module, slots] = [0, 12, 16].map(|at| self.u32(descriptor + at));
        let (names, module, slots) = (names.filter(|n| *n != 0)?, module?, slots.filter(|s| *s != 0)?);
        let ordinal = 1 << (self.size() * 8 - 1);
        let mut count = 0;
        loop {
            let v = self.pointer(names.checked_add(count * self.size())?)?;
            if v == 0 {
                return (count > 0 && self.text(module)).then_some((names, slots, count));
            }
            let named = || u32::try_from(v).ok().and_then(|at| at.checked_add(2)).is_some_and(|at| self.text(at));
            if count == MANY || v & ordinal == 0 && !named() {
                return None;
            }
            count += 1;
        }
    }
}

/// `module` is the memory as mapped at `base`. `entry` replaces the entry point, as an rva.
///
/// The file has the bytes where the module has them in memory, so that every address in it holds, also
/// the absolute ones: it asks to be loaded at `base`. What the module still says about its imports stays
/// as it is. `imports` are added where that is not enough, behind the last section.
pub fn file(module: &[u8], base: u64, imports: &[Import], entry: Option<u32>) -> Result<Vec<u8>, String> {
    let gone = "The headers of this module are damaged";
    let mut m = Module { bytes: module.to_vec(), optional: 0, wide: false };
    let pe = m.u32(0x3C).filter(|pe| m.u16(0) == Some(0x5A4D) && *pe < 1 << 28 && m.u32(*pe) == Some(0x4550)).ok_or(gone)?;
    m.optional = pe + 24;
    m.wide = match m.u16(m.optional) {
        Some(0x20B) => true,
        Some(0x10B) => false,
        _ => return Err(gone.into()),
    };
    let sections = m.u16(pe + 6).ok_or(gone)?.min(96) as u32;
    let table = m.optional + m.u16(pe + 20).ok_or(gone)? as u32;
    let align = m.u32(m.optional + 32).filter(|a| a.is_power_of_two()).unwrap_or(0x1000).max(0x1000);
    let len = u32::try_from(module.len()).map_err(|_| "This module is too large")?;

    // Every section is in the file where it is in memory.
    let mut last = None;
    for at in (0..sections).map(|i| table + i * 40) {
        let (Some(size), Some(start), Some(raw)) = (m.u32(at + 8), m.u32(at + 12), m.u32(at + 16)) else { return Err(gone.into()) };
        let size = if size == 0 { raw } else { size };
        let size = size.checked_next_multiple_of(0x1000).unwrap_or(u32::MAX).min(len.saturating_sub(start));
        m.put32(at + 16, size);
        m.put32(at + 20, if size == 0 { 0 } else { start });
        if start <= len && last.is_none_or(|(_, s)| s <= start) {
            last = Some((at, start));
        }
    }
    if m.wide {
        m.put(m.optional + 24, &base.to_le_bytes());
    } else {
        m.put32(m.optional + 28, base as u32);
    }
    if let Some(e) = entry {
        m.put32(m.optional + 16, e);
    }
    // A signature is outside of the mapped part, and imports that were bound before are not any more.
    for index in [4, 11] {
        m.put(m.directory(index), &[0; 8]);
    }

    // The PDB is found through a place in the file.
    if let (Some(at), Some(size)) = (m.u32(m.directory(6)).filter(|at| *at != 0), m.u32(m.directory(6) + 4)) {
        for entry in (0..size.min(0x1000) / 28).filter_map(|i| at.checked_add(i * 28)) {
            if let Some(data) = entry.checked_add(28).and(m.u32(entry + 20)).filter(|data| *data != 0) {
                m.put32(entry + 24, data);
            }
        }
    }

    // What the module says itself comes first: names, and numbers that no table of exports tells.
    let old = m.u32(m.directory(1)).filter(|t| *t != 0);
    let mut kept = vec![];
    let mut covered: Vec<Range<u32>> = vec![];
    for at in old.into_iter().flat_map(|t| (0..MANY).map_while(move |i| t.checked_add(i * DESCRIPTOR))) {
        let Some(d) = m.get::<20>(at).filter(|d| d[12..16] != [0; 4]) else { break };
        let Some((names, slots, count)) = m.intact(at) else { continue };
        kept.push(d);
        for i in 0..count * m.size() / 4 {
            // As it is in a file: the pointers are found when it is loaded.
            let v = m.u32(names + i * 4).unwrap_or(0);
            m.put32(slots.saturating_add(i * 4), v);
        }
        covered.push(slots..slots.saturating_add(count * m.size()));
    }
    let mut new: BTreeMap<u32, &Import> = imports.iter().filter_map(|i| Some((u32::try_from(i.slot.checked_sub(base)?).ok().filter(|s| *s < len)?, i))).collect();
    new.retain(|slot, _| !covered.iter().any(|c| c.contains(slot)));
    // One pointer on its own in writable memory is a variable, in which the program keeps what it has
    // asked for.
    let near = 2 * m.size();
    let writable = |slot: u32| (0..sections).map(|i| table + i * 40).any(|at| m.u32(at + 36).is_some_and(|f| f & WRITE != 0) && m.u32(at + 12).zip(m.u32(at + 16)).is_some_and(|(start, size)| slot.wrapping_sub(start) < size));
    let alone = |slot: u32| new.range(slot.saturating_sub(near)..=slot.saturating_add(near)).count() == 1;
    let variables: Vec<u32> = new.keys().copied().filter(|s| alone(*s) && writable(*s)).collect();
    new.retain(|slot, _| !variables.contains(slot));
    let Some((header, start)) = last.filter(|_| !new.is_empty()) else { return Ok(m.bytes) };

    // One descriptor for every row of pointers into one module.
    let new: Vec<_> = new.into_iter().collect();
    let size = m.size();
    let runs: Vec<_> = new.chunk_by(|a, b| b.0 - a.0 == size && a.1.module == b.1.module).collect();
    let from = len.next_multiple_of(align);
    let mut out = vec![0; (kept.len() + runs.len() + 1) * DESCRIPTOR as usize];
    for (i, d) in kept.iter().enumerate() {
        out[i * DESCRIPTOR as usize..][..DESCRIPTOR as usize].copy_from_slice(d);
    }
    let directory = out.len() as u32;
    for (run, i) in runs.iter().zip(kept.len()..) {
        let names = out.len().next_multiple_of(8);
        out.resize(names + (run.len() + 1) * size as usize, 0);
        let module = from + out.len() as u32;
        out.extend(run[0].1.module.bytes().chain([0]));
        for (k, (slot, import)) in run.iter().enumerate() {
            // An even place, with a hint that nobody needs in front.
            out.resize(out.len().next_multiple_of(2) + 2, 0);
            let at = from + out.len() as u32 - 2;
            out.extend(import.name.bytes().chain([0]));
            let field = &(at as u64).to_le_bytes()[..size as usize];
            out[names + k * size as usize..][..size as usize].copy_from_slice(field);
            m.put(*slot, field);
        }
        let d = i * DESCRIPTOR as usize;
        for (at, v) in [(0, from + names as u32), (12, module), (16, run[0].0)] {
            out[d + at..d + at + 4].copy_from_slice(&v.to_le_bytes());
        }
    }
    out.resize(out.len().next_multiple_of(0x1000), 0);
    let end = from.checked_add(out.len() as u32).ok_or("This module is too large")?;
    for at in (0..sections).map(|i| table + i * 40) {
        // The loader writes the pointers, wherever they are.
        let (Some(start), Some(size), Some(flags)) = (m.u32(at + 12), m.u32(at + 16), m.u32(at + 36)) else { continue };
        if new.iter().any(|n| (start..start.saturating_add(size)).contains(&n.0)) {
            m.put32(at + 36, flags | WRITE);
        }
    }
    m.put32(header + 8, end - start);
    m.put32(header + 16, end - start);
    m.put32(header + 20, start);
    m.put32(m.optional + 56, end.next_multiple_of(align));
    let at = m.directory(1);
    m.put32(at, from);
    m.put32(at + 4, directory);
    m.bytes.resize(from as usize, 0);
    m.bytes.extend(out);
    Ok(m.bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{core::buffer::Snapshot, re::{image::{parse, tests::own_binary}, version::Mapped}};
    use goblin::pe::PE;

    /// Our own binary as it lies in memory at `base`, next to its file.
    #[cfg(windows)]
    fn loaded(base: u64) -> (Vec<u8>, Vec<u8>) {
        let b = own_binary();
        let snap = Snapshot::from_vec(b.clone());
        let mapped = Mapped::new(&snap, &parse(&b).unwrap());
        let pe = PE::parse(&b).unwrap();
        let mut m = vec![0; pe.header.optional_header.unwrap().windows_fields.size_of_image as usize];
        for (rva, len) in pe.sections.iter().map(|s| (s.virtual_address, s.virtual_size)).chain([(0, 0x400)]) {
            m[rva as usize..][..len as usize].copy_from_slice(&mapped.bytes(rva, len as usize, base));
        }
        // The loader has put the pointers in place.
        for i in pe.imports.iter() {
            m[i.offset..i.offset + 8].copy_from_slice(&(base + 0x1_0000_0000 + i.rva as u64).to_le_bytes());
        }
        (b, m)
    }

    fn imports(b: &[u8]) -> Vec<(String, String, usize)> {
        let mut v: Vec<_> = PE::parse(b).unwrap().imports.iter().map(|i| (i.dll.to_ascii_lowercase(), i.name.to_string(), i.offset)).collect();
        v.sort();
        v
    }

    #[cfg(windows)]
    #[test]
    fn a_module_becomes_a_file() {
        let base = 0x7FF7_0000_0000;
        let (original, module) = loaded(base);
        let b = file(&module, base, &[], Some(0x1234)).unwrap();
        let pe = PE::parse(&b).unwrap();
        assert_eq!((pe.image_base, pe.entry, b.len()), (base, 0x1234, module.len()));
        assert_eq!(imports(&b), imports(&original));
        // What identifies the build is as it was.
        let build = |b: &[u8]| parse(b).unwrap().build;
        assert_eq!(build(&b), build(&original));
        // The bytes are where they are in memory.
        let text = pe.sections.iter().find(|s| s.name().unwrap() == ".text").unwrap();
        assert_eq!(text.pointer_to_raw_data, text.virtual_address);

        // The same without the names, and with what the pointers were found to be.
        let mut bare = module.clone();
        let old = PE::parse(&original).unwrap();
        let optional = u32::from_le_bytes(original[0x3C..0x40].try_into().unwrap()) as usize + 24;
        bare[optional + 112 + 8..][..8].fill(0);
        let named: Vec<Import> = old.imports.iter().filter(|i| !i.name.starts_with("ORDINAL")).map(|i| Import { slot: base + i.offset as u64, module: i.dll.into(), name: i.name.to_string() }).collect();
        assert!(named.len() > 50);
        let b = file(&bare, base, &named, None).unwrap();
        let mut want: Vec<_> = named.iter().map(|i| (i.module.to_ascii_lowercase(), i.name.clone(), (i.slot - base) as usize)).collect();
        want.sort();
        assert_eq!(imports(&b), want);
        assert_eq!(PE::parse(&b).unwrap().entry, old.entry);

        // A pointer elsewhere joins those the module tells about.
        let more = [Import { slot: base + text.virtual_address as u64 + 8, module: "extra.dll".into(), name: "Extra".into() }];
        let b = file(&module, base, &more, None).unwrap();
        let mut want = imports(&original);
        want.push(("extra.dll".into(), "Extra".into(), text.virtual_address as usize + 8));
        want.sort();
        assert_eq!(imports(&b), want);

        // In data it is one that the program has looked up itself.
        let data = pe.sections.iter().find(|s| s.name().unwrap() == ".data").unwrap().virtual_address as u64;
        let own = [Import { slot: base + data + 8, module: "extra.dll".into(), name: "Extra".into() }];
        assert_eq!(imports(&file(&module, base, &own, None).unwrap()), imports(&original));
    }

    #[cfg(windows)]
    #[test]
    fn damage_is_no_crash() {
        assert!(file(b"MZ", 0, &[], None).is_err());
        assert!(file(&[], 0, &[], None).is_err());
        let (_, mut m) = loaded(0x1_4000_0000);
        let slot = [Import { slot: 0x1_4000_2000, module: "a.dll".into(), name: "a".into() }];
        for at in 0..0x400 {
            let old = std::mem::replace(&mut m[at], 0xFF);
            if at % 7 == 0 {
                let _ = file(&m, 0x1_4000_0000, &slot, None);
            }
            m[at] = old;
        }
        let _ = file(&m[..0x500], 0x1_4000_0000, &slot, None);
    }
}
