//! Which exports a table of pointers leads to.
use std::{
    collections::HashMap,
    ops::Range,
};

type Read<'a> = &'a dyn Fn(u64, &mut [u8]) -> usize;

/// What a loaded module offers. Those that it only passes on have an entry of their own, with the
/// name of this module and the base of the one that has them.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Exports {
    pub module: String,
    pub base: u64,
    /// Sorted by rva.
    pub names: Vec<(u32, String)>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Import {
    /// Address of the pointer.
    pub slot: u64,
    pub module: String,
    pub name: String,
}

/// A program can write its own table, and must not keep us busy with it. Real ones are smaller, have no
/// more names than their 16-bit numbers can tell apart, and none that is longer.
const TABLE: u32 = 32 << 20;
const NAMES: u32 = 1 << 16;
const NAME: usize = 4096;
const CHUNK: usize = 1 << 20;

/// What the modules in a program's memory offer, by name and base.
pub fn exports(memory: Read, modules: &[(String, u64)]) -> Vec<Exports> {
    let mut passed: Vec<(usize, String, String)> = vec![];
    let mut out: Vec<Exports> = vec![];
    for (i, (module, base)) in modules.iter().enumerate() {
        let mut names = table(memory, *base).unwrap_or_default();
        names.retain(|(_, name, to)| {
            if let Some(to) = to {
                passed.push((i, name.clone(), to.clone()));
            }
            to.is_none()
        });
        let mut names: Vec<_> = names.into_iter().map(|n| (n.0, n.1)).collect();
        names.sort();
        out.push(Exports { module: module.clone(), base: *base, names });
    }
    let own: Vec<HashMap<&str, u32>> = out.iter().map(|e| e.names.iter().map(|n| (&*n.1, n.0)).collect()).collect();
    let onward: HashMap<(usize, &str), &str> = passed.iter().map(|(i, name, to)| ((*i, &**name), &**to)).collect();
    // Names like `api-ms-win-core-heap-l1-1-0` stand for a module that only the loader knows. It is the
    // one that really has the export, most often one of these two.
    let mut any: Vec<usize> = (0..modules.len()).collect();
    any.sort_by_key(|i| !["kernelbase.dll", "ucrtbase.dll"].iter().any(|n| modules[*i].0.eq_ignore_ascii_case(n)));
    let find = |to: &str| {
        let mut to = to;
        // One can lead to the next, and in a broken module around in a circle.
        for _ in 0..8 {
            let (library, name) = to.rsplit_once('.')?;
            let has = |i: &usize| own[*i].get(name).map(|rva| (*i, *rva));
            let named = |n: &str| n.len() == library.len() + 4 && n.is_char_boundary(library.len()) && n[..library.len()].eq_ignore_ascii_case(library);
            let Some(i) = modules.iter().position(|m| named(&m.0)) else { return any.iter().find_map(has) };
            match has(&i) {
                Some(found) => return Some(found),
                None => to = onward.get(&(i, name))?,
            }
        }
        None
    };
    let mut more: HashMap<(usize, usize), Vec<(u32, String)>> = HashMap::new();
    for (i, name, to) in &passed {
        if let Some((there, rva)) = find(to) {
            more.entry((*i, there)).or_default().push((rva, name.clone()));
        }
    }
    let mut more: Vec<_> = more.into_iter().collect();
    more.sort();
    drop((own, onward));
    out.extend(more.into_iter().map(|((i, there), mut names)| {
        names.sort();
        Exports { module: modules[i].0.clone(), base: modules[there].1, names }
    }));
    out
}

/// Rva and name of each export of the module at `base`, and where it is passed on to.
fn table(memory: Read, base: u64) -> Option<Vec<(u32, String, Option<String>)>> {
    let u32 = |rva: u32| {
        let mut b = [0; 4];
        (memory(base.wrapping_add(rva as u64), &mut b) == 4).then(|| u32::from_le_bytes(b))
    };
    let optional = u32(0x3C)?.checked_add(24)?;
    let directory = optional.checked_add(if u32(optional)? as u16 == 0x20B { 112 } else { 96 })?;
    let (start, size) = (u32(directory)?, u32(directory + 4)?);
    let mut b = vec![0; Some(size).filter(|s| (40..TABLE).contains(s))? as usize];
    // What cannot be read stays zero, and gives no names.
    memory(base.wrapping_add(start as u64), &mut b);
    let value = |list: u32, index: u32, len: usize| b.get(list.checked_sub(start)? as usize + index as usize * len..)?.get(..len);
    let word = |list: u32, index: u32| value(list, index, 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()));
    let text = |at: u32| {
        let b = b.get(at.checked_sub(start)? as usize..)?;
        let len = b.iter().take(NAME).position(|b| *b == 0)?;
        std::str::from_utf8(&b[..len]).ok().filter(|t| !t.is_empty()).map(String::from)
    };
    let [count, functions, names, ordinals] = [6, 7, 8, 9].map(|i| word(start, i));
    let (functions, names, ordinals) = (functions?, names?, ordinals?);
    let one = |i: u32| {
        let ordinal = value(ordinals, i, 2).map(|b| u16::from_le_bytes([b[0], b[1]]))?;
        let rva = word(functions, ordinal.into())?;
        // Inside of the table there is no code, but the name of the export that takes its place.
        let to = rva.checked_sub(start).filter(|at| *at < size);
        Some((rva, text(word(names, i)?)?, if to.is_some() { Some(text(rva)?) } else { None }))
    };
    Some((0..count?.min(NAMES)).filter_map(one).collect())
}

/// The pointers in `slots` that lead to an export, with its name.
///
/// Many functions go by several names, and a module can pass on what another has. Pointers side by side
/// come from one module as a rule, so each run of them gets names from the one that most of them share.
pub fn name(memory: Read, modules: &[Exports], slots: Range<u64>, bits: u32) -> Vec<Import> {
    let size = bits as usize / 8;
    let mut places: HashMap<u64, Vec<(u32, u32)>> = HashMap::new();
    let (mut lowest, mut highest) = (u64::MAX, 0);
    for (e, i) in modules.iter().zip(0..) {
        for ((rva, _), k) in e.names.iter().zip(0..) {
            let va = e.base.wrapping_add(*rva as u64);
            (lowest, highest) = (lowest.min(va), highest.max(va));
            places.entry(va).or_default().push((i, k));
        }
    }
    let mut found: Vec<(u64, &Vec<(u32, u32)>)> = vec![];
    let mut at = slots.start.next_multiple_of(size as u64);
    let mut b = vec![0; CHUNK];
    while at < slots.end {
        let want = CHUNK.min((slots.end - at) as usize);
        let n = memory(at, &mut b[..want]);
        for (c, slot) in b[..n].chunks_exact(size).zip((at..).step_by(size)) {
            let mut v = [0; 8];
            v[..size].copy_from_slice(c);
            let v = u64::from_le_bytes(v);
            if (lowest..=highest).contains(&v) && let Some(p) = places.get(&v) {
                found.push((slot, p));
            }
        }
        at += n as u64;
        if n < want {
            // Something is missing here. Go on behind the page.
            at = (at | 0xFFF) + 1;
        }
    }
    let near = |a: &(u64, _), b: &(u64, _)| b.0 - a.0 <= 2 * size as u64;
    if size == 4 {
        // Any number can be the address of something there. Two in a row are no accident.
        let alone = |i: usize| (i == 0 || !near(&found[i - 1], &found[i])) && found.get(i + 1).is_none_or(|n| !near(&found[i], n));
        let keep: Vec<bool> = (0..found.len()).map(|i| !alone(i)).collect();
        let mut keep = keep.into_iter();
        found.retain(|_| keep.next().unwrap());
    }
    let mut out = vec![];
    for run in found.chunk_by(|a, b| b.0 - a.0 == size as u64) {
        let mut votes: HashMap<&str, usize> = HashMap::new();
        for (_, all) in run {
            let mut of: Vec<&str> = all.iter().map(|p| &*modules[p.0 as usize].module).collect();
            of.sort_unstable();
            of.dedup();
            of.into_iter().for_each(|m| *votes.entry(m).or_default() += 1);
        }
        out.extend(run.iter().map(|(slot, all)| {
            // The first of those that are alike, so that the answer is always the same.
            let (m, k) = all.iter().rev().max_by_key(|p| votes[&*modules[p.0 as usize].module]).unwrap();
            let m = &modules[*m as usize];
            Import { slot: *slot, module: m.module.clone(), name: m.names[*k as usize].1.clone() }
        }));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pieces of memory that the test makes.
    fn read(pieces: &[(u64, Vec<u8>)]) -> impl Fn(u64, &mut [u8]) -> usize {
        move |va, out| {
            let Some((at, b)) = pieces.iter().find(|p| (p.0..p.0 + p.1.len() as u64).contains(&va)) else { return 0 };
            let from = &b[(va - at) as usize..];
            let n = from.len().min(out.len());
            out[..n].copy_from_slice(&from[..n]);
            n
        }
    }

    /// Headers and a table of exports, each with an rva or the name of what it stands for.
    fn module(names: &[(&str, Result<u32, &str>)]) -> Vec<u8> {
        let mut b = vec![0; 0x1000];
        let n = names.len() as u32;
        let (functions, list, ordinals) = (0x228, 0x228 + n * 4, 0x228 + n * 8);
        let mut text = ordinals + n * 2;
        let mut put = |at: u32, v: &[u8]| b[at as usize..at as usize + v.len()].copy_from_slice(v);
        put(0x3C, &0x40u32.to_le_bytes());
        put(0x58, &0x20Bu16.to_le_bytes());
        for (at, v) in [(0x58 + 112, 0x200), (0x58 + 116, 0xE00), (0x218, n), (0x21C, functions), (0x220, list), (0x224, ordinals)] {
            put(at, &u32::to_le_bytes(v));
        }
        for ((name, to), i) in names.iter().zip(0..) {
            put(list + i * 4, &text.to_le_bytes());
            put(ordinals + i * 2, &(i as u16).to_le_bytes());
            put(text, name.as_bytes());
            text += name.len() as u32 + 1;
            let rva = to.unwrap_or(text);
            put(functions + i * 4, &rva.to_le_bytes());
            if let Err(to) = to {
                put(text, to.as_bytes());
                text += to.len() as u32 + 1;
            }
        }
        b
    }

    #[test]
    fn pointers_get_the_name_their_neighbours_share() {
        let modules = [("ntdll.dll", 0x10_0000), ("KERNEL32.DLL", 0x20_0000), ("kernelbase.dll", 0x30_0000)].map(|(n, b)| (n.to_string(), b));
        let ptr = |bits: u32, v: &[u64]| v.iter().flat_map(|v| v.to_le_bytes()[..bits as usize / 8].to_vec()).collect::<Vec<u8>>();
        let heap = 0x10_1000u64;
        let slots = [0x20_2000, heap, 0x30_3000, 0, heap, 0x10_1100, 0, 0x7777_0000, 0, 0, 0, 0x10_1100, 0, 0, 0, 0x20_2000];
        for bits in [64, 32] {
            let memory = [
                (0x10_0000, module(&[("RtlAllocateHeap", Ok(0x1000)), ("RtlZero", Ok(0x1100))])),
                (0x20_0000, module(&[("CreateFileW", Ok(0x2000)), ("Around", Err("KERNEL32.Around")), ("HeapAlloc", Err("NTDLL.RtlAllocateHeap")), ("Sleep", Err("api-ms-win-core-synch-l1-2-0.Sleep"))])),
                (0x30_0000, module(&[("Sleep", Ok(0x3000))])),
                (0x40_0000, ptr(bits, &slots)),
            ];
            let read = read(&memory);
            let all = exports(&read, &modules);
            assert_eq!(all.len(), 5);
            assert_eq!(all[3], Exports { module: "KERNEL32.DLL".into(), base: 0x10_0000, names: vec![(0x1000, "HeapAlloc".into())] });
            let size = bits as u64 / 8;
            let found = name(&read, &all, 0x40_0000..0x40_0000 + slots.len() as u64 * size, bits);
            let short: Vec<_> = found.iter().map(|i| ((i.slot - 0x40_0000) / size, &*i.module, &*i.name)).collect();
            let mut want = vec![(0, "KERNEL32.DLL", "CreateFileW"), (1, "KERNEL32.DLL", "HeapAlloc"), (2, "KERNEL32.DLL", "Sleep"), (4, "ntdll.dll", "RtlAllocateHeap"), (5, "ntdll.dll", "RtlZero")];
            if bits == 64 {
                // Alone in 32 bits they could be any number.
                want.extend([(11, "ntdll.dll", "RtlZero"), (15, "KERNEL32.DLL", "CreateFileW")]);
            }
            assert_eq!(short, want, "{bits}");
        }
    }

    #[test]
    fn broken_tables_give_nothing() {
        let mut b = module(&[("a", Ok(0x1000))]);
        for at in 0x200..0x230 {
            let old = std::mem::replace(&mut b[at], 0xFF);
            let pieces = [(0x10_0000, b.clone())];
            exports(&read(&pieces), &[("a.dll".into(), 0x10_0000)]);
            b[at] = old;
        }
        assert!(exports(&|_, _| 0, &[("a.dll".into(), 0x10_0000)])[0].names.is_empty());
    }
}
