//! Find code and data that refers to an address, without a full analysis pass.
use super::{
    disasm::{self, bitness, x86_target},
    image::{Arch, Image, Section},
    evidence,
    seen::{self, Build, Data, Print, Seen, Store, Use},
};
use crate::core::{buffer::Snapshot, jobs::Token};
use iced_x86::{Decoder, DecoderOptions, FlowControl};
use rayon::prelude::*;
use std::{collections::BTreeMap, ops::Range, sync::Arc};

#[derive(Clone, Default, Debug, PartialEq)]
pub struct Xref {
    pub offset: u64,
    pub va: u64,
    pub len: u64,
    /// Instruction text, or `pointer` for data.
    pub text: String,
    pub code: bool,
    /// How often it was seen to happen. 0 for what was only found by reading the code.
    pub seen: u32,
    /// Whether it writes there, when that is known.
    pub write: Option<bool>,
    /// The instruction has run.
    pub ran: bool,
}

/// What references are wanted to: a place in one build of a file.
#[derive(Clone, PartialEq, Debug)]
pub struct Aim {
    pub build: Build,
    pub rva: Range<u32>,
}

/// What was found by reading the code, with what was seen while it ran: one row for each place, in
/// order. Called when the search for references is done, with the bytes and image it was made on.
pub fn merged(mut found: Vec<Xref>, snap: &Snapshot, image: &Arc<Image>, store: &Store, aim: &Aim) -> Vec<Xref> {
    let Some(seen) = store.get(&aim.build) else { return found };
    let read = |rva: u64, out: &mut [u8]| evidence::bytes(image, snap, image.base.wrapping_add(rva), out);
    let holds = |rva: u32, p: &Print| store.holds(&aim.build, rva, p, image.base, &read);
    let mut rows: BTreeMap<u32, (u32, Option<bool>)> = BTreeMap::new();
    for (&rva, c) in &seen.code {
        // A function that was logged where it begins goes to itself, which is no reference.
        let went = c.to.iter().filter(|t| t.build == 0 && t.rva != rva && aim.rva.contains(&t.rva)).map(|t| t.hits);
        let used = |u: &&Use| matches!(u.data, Data::Module { build: 0, rva } if rva < aim.rva.end && rva.saturating_add(u.size as u32) > aim.rva.start);
        let hits = went.chain(c.uses.iter().filter(used).map(|u| u.hits)).fold(0, u32::saturating_add);
        if hits > 0 && holds(rva, &c.print) {
            rows.insert(rva, (hits, c.uses.iter().filter(used).map(|u| u.write).reduce(|a, b| a | b)));
        }
    }
    for x in found.iter_mut().filter(|x| x.code) {
        let Some(rva) = x.va.checked_sub(image.base).and_then(|d| u32::try_from(d).ok()) else { continue };
        let code = seen.code.get(&rva).filter(|c| holds(rva, &c.print));
        // A branch counts how often it was taken, which is to the only place it can go to.
        (x.seen, x.write) = rows.remove(&rva).unwrap_or((code.map_or(0, |c| c.taken), None));
        x.ran = code.is_some_and(|c| c.hits > 0) || block_ran(seen, rva, image, &read, &holds);
    }
    let mode = disasm::Mode { arch: image.arch, thumb: false };
    for (rva, (hits, write)) in rows {
        let va = image.base.wrapping_add(rva as u64);
        let Some(offset) = image.va_to_offset(va) else { continue };
        let Some(i) = disasm::disassemble(snap, Some(image), mode, offset, 1).into_iter().next() else { continue };
        found.push(Xref { offset, va, len: i.len as u64, text: i.text(), code: true, seen: hits, write, ran: true });
    }
    found.sort_by_key(|x| (x.offset, !x.code));
    found
}

/// Whether the block with this instruction in it ran, when code runs straight from its start to here.
/// A call on the way may not have come back.
fn block_ran(seen: &Seen, rva: u32, image: &Image, read: seen::Read, holds: &dyn Fn(u32, &Print) -> bool) -> bool {
    let Some((&start, _)) = seen.marks.range(rva.saturating_sub(4096)..=rva).next_back().filter(|(at, m)| m.ran != 0 && holds(**at, &m.print)) else { return false };
    let mut b = vec![0; (rva - start) as usize + 15];
    let n = read(start as u64, &mut b);
    let mut d = Decoder::with_ip(bitness(image.arch), &b[..n], start as u64, DecoderOptions::NONE);
    while d.ip() < rva as u64 {
        let i = d.decode();
        if i.is_invalid() || i.flow_control() != FlowControl::Next {
            return false;
        }
    }
    d.ip() == rva as u64
}

const CHUNK: usize = 256 << 10;
/// Bytes to read past a chunk: `adrp` is completed up to six instructions later.
const AFTER: usize = 28;

pub fn find(snap: &Snapshot, image: &Arc<Image>, target: u64, token: &Token) -> Vec<Xref> {
    token.set_total(image.sections.iter().map(|s| s.size).sum());
    let jobs: Vec<(&Section, u64)> = image.sections.iter().filter(|s| s.va != 0).flat_map(|s| (0..s.size).step_by(CHUNK).map(move |o| (s, o))).collect();
    let mut out: Vec<Xref> = jobs
        .par_iter()
        .flat_map_iter(|(s, at)| {
            let mut out = vec![];
            if !token.cancelled() {
                let lead = (*at).min(16);
                let from = s.offset + at - lead;
                let b = snap.slice(from..(s.offset + at + (CHUNK + AFTER) as u64).min(s.offset + s.size));
                let va = s.va.wrapping_add(at - lead);
                let own = lead as usize..(lead as usize + CHUNK).min(b.len());
                if s.exec {
                    match image.arch {
                        Arch::X86 | Arch::X64 => x86(&b, va, own.clone(), image, target, &mut out),
                        Arch::Arm64 => arm64(&b, va, own.clone(), target, &mut out),
                        _ => {}
                    }
                }
                pointers(&b, va, own, image, target, &mut out);
                for x in &mut out {
                    x.offset = from + x.va.wrapping_sub(va);
                }
                token.advance(CHUNK as u64);
            }
            out
        })
        .collect();
    // An absolute operand inside an instruction is also a pointer; keep the instruction.
    out.sort_by_key(|x| (x.offset, !x.code));
    // Two fields of one instruction can lie in different chunks.
    out.dedup_by_key(|x| (x.offset, x.code));
    let mut end = 0;
    out.retain(|x| {
        let keep = x.code || x.offset >= end;
        if x.code {
            end = x.offset + x.len;
        }
        keep
    });
    let mode = disasm::Mode { arch: image.arch, thumb: false };
    out.iter_mut().filter(|x| x.code).take(5000).par_bridge().for_each(|x| {
        if let Some(i) = disasm::disassemble(snap, Some(image), mode, x.offset, 1).first() {
            x.text = i.text();
        }
    });
    out
}

fn pointers(b: &[u8], va: u64, own: std::ops::Range<usize>, image: &Image, target: u64, out: &mut Vec<Xref>) {
    let n = image.arch.ptr_size();
    if n == 4 && target > u32::MAX as u64 {
        return;
    }
    let mut needle = if image.big_endian { target.to_be_bytes()[8 - n..].to_vec() } else { target.to_le_bytes()[..n].to_vec() };
    needle.truncate(n);
    let finder = memchr::memmem::Finder::new(&needle);
    let mut at = 0;
    while let Some(i) = b.get(at..).and_then(|b| finder.find(b)) {
        let (i, here) = (at + i, va.wrapping_add((at + i) as u64));
        if own.contains(&i) {
            out.push(Xref { offset: 0, va: here, len: n as u64, text: "pointer".into(), code: false, seen: 0, write: None, ran: false });
        }
        // Zeroes let an address overlap itself. An aligned one is real even if it overlaps the
        // last, while unaligned ones are chance and would fill any run of zeroes.
        at = i + n - here as usize % n;
    }
}

/// Could one of the 32-bit fields starting in the first 64 bytes lead to a target `delta` bytes
/// from the start of the block, or hold its address `abs`? May say yes too often.
fn may_refer(block: &[u8; 67], delta: u32, abs: u32) -> bool {
    let mut any = false;
    // Every alignment on its own, which lets the compiler use vector instructions.
    for shift in 0..4 {
        let words = block[shift..].as_chunks::<4>().0;
        for (i, w) in words.iter().enumerate() {
            let raw = u32::from_le_bytes(*w);
            let after = delta.wrapping_sub(raw).wrapping_sub((shift + i * 4 + 4) as u32);
            any |= after <= 4 || raw == abs;
        }
    }
    any
}

/// Look for 32-bit fields that would reach `target`, then prove it by decoding.
fn x86(b: &[u8], va: u64, own: std::ops::Range<usize>, image: &Image, target: u64, out: &mut Vec<Xref>) {
    let is_prefix = |p: u8| matches!(p, 0x66 | 0xF2 | 0xF3 | 0xF0 | 0x2E | 0x3E) || (image.arch == Arch::X64 && p & 0xF0 == 0x40);
    let decodes = |start: usize, field: usize| -> Option<usize> {
        let mut d = Decoder::with_ip(bitness(image.arch), &b[start..], va.wrapping_add(start as u64), DecoderOptions::NONE);
        let i = d.decode();
        let end = start + i.len();
        (!i.is_invalid() && end >= field + 1 && x86_target(&i) == Some(target)).then_some(i.len())
    };
    // In 32-bit code the end of `call [address]` reads as `adc eax, address`. Code read from further up falls into
    // step with what is really there.
    let whole = |field: usize, start: usize, len: usize| {
        let mut votes = [0; 9];
        for from in field.saturating_sub(32)..field.saturating_sub(8) {
            let mut d = Decoder::with_ip(bitness(image.arch), &b[from..], va.wrapping_add(from as u64), DecoderOptions::NONE);
            let mut at = from;
            while from + d.position() < field {
                at = from + d.position();
                _ = d.decode();
            }
            votes[(field - at).min(8)] += 1;
        }
        let most = (1..=8.min(field)).filter(|k| votes[*k] > votes[field - start]).max_by_key(|k| votes[*k]);
        most.and_then(|k| Some((field - k, decodes(field - k, field)?))).unwrap_or((start, len))
    };
    let mut last = usize::MAX;
    for start in own.clone().step_by(64) {
        // Hardly any block has a field that leads to the target, and that takes no decoding to see.
        let delta = target.wrapping_sub(va.wrapping_add(start as u64));
        let short = (-128..192).contains(&(delta as i64));
        if !short && b.get(start..start + 67).is_some_and(|w| !may_refer(w.try_into().unwrap(), delta as u32, target as u32)) {
            continue;
        }
        for f in start.max(1)..(start + 64).min(own.end) {
            // rel8 branches
            let v8 = va.wrapping_add(f as u64 + 1).wrapping_add(b[f] as i8 as u64);
            let short = v8 == target && matches!(b[f - 1], 0x70..=0x7F | 0xEB | 0xE0..=0xE3);
            let long = f + 4 <= b.len() && {
                let raw = u32::from_le_bytes(b[f..f + 4].try_into().unwrap());
                let next = va.wrapping_add(f as u64 + 4).wrapping_add(raw as i32 as u64);
                // Up to four immediate bytes can sit between the field and the next instruction.
                [0, 1, 2, 4].iter().any(|k| next.wrapping_add(*k) == target) || (image.arch == Arch::X86 && raw as u64 == target)
            };
            if !short && !long {
                continue;
            }
            let Some((mut start, mut len)) = (1..=8.min(f)).find_map(|k| decodes(f - k, f).map(|l| (f - k, l))) else { continue };
            if image.arch == Arch::X86 {
                (start, len) = whole(f, start, len);
            }
            while start > 0 && is_prefix(b[start - 1]) {
                match decodes(start - 1, f) {
                    Some(l) => (start, len) = (start - 1, l),
                    None => break,
                }
            }
            if start != last {
                last = start;
                out.push(Xref { offset: 0, va: va.wrapping_add(start as u64), len: len as u64, text: String::new(), code: true, seen: 0, write: None, ran: false });
            }
        }
    }
}

fn arm64(b: &[u8], va: u64, own: std::ops::Range<usize>, target: u64, out: &mut Vec<Xref>) {
    let word = |i: usize| b.get(i..i + 4).map(|w| u32::from_le_bytes(w.try_into().unwrap()));
    let sext = |v: u32, bits: u32| (((v << (32 - bits)) as i32) >> (32 - bits)) as i64;
    let mut i = own.start + va.wrapping_add(own.start as u64).wrapping_neg() as usize % 4;
    while i < own.end {
        let Some(w) = word(i) else { break };
        let pc = va.wrapping_add(i as u64);
        let rel = if w & 0x7C00_0000 == 0x1400_0000 {
            Some(sext(w & 0x03FF_FFFF, 26) * 4) // b, bl
        } else if w & 0xFF00_0010 == 0x5400_0000 || w & 0x7E00_0000 == 0x3400_0000 || w & 0x3B00_0000 == 0x1800_0000 {
            Some(sext(w >> 5 & 0x7FFFF, 19) * 4) // b.cond, cbz/cbnz, ldr literal
        } else if w & 0x7E00_0000 == 0x3600_0000 {
            Some(sext(w >> 5 & 0x3FFF, 14) * 4) // tbz/tbnz
        } else {
            None
        };
        let mut hit = rel.is_some_and(|r| pc.wrapping_add(r as u64) == target);
        if w & 0x1F00_0000 == 0x1000_0000 {
            let imm = sext((w >> 5 & 0x7FFFF) << 2 | (w >> 29 & 3), 21);
            if w >> 31 == 0 {
                hit = pc.wrapping_add(imm as u64) == target; // adr
            } else {
                // adrp, completed by an add/ldr/str on the same register shortly after
                let page = (pc & !0xFFF).wrapping_add((imm << 12) as u64);
                hit = page == target & !0xFFF
                    && (1..=6).filter_map(|k| word(i + k * 4)).any(|n| n >> 5 & 31 == w & 31 && disasm::page_offset(n).is_some_and(|o| page.wrapping_add(o) == target));
            }
        }
        if hit {
            out.push(Xref { offset: 0, va: pc, len: 4, text: String::new(), code: true, seen: 0, write: None, ran: false });
        }
        i += 4;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::re::image;

    fn img(arch: Arch, len: u64) -> Arc<Image> {
        let mut i = image::parse(&image::tests::own_binary()).unwrap();
        i.arch = arch;
        i.symbols.clear();
        i.sections = vec![Section { name: "t".into(), offset: 0, size: len, va: 0x10000, vsize: len, exec: true, ..Default::default() }];
        Arc::new(i)
    }

    #[test]
    fn x64_forms() {
        let mut c = vec![0x90u8; 0x100];
        let mut put = |at: usize, b: &[u8]| c[at..at + b.len()].copy_from_slice(b);
        // All of these refer to 0x10080.
        put(0x10, &[0xE8, 0x6B, 0, 0, 0]); // call
        put(0x20, &[0x48, 0x8D, 0x05, 0x59, 0, 0, 0]); // lea rax,[rip+..]
        put(0x30, &[0xC7, 0x05, 0x46, 0, 0, 0, 1, 0, 0, 0]); // mov dword [rip+..],1
        put(0x70, &[0x74, 0x0E]); // je short
        put(0x90, &0x10080u64.to_le_bytes());
        let n = c.len() as u64;
        let x = find(&Snapshot::from_vec(c), &img(Arch::X64, n), 0x10080, &Token::default());
        assert_eq!(x.iter().map(|x| (x.offset, x.len, x.code)).collect::<Vec<_>>(), [(0x10, 5, true), (0x20, 7, true), (0x30, 10, true), (0x70, 2, true), (0x90, 8, false)]);
        assert!(x[1].text.starts_with("lea rax"));
    }

    #[test]
    fn x86_forms() {
        // All of these refer to 0x10080, and to the end of each some other instruction does too.
        let forms: [&[u8]; 6] = [
            &[0xFF, 0x15, 0x80, 0, 1, 0],             // call [..]
            &[0x8B, 0x0D, 0x80, 0, 1, 0],             // mov ecx, [..]
            &[0x0F, 0xB6, 0x05, 0x80, 0, 1, 0],       // movzx eax, byte [..]
            &[0xF2, 0x0F, 0x10, 0x05, 0x80, 0, 1, 0], // movsd xmm0, [..]
            &[0x3D, 0x80, 0, 1, 0],                   // cmp eax, ..
            &[0xE8, 0x7B - 0x38, 0, 0, 0],            // call ..
        ];
        for form in forms {
            // mov eax, [esp+4]; push esi; mov esi, [eax+18]
            for before in [&[0x8B, 0x44, 0x24, 4, 0x56, 0x8B, 0x70, 0x18][..], &[0xCC; 8]] {
                let mut c = [&[0xCC; 48][..], before].concat();
                c.extend(form);
                c.resize(0x100, 0xCC);
                let x = find(&Snapshot::from_vec(c), &img(Arch::X86, 0x100), 0x10080, &Token::default());
                assert_eq!(x.iter().filter(|x| x.code).map(|x| (x.offset, x.len)).collect::<Vec<_>>(), [(56, form.len() as u64)], "{form:X?} after {before:X?}");
            }
        }
    }

    #[test]
    fn arm64_forms() {
        let words = [0x94000004u32, 0xD503201F, 0x90000000, 0x91004000, 0xD65F03C0];
        let c: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        let n = c.len() as u64;
        let x = find(&Snapshot::from_vec(c), &img(Arch::Arm64, n), 0x10010, &Token::default());
        assert_eq!(x.iter().map(|x| x.offset).collect::<Vec<_>>(), [0, 8]);
    }

    #[test]
    fn adrp_pairs_across_a_chunk_edge() {
        for (at, k) in [CHUNK - 4, CHUNK / 2].into_iter().flat_map(|at| (1..=6).map(move |k| (at, k))) {
            let mut c = 0xD503201Fu32.to_le_bytes().repeat(CHUNK / 4 + 1024);
            c[at..at + 4].copy_from_slice(&0x90000000u32.to_le_bytes()); // adrp x0, this page
            c[at + 4 * k..][..4].copy_from_slice(&(0x91000000u32 | 0x123 << 10).to_le_bytes()); // add x0, x0, #0x123
            let (n, target) = (c.len() as u64, ((0x10000 + at as u64) & !0xFFF) + 0x123);
            let x = find(&Snapshot::from_vec(c), &img(Arch::Arm64, n), target, &Token::default());
            assert_eq!(x.iter().map(|x| x.offset).collect::<Vec<_>>(), [at as u64], "{k} later");
        }
    }

    #[test]
    fn aligned_pointers_are_not_hidden_by_overlapping_ones() {
        let find = |c: Vec<u8>, target: u64| {
            let n = c.len() as u64;
            find(&Snapshot::from_vec(c), &img(Arch::Other, n), target, &Token::default()).iter().map(|x| x.offset).collect::<Vec<_>>()
        };
        let target = 0x140001000u64;
        let mut c = vec![0; 256];
        for at in [57, 64] {
            c[at..at + 4].copy_from_slice(&target.to_le_bytes()[..4]);
        }
        assert_eq!(find(c, target & 0xFFFF_FFFF), [57, 64]);
        // A run of zeroes counts once per slot, not once per byte.
        let mut c = vec![1; 64];
        c[6..30].fill(0);
        assert_eq!(find(c, 0), [6, 8, 12, 16, 20, 24]);
    }

    #[test]
    fn sections_at_the_top_of_the_address_space() {
        let mut c = vec![0x90u8; 4096];
        c[4000] = 0xE8;
        c[4001..4005].copy_from_slice(&(-4005i32).to_le_bytes());
        for (arch, want) in [(Arch::X64, 1), (Arch::Arm64, 0)] {
            for va in [0u64.wrapping_sub(4096), 0u64.wrapping_sub(2048)] {
                let mut i = (*img(arch, 4096)).clone();
                i.sections[0].va = va;
                assert_eq!(find(&Snapshot::from_vec(c.clone()), &Arc::new(i), va, &Token::default()).len(), want, "{va:x}");
            }
        }
    }

    fn random(mut seed: u64) -> impl FnMut(usize) -> usize {
        move |n| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 20) as usize % n
        }
    }

    #[test]
    fn prefilter_misses_nothing() {
        let mut rnd = random(0x9E3779B97F4A7C15);
        let mut skipped = 0;
        for round in 0..20_000 {
            let mut w: [u8; 67] = std::array::from_fn(|_| if round % 3 == 0 { 0 } else { rnd(256) as u8 });
            let target = [0u32, 0x1000, 0xFFFF_FFF0, 0x1234_5678][rnd(4)].wrapping_add(rnd(200) as u32);
            if rnd(2) == 0 {
                let f = rnd(64);
                let field = if rnd(4) == 0 { target } else { target.wrapping_sub(f as u32 + 4 + [0, 1, 2, 4][rnd(4)]) };
                w[f..f + 4].copy_from_slice(&field.to_le_bytes());
            }
            let naive = (0..64).any(|f| {
                let raw = u32::from_le_bytes(w[f..f + 4].try_into().unwrap());
                raw == target || [0, 1, 2, 4].iter().any(|k| raw.wrapping_add(f as u32 + 4 + k) == target)
            });
            let got = may_refer(&w, target, target);
            assert!(got || !naive, "round {round}");
            skipped += !got as usize;
        }
        assert!(skipped > 5000);
    }

    #[test]
    fn calls_are_found_once_wherever_they_are() {
        let mut rnd = random(0x2545F4914F6CDD1D);
        for fill in [0x90u8, 0, 0xFF] {
            let mut c = vec![fill; CHUNK * 3 + 99];
            // Around chunk and block edges, and next to the target.
            let (n, target) = (c.len() as u64, CHUNK * 2 + 5000);
            let mut want: Vec<usize> = (0..400).map(|i| [CHUNK, CHUNK * 2, target, 64 * 300, rnd(CHUNK * 3)][i % 5] + rnd(240) - if i % 5 == 4 { 0 } else { 120 }).collect();
            want.sort();
            want.dedup_by(|b, a| *b < *a + 16);
            for &at in &want {
                c[at] = 0xE8;
                c[at + 1..at + 5].copy_from_slice(&(target as i32 - at as i32 - 5).to_le_bytes());
                c[at + 5..at + 9].fill(0x90);
            }
            let x = find(&Snapshot::from_vec(c), &img(Arch::X64, n), 0x10000 + target as u64, &Token::default());
            let got: Vec<usize> = x.iter().filter(|x| x.len == 5).map(|x| x.offset as usize).collect();
            assert_eq!(got, want, "fill {fill:#x}");
        }
    }
}
