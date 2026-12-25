//! Build byte signatures that survive recompilation by masking relocatable operands.
use super::image::Arch;
use crate::core::{
    buffer::Snapshot,
    jobs::Token,
    search::{MATCH_LIMIT, Masked, chunked, find_overlapping},
};
use iced_x86::{Decoder, DecoderOptions};
use std::{
    ops::Range,
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
};

/// Longest signature to try before giving up on uniqueness.
const MAX_LEN: usize = 256;
const CHUNK: usize = 256 << 10;

pub fn to_string(sig: &[Masked]) -> String {
    sig.iter().map(|m| if m.mask == 0 { "??".into() } else { format!("{:02X}", m.value) }).collect::<Vec<_>>().join(" ")
}

/// Mask displacements and branch distances; plain constants stay, as they are distinctive.
/// Also returns the length after each whole instruction.
pub fn mask(code: &[u8], arch: Arch) -> (Vec<Masked>, Vec<usize>) {
    let mut sig: Vec<Masked> = code.iter().map(|&value| Masked { value, mask: 0xFF }).collect();
    let mut stops = vec![];
    let wild = |sig: &mut [Masked], r: Range<usize>| sig[r].iter_mut().for_each(|m| *m = Masked { value: 0, mask: 0 });
    match arch {
        Arch::X86 | Arch::X64 => {
            let mut d = Decoder::with_ip(super::disasm::bitness(arch), code, 0, DecoderOptions::NONE);
            while d.can_decode() {
                let at = d.position();
                let i = d.decode();
                if i.is_invalid() {
                    break;
                }
                let c = d.get_constant_offsets(&i);
                let abs = |v: u64| arch == Arch::X86 && v > 0xFFFF;
                if c.has_displacement() && c.displacement_size() == 4 && (i.is_ip_rel_memory_operand() || abs(i.memory_displacement64())) {
                    wild(&mut sig, at + c.displacement_offset()..at + c.displacement_offset() + 4);
                }
                let branch = i.is_call_near() || i.is_jmp_near() || i.is_jcc_near();
                if c.has_immediate() && c.immediate_size() == 4 && (branch || abs(i.immediate32() as u64)) {
                    wild(&mut sig, at + c.immediate_offset()..at + c.immediate_offset() + 4);
                }
                stops.push(d.position());
            }
        }
        Arch::Arm64 => {
            for (i, w) in code.chunks_exact(4).enumerate() {
                let v = u32::from_le_bytes(w.try_into().unwrap());
                // b/bl, adr/adrp: the immediate spans nearly the whole word.
                if v & 0x7C00_0000 == 0x1400_0000 || v & 0x1F00_0000 == 0x1000_0000 {
                    wild(&mut sig, i * 4..i * 4 + 3);
                }
                stops.push(i * 4 + 4);
            }
        }
        _ => stops.extend(1..=code.len()),
    }
    (sig, stops)
}

fn trim(sig: &[Masked]) -> &[Masked] {
    let n = sig.iter().rposition(|m| m.mask != 0).map_or(0, |i| i + 1);
    &sig[..n]
}

pub struct Unique {
    pub sig: Vec<Masked>,
    /// 1 means unique.
    pub matches: usize,
}

/// Shortest signature starting at `at` that matches nowhere else in the file. `None` if there is
/// too little code to make one, or when cancelled.
pub fn unique(snap: &Snapshot, arch: Arch, at: u64, token: &Token) -> Option<Unique> {
    let code = snap.slice(at..at + MAX_LEN as u64).into_owned();
    let (mut sig, stops) = mask(&code, arch);
    let first = *stops.iter().find(|&&s| sig[..s].iter().filter(|m| m.mask != 0).count() >= 5)?;
    let full = *stops.last()?;
    sig.truncate(full);
    let prefix = trim(&sig[..first]);

    // Wherever else the prefix occurs, see how much of the signature fits. The most that does
    // tells how long it has to be, so there is no list of places to keep.
    token.set_total(snap.len());
    let copies = AtomicUsize::new(0);
    let fits = chunked(0..snap.len(), CHUNK as u64, token, || copies.load(Relaxed) >= MATCH_LIMIT, |base| {
        let hay = snap.slice(base..base + (CHUNK + full) as u64);
        // Wildcards may reach past the end of the file.
        let differs = |i: usize, k: usize| hay.get(i + k).map_or(sig[k].mask != 0, |b| (b ^ sig[k].value) & sig[k].mask != 0);
        let mut longest = 0;
        find_overlapping(prefix, &hay, |i, _| {
            // Most places in a long run of one byte fail where the one before did.
            if i < CHUNK && base + i as u64 != at && (longest == full || !differs(i, longest)) {
                let fit = (0..full).find(|&k| differs(i, k)).unwrap_or(full);
                longest = longest.max(fit);
                copies.fetch_add((fit == full) as usize, Relaxed);
            }
            i < CHUNK
        });
        longest
    });
    if token.cancelled() {
        return None;
    }
    let fits = fits.into_iter().max().unwrap_or(0);
    let (len, copies) = match stops.iter().find(|&&s| s >= first && s > fits) {
        Some(&s) => (s, 0),
        None => (full, copies.into_inner()),
    };
    Some(Unique { sig: trim(&sig[..len]).to_vec(), matches: 1 + copies })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_only_relocatable_parts() {
        // lea rax,[rip+..]; mov ecx,0x12345678; call ..; mov eax,[rsp+0x20]
        let c = [0x48, 0x8D, 0x05, 1, 2, 3, 4, 0xB9, 0x78, 0x56, 0x34, 0x12, 0xE8, 5, 6, 7, 8, 0x8B, 0x44, 0x24, 0x20];
        let (s, stops) = mask(&c, Arch::X64);
        assert_eq!(to_string(&s), "48 8D 05 ?? ?? ?? ?? B9 78 56 34 12 E8 ?? ?? ?? ?? 8B 44 24 20");
        assert_eq!(stops, [7, 12, 17, 21]);
    }

    #[test]
    fn grows_until_unique() {
        let block = [0x55, 0x48, 0x89, 0xE5, 0x90, 0xE8, 1, 0, 0, 0];
        let mut v = vec![];
        for tail in [0x31u8, 0x33] {
            v.extend(block);
            v.extend([tail, 0xC0, 0xC3]);
        }
        let u = unique(&Snapshot::from_vec(v), Arch::X64, 13, &Token::default()).unwrap();
        assert_eq!(u.matches, 1);
        assert_eq!(to_string(&u.sig), "55 48 89 E5 90 E8 ?? ?? ?? ?? 33 C0");
    }

    #[test]
    fn reports_when_not_unique() {
        let u = unique(&Snapshot::from_vec(vec![0x90; 600]), Arch::X64, 0, &Token::default()).unwrap();
        assert!(u.matches > 1);
    }

    fn places(sig: &[Masked], file: &[u8]) -> Vec<u64> {
        let fits = |i: usize| i + sig.len() <= file.len() && sig.iter().zip(&file[i..]).all(|(m, b)| b & m.mask == m.value);
        (0..file.len()).filter(|&i| fits(i)).map(|i| i as u64).collect()
    }

    #[test]
    fn sees_copies_inside_a_run_of_the_first_byte() {
        let f = [&[0x90u8; 5][..], &[0x33, 0xC0, 0xC3], &[0xCC; 8], &[0x90; 6], &[0x33, 0xC0, 0xC3], &[0xCC; 8]].concat();
        let snap = Snapshot::from_vec(f.clone());
        for at in [0, 17] {
            let u = unique(&snap, Arch::X64, at, &Token::default()).unwrap();
            assert_eq!(u.matches, places(&u.sig, &f).len(), "{}", to_string(&u.sig));
            assert!(places(&u.sig, &f).contains(&at));
        }
    }

    #[test]
    fn agrees_with_counting_every_place() {
        let mut seed = 0x9E3779B97F4A7C15u64;
        let mut rnd = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 20) as usize % n
        };
        let code: [&[u8]; 7] = [&[0x90], &[0xCC], &[0x33, 0xC0], &[0xE8, 1, 2, 3, 0], &[0x55], &[0xC3], &[0x48, 0x8D, 0x05, 9, 9, 0, 0]];
        let (mut single, mut several) = (0, 0);
        for round in 0..1500 {
            let mut f = vec![];
            for _ in 0..1 + rnd(40) {
                let c = code[rnd(code.len())];
                (0..1 + rnd([1, 12][round % 2])).for_each(|_| f.extend(c));
            }
            if rnd(2) == 0 {
                f.extend_from_within(rnd(f.len())..);
            }
            let at = rnd(f.len());
            let arch = [Arch::X64, Arch::Arm64, Arch::Other][round % 3];
            let Some(u) = unique(&Snapshot::from_vec(f.clone()), arch, at as u64, &Token::default()) else { continue };
            let found = places(&u.sig, &f);
            assert!(found.contains(&(at as u64)));
            assert_eq!(u.matches, found.len(), "round {round}: {} in {f:02X?}", to_string(&u.sig));
            *if u.matches == 1 { &mut single } else { &mut several } += 1;
        }
        assert!(single > 100 && several > 100, "{single} {several}");
    }
}
