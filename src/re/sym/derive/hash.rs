//! Windows functions looked up by a hash of their name, as shellcode and malware does.
//!
//! A chance match of 32 bits means nothing, so every algorithm has to earn belief for the
//! file as a whole: enough different functions, for the number of constants looked at.
use std::collections::{HashMap, HashSet};

/// How the characters of a name are prepared.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Case {
    Exact,
    Lower,
    Upper,
}

struct Algorithm {
    label: &'static str,
    /// Also hash the terminating zero.
    zero: bool,
    seed: u32,
    step: fn(u32, u8) -> u32,
    end: fn(u32) -> u32,
    /// Instruction constants that give the loop away. See `clue`.
    clue: u32,
}

const fn algo(label: &'static str, seed: u32, step: fn(u32, u8) -> u32, clue: u32) -> Algorithm {
    Algorithm { label, zero: false, seed, step, end: |h| h, clue }
}

/// Evidence of a hashing loop in the code, one bit each.
pub mod clue {
    pub const ROR13: u32 = 1;
    pub const ROR7: u32 = 2;
    pub const ROL5: u32 = 4;
    pub const ROL7: u32 = 8;
    pub const CRC: u32 = 16;
    pub const DJB2: u32 = 32;
    pub const FNV: u32 = 64;
    pub const SDBM: u32 = 128;
    pub const ROR8: u32 = 256;
    pub const ROR11: u32 = 512;
    pub const ROL13: u32 = 1024;
    pub const OAT: u32 = 2048;
    pub const X31: u32 = 4096;

    /// Bits for `op` by `n`; `op` is one of `ror`, `rol`, `mul`, `shl`, `xor`.
    pub fn of(op: &str, n: u32) -> u32 {
        match (op, n) {
            ("ror", 13) | ("rol", 19) => ROR13,
            ("ror", 7) | ("rol", 25) => ROR7,
            ("rol", 5) | ("ror", 27) => ROL5,
            ("rol", 7) | ("ror", 25) => ROL7,
            ("rol", 13) | ("ror", 19) => ROL13,
            ("ror", 8) | ("rol", 24) => ROR8,
            ("ror", 11) | ("rol", 21) => ROR11,
            ("xor" | "mov" | "and", 0xEDB8_8320) => CRC,
            ("mul", 0x0100_0193) => FNV,
            ("mov", 0x811C_9DC5) => FNV,
            ("mul", 33) | ("shl", 5) | ("mov", 5381) => DJB2,
            ("mul", 65599) | ("shl", 16) => SDBM,
            ("mul", 31) => X31,
            ("shl", 10) => OAT,
            _ => 0,
        }
    }
}

const ALGORITHMS: &[Algorithm] = &[
    algo("ROR13", 0, |h, c| h.rotate_right(13).wrapping_add(c as u32), clue::ROR13),
    // Seen in loops that rotate after adding.
    Algorithm { zero: true, ..algo("ROR13, with terminator", 0, |h, c| h.rotate_right(13).wrapping_add(c as u32), clue::ROR13) },
    algo("ROR13 XOR", 0, |h, c| h.rotate_right(13) ^ c as u32, clue::ROR13),
    algo("ROR7", 0, |h, c| h.rotate_right(7).wrapping_add(c as u32), clue::ROR7),
    algo("ROR8", 0, |h, c| h.rotate_right(8).wrapping_add(c as u32), clue::ROR8),
    algo("ROR11", 0, |h, c| h.rotate_right(11).wrapping_add(c as u32), clue::ROR11),
    algo("ROL5", 0, |h, c| h.rotate_left(5).wrapping_add(c as u32), clue::ROL5),
    algo("ROL5 XOR", 0, |h, c| h.rotate_left(5) ^ c as u32, clue::ROL5),
    algo("ROL7", 0, |h, c| h.rotate_left(7).wrapping_add(c as u32), clue::ROL7),
    algo("ROL7 XOR", 0, |h, c| h.rotate_left(7) ^ c as u32, clue::ROL7),
    algo("ROL13", 0, |h, c| h.rotate_left(13).wrapping_add(c as u32), clue::ROL13),
    Algorithm { end: |h| !h, ..algo("CRC32", !0, |h, c| CRC[((h ^ c as u32) & 0xFF) as usize] ^ (h >> 8), clue::CRC) },
    algo("djb2", 5381, |h, c| h.wrapping_mul(33).wrapping_add(c as u32), clue::DJB2),
    algo("djb2 XOR", 5381, |h, c| h.wrapping_mul(33) ^ c as u32, clue::DJB2),
    algo("times 33", 0, |h, c| h.wrapping_mul(33).wrapping_add(c as u32), clue::DJB2),
    algo("times 31", 0, |h, c| h.wrapping_mul(31).wrapping_add(c as u32), clue::X31),
    algo("FNV-1a", 0x811C_9DC5, |h, c| (h ^ c as u32).wrapping_mul(0x0100_0193), clue::FNV),
    algo("FNV-1", 0x811C_9DC5, |h, c| h.wrapping_mul(0x0100_0193) ^ c as u32, clue::FNV),
    algo("sdbm", 0, |h, c| h.wrapping_mul(65599).wrapping_add(c as u32), clue::SDBM),
    Algorithm {
        end: |mut h| {
            h = h.wrapping_add(h << 3);
            h ^= h >> 11;
            h.wrapping_add(h << 15)
        },
        ..algo(
            "one-at-a-time",
            0,
            |mut h, c| {
                h = h.wrapping_add(c as u32);
                h = h.wrapping_add(h << 10);
                h ^ h >> 6
            },
            clue::OAT,
        )
    },
];

const CRC: [u32; 256] = {
    let mut t = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let (mut c, mut k) = (i as u32, 0);
        while k < 8 {
            c = if c & 1 == 1 { c >> 1 ^ 0xEDB8_8320 } else { c >> 1 };
            k += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
};

impl Algorithm {
    fn run(&self, text: impl Iterator<Item = u8>) -> u32 {
        let h = text.chain(self.zero.then_some(0)).fold(self.seed, self.step);
        (self.end)(h)
    }
}

fn cased(s: &str, case: Case) -> impl Iterator<Item = u8> + '_ {
    s.bytes().map(move |c| match case {
        Case::Exact => c,
        Case::Lower => c.to_ascii_lowercase(),
        Case::Upper => c.to_ascii_uppercase(),
    })
}

/// The hash of Metasploit's `block_api`: that of the library's name in wide upper case, plus
/// that of the function, both including the terminator.
pub fn block_api(dll: &str, name: &str) -> u32 {
    let a = &ALGORITHMS[1];
    a.run(cased(dll, Case::Upper).flat_map(|c| [c, 0]).chain([0])).wrapping_add(a.run(name.bytes()))
}

/// One way a constant can come about.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Entry {
    /// Index into `kinds`.
    kind: u8,
    name: u16,
}

struct Kind {
    label: String,
    clue: u32,
    /// How many different values it can take, for judging chance.
    size: usize,
}

pub struct Hashes {
    names: Vec<&'static str>,
    kinds: Vec<Kind>,
    /// Sorted by value.
    entries: Vec<(u32, Entry)>,
    /// One bit per hash of the value, so that most lookups cost one load.
    filter: Vec<u64>,
}

const FILTER: usize = 1 << 24;

/// `block_api` is always the first kind.
const BLOCK_API: u8 = 0;

impl Hashes {
    /// Takes some milliseconds and megabytes, so keep it only as long as it is needed.
    pub fn build() -> Self {
        use rayon::prelude::*;
        let lists: Vec<(&str, Vec<&str>)> = include_str!("exports.txt").lines().filter_map(|l| l.split_once(' ')).map(|(dll, l)| (dll, l.split(' ').collect())).collect();
        let mut names: Vec<&str> = lists.iter().flat_map(|l| l.1.iter().copied()).chain(lists.iter().map(|l| l.0)).collect();
        names.sort();
        names.dedup();
        let index: HashMap<&str, u16> = names.iter().enumerate().map(|(i, n)| (*n, i as u16)).collect();
        let mut kinds = vec![Kind { label: "block_api hash".into(), clue: clue::ROR13, size: 0 }];
        let mut work = vec![];
        for a in ALGORITHMS {
            for case in [Case::Exact, Case::Lower, Case::Upper] {
                let how = match case {
                    Case::Exact => "",
                    Case::Lower => ", lower case",
                    Case::Upper => ", upper case",
                };
                work.push((a, case, kinds.len() as u8));
                kinds.push(Kind { label: format!("{}{how} hash", a.label), clue: a.clue, size: 0 });
            }
        }
        let mut pairs: Vec<(u32, Entry)> = work.par_iter().flat_map_iter(|&(a, case, kind)| names.iter().enumerate().map(move |(i, n)| (a.run(cased(n, case)), Entry { kind, name: i as u16 }))).collect();
        for (dll, list) in &lists {
            pairs.extend(list.iter().map(|n| (block_api(dll, n), Entry { kind: BLOCK_API, name: index[n] })));
        }
        // Small values are ordinary numbers; no hash of a real name is worth that confusion.
        pairs.retain(|p| p.0 > 0xFFFF && p.0 < 0xFFFF_0000);
        pairs.par_sort_unstable_by_key(|p| (p.0, p.1.name, p.1.kind));
        // A name in one case hashes alike however its case is treated.
        pairs.dedup_by(|b, a| a.0 == b.0 && a.1.name == b.1.name && a.1.kind.wrapping_sub(1) / 3 == b.1.kind.wrapping_sub(1) / 3);
        let mut filter = vec![0u64; FILTER / 64];
        for (v, e) in &pairs {
            kinds[e.kind as usize].size += 1;
            let bit = Self::bit(*v);
            filter[bit / 64] |= 1 << (bit % 64);
        }
        Self { names, kinds, entries: pairs, filter }
    }

    fn entries(&self, v: u32) -> impl Iterator<Item = &Entry> {
        self.entries[self.entries.partition_point(|e| e.0 < v)..].iter().take_while(move |e| e.0 == v).map(|e| &e.1)
    }

    fn bit(v: u32) -> usize {
        (v.wrapping_mul(0x9E37_79B1) >> 8) as usize % FILTER
    }

    #[inline]
    pub fn maybe(&self, v: u32) -> bool {
        let bit = Self::bit(v);
        self.filter[bit / 64] >> (bit % 64) & 1 == 1
    }

    /// The function meant by a `block_api` constant.
    pub fn block(&self, v: u32) -> Option<&'static str> {
        if !self.maybe(v) {
            return None;
        }
        let e = self.entries(v).find(|e| e.kind == BLOCK_API)?;
        Some(self.names[e.name as usize])
    }

    /// Decide which constants are hashes. `looked` counts the different ones examined, `clues`
    /// says what loops the code has. Returns name and algorithm for each believed value.
    pub fn judge(&self, hits: &[(u64, u32)], looked: usize, clues: u32) -> HashMap<u32, (&'static str, &str)> {
        let mut by: HashMap<u8, HashSet<u32>> = HashMap::new();
        for (_, v) in hits {
            for e in self.entries(*v) {
                by.entry(e.kind).or_default().insert(*v);
            }
        }
        // Chance of at least this many different matches, were the constants random.
        let believed: HashMap<u8, usize> = by
            .into_iter()
            .filter(|(kind, found)| {
                let k = &self.kinds[*kind as usize];
                let mean = looked as f64 * k.size as f64 / 2f64.powi(32);
                let chance = (1..=found.len()).fold(1.0, |p, i| p * mean / i as f64);
                // Without the loop in sight the numbers have to speak louder.
                chance < if clues & k.clue != 0 { 1e-3 } else { 1e-7 } && (found.len() > 1 || (clues & k.clue != 0 && looked < 2000))
            })
            .map(|(k, f)| (k, f.len()))
            .collect();
        let mut out = HashMap::new();
        for (_, v) in hits {
            let best = self.entries(*v).filter_map(|e| Some((believed.get(&e.kind)?, e))).max_by_key(|(n, e)| (**n, std::cmp::Reverse(e.kind)));
            if let Some((_, e)) = best {
                out.insert(*v, (self.names[e.name as usize], self.kinds[e.kind as usize].label.as_str()));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(label: &str, name: &str) -> u32 {
        ALGORITHMS.iter().find(|a| a.label == label).unwrap().run(name.bytes())
    }

    #[test]
    fn published_values() {
        // From Metasploit's documentation and the reflective loader's header.
        assert_eq!(block_api("kernel32.dll", "LoadLibraryA"), 0x0726_774C);
        assert_eq!(block_api("kernel32.dll", "ExitProcess"), 0x56A2_B5F0);
        assert_eq!(block_api("kernel32.dll", "VirtualAlloc"), 0xE553_A458);
        assert_eq!(block_api("kernel32.dll", "WinExec"), 0x876F_8B31);
        assert_eq!(block_api("ws2_32.dll", "WSAStartup"), 0x006B_8029);
        assert_eq!(plain("ROR13", "LoadLibraryA"), 0xEC0E_4E8E);
        assert_eq!(plain("ROR13", "GetProcAddress"), 0x7C0D_FCAA);
        assert_eq!(plain("ROR13", "VirtualAlloc"), 0x91AF_CA54);
        assert_eq!(plain("CRC32", "123456789"), 0xCBF4_3926);
        assert_eq!(plain("FNV-1a", "a"), 0xE40C_292C);
        assert_eq!(plain("djb2", "a"), 177670);
    }

    #[test]
    fn chance_matches_are_not_believed() {
        let h = Hashes::build();
        let load = plain("ROR13", "LoadLibraryA");
        assert!(h.maybe(load));
        // One match among many constants proves nothing, with or without a loop in sight.
        assert!(h.judge(&[(0, load)], 100_000, clue::ROR13).is_empty());
        assert!(h.judge(&[(0, load)], 5, 0).is_empty());
        assert_eq!(h.judge(&[(0, load)], 5, clue::ROR13)[&load], ("LoadLibraryA", "ROR13 hash"));
        let get = plain("ROR13", "GetProcAddress");
        assert_eq!(h.judge(&[(0, load), (9, get)], 20, 0).len(), 2);
    }
}
